//! Clock for jME 3.9's looping AnimLayer + ClipAction on a spawned KMF mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ClipClock {
    pub frames: u32,
    phase: f64,
    pub pose: u32,
}

impl ClipClock {
    pub fn new(frames: u32) -> Self {
        Self { frames, phase: 0.0, pose: 0 }
    }
    pub fn tick(&mut self, dt: f32) {
        // AnimLayer accumulates float tpf in a double. It calls interpolate
        // on (and even beyond) the end time; only afterwards does it set
        // time = 0. Overshoot is discarded, not carried into the next loop.
        self.phase += f64::from(dt);
        self.pose = pose_frame(self.phase, self.frames);
        if self.phase >= clip_length(self.frames) {
            self.phase = 0.;
        }
    }
}
fn key_time(i: u32) -> f32 { (i + 1) as f32 / 30. }
fn clip_length(frames: u32) -> f64 {
    // MorphTrack.setTimes subtracts the first key from the last *as floats*.
    f64::from(key_time(frames.saturating_sub(1)) - key_time(0))
}
fn pose_frame(time: f64, frames: u32) -> u32 {
    if frames <= 1 || time < f64::from(key_time(0)) { return 0; }
    if time.is_nan() { return 1; }
    let (mut lo, mut hi) = (1, frames - 1);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if f64::from(key_time(mid)) < time { lo = mid + 1; } else { hi = mid; }
    }
    lo
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variable_tpf_samples_crossing_then_resets_without_carry() {
        let mut short = ClipClock::new(4);
        let mut long = ClipClock::new(8);
        let mut seen = Vec::new();
        for tpf in [0.03, 0.08, 0.015, 0.025, 0.22, 0.012] {
            short.tick(tpf);
            long.tick(tpf);
            seen.push((short.pose, long.pose));
        }
        assert_eq!(seen, [(0,0), (3,3), (0,3), (1,4), (3,7), (0,0)]);
    }
    #[test]
    fn first_key_end_and_double_precision_match_the_pose_evaluator() {
        assert_eq!(clip_length(4), f64::from(4.0f32/30. - 1.0f32/30.));
        let k = f64::from(key_time(1));
        assert_eq!(pose_frame(k, 4), 1);
        assert_eq!(pose_frame(k + 1e-12, 4), 2);
        assert_eq!(pose_frame(clip_length(1), 1), 0);
    }
}
