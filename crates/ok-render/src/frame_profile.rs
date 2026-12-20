//! Opt-in CPU wall-time measurements. From one completed frame to the next,
//! every microsecond belongs to exactly one phase. Present is a CPU wait,
//! not a GPU timestamp; gap includes all intervening window event handling.

use std::time::{Duration, Instant};

const CAP: usize = 2048;
const WINDOW: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
pub(crate) enum Phase { Prep = 1, Sim, Events, Rebuild, Hud, Submit, Present, Tail }
const COUNT: usize = Phase::Tail as usize + 1;

#[derive(Clone, Copy, Default)]
struct Sample {
    times: [Duration; COUNT],
    ticks: u32,
}

impl Sample {
    fn total(&self) -> Duration { self.times.iter().sum() }
}

pub(crate) struct Stamp { last: Instant, sample: Sample }

impl Stamp {
    pub(crate) fn mark(stamp: &mut Option<Self>, phase: Phase) {
        if let Some(s) = stamp {
            let now = Instant::now();
            s.mark_at(phase, now);
        }
    }

    fn mark_at(&mut self, phase: Phase, now: Instant) {
        self.sample.times[phase as usize] += now.duration_since(self.last);
        self.last = now;
    }

    pub(crate) fn tick(stamp: &mut Option<Self>) {
        if let Some(s) = stamp { s.sample.ticks += 1; }
    }

    pub(crate) fn finish_draw(stamp: &mut Option<Self>, present: Duration) {
        if let Some(s) = stamp {
            s.mark_at(Phase::Submit, Instant::now());
            let submit = &mut s.sample.times[Phase::Submit as usize];
            let present = present.min(*submit);
            *submit -= present;
            s.sample.times[Phase::Present as usize] += present;
        }
    }
}

pub(crate) struct FrameProfile {
    last_end: Option<Instant>,
    frames: Vec<Duration>,
    elapsed: Duration,
    worst: Sample,
}

impl FrameProfile {
    pub(crate) fn new() -> Self {
        Self { last_end: None, frames: Vec::with_capacity(CAP),
            elapsed: Duration::ZERO, worst: Sample::default() }
    }

    pub(crate) fn start(&self, now: Instant) -> Option<Stamp> {
        let mut sample = Sample::default();
        sample.times[0] = now.duration_since(self.last_end?);
        Some(Stamp { last: now, sample })
    }

    pub(crate) fn finish(&mut self, stamp: Option<Stamp>) {
        self.finish_at(stamp, Instant::now());
    }

    fn finish_at(&mut self, stamp: Option<Stamp>, end: Instant) {
        self.last_end = Some(end);
        let Some(mut stamp) = stamp else { return }; // No startup/loading in first observation.
        stamp.mark_at(Phase::Tail, end);
        let sample = stamp.sample;
        let total = sample.total();
        self.elapsed += total;
        if total >= self.worst.total() { self.worst = sample; }
        self.frames.push(total);
        if self.elapsed < WINDOW && self.frames.len() < CAP { return; }
        self.frames.sort_unstable();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let n = self.frames.len();
        let pct = |p: usize| ms(self.frames[(n * p).div_ceil(100) - 1]);
        let [gap, prep, sim, events, rebuild, hud, submit, present, tail] = self.worst.times.map(ms);
        log::warn!(concat!(
            "OK_PROFILE fps={:.1} frames={} p50_ms={:.2} p95_ms={:.2} p99_ms={:.2} worst_ms={:.2} ",
            "gap_ms={:.2} prep_ms={:.2} sim_ms={:.2} events_ms={:.2} rebuild_ms={:.2} ",
            "hud_ms={:.2} submit_ms={:.2} present_ms={:.2} tail_ms={:.2} ticks={}"),
            n as f64 / self.elapsed.as_secs_f64().max(f64::EPSILON), n, pct(50), pct(95), pct(99),
            ms(self.worst.total()), gap, prep, sim, events, rebuild, hud, submit, present, tail, self.worst.ticks);
        self.frames.clear();
        self.elapsed = Duration::ZERO;
        self.worst = Sample::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_excluded_gap_and_all_phases_conserve_wall_time() {
        let ms = Duration::from_millis;
        let base = Instant::now();
        let mut p = FrameProfile::new();
        assert!(p.start(base).is_none());
        p.finish_at(None, base + ms(1200));
        assert!(p.frames.is_empty());
        let mut s = p.start(base + ms(1210)).unwrap();
        s.mark_at(Phase::Prep, base + ms(1214));
        s.mark_at(Phase::Sim, base + ms(1224));
        s.mark_at(Phase::Submit, base + ms(1234));
        p.finish_at(Some(s), base + ms(1236));
        assert_eq!(p.frames, [ms(36)]);
        assert_eq!(p.worst.times[0], ms(10));
        assert_eq!(p.worst.times[Phase::Tail as usize], ms(2));
    }

    #[test]
    fn spike_stays_correlated_and_samples_do_not_grow_beyond_limit() {
        let t = Instant::now();
        let us = Duration::from_micros;
        let mut p = FrameProfile::new();
        p.finish_at(None, t);
        let mut spike = p.start(t + us(20)).unwrap();
        spike.sample.ticks = 7;
        p.finish_at(Some(spike),t + us(25));
        let mut last = t + us(25);
        for _ in 1..CAP-1 {
            let s = p.start(last);
            last += us(1);
            p.finish_at(s, last);
        }
        assert_eq!(p.frames.len(), CAP-1);
        assert_eq!(p.worst.ticks, 7);
        let s = p.start(last);
        p.finish_at(s, last + us(1));
        assert!(p.frames.is_empty());
        assert_eq!(p.frames.capacity(), CAP);
    }
}
