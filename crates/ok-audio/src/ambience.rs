//! Атмосфера уровня: `AmbienceDriver`, `AmbienceLayer` и `AmbienceBeds`
//! (OpenKeeper, GPL-3.0-or-later).
//!
//! Четыре фоновых слоя, которые звучат без запроса игрока:
//! 1. ambience bed — длинные низкие гудения и скрипы, 2D;
//! 2. one-shot atmos — отдалённая капель, дверь или стон время от времени, 2D;
//! 3. кровати комнат и местности вокруг слушателя (11x11 сетка категорий);
//! 4. треск ближайшего настенного факела.
//!
//! Слой перезапускает клипы по мере их окончания; сетка взвешивает тайлы
//! (шатром от слушателя), две самые «тяжёлые» категории получают по кровати
//! в центроиде своих тайлов, но не ближе мёртвой зоны в два тайла.

use std::collections::HashMap;
use std::sync::Arc;
use std::task::Poll;

use crate::archive::SoundCategory;
use crate::archive::SoundEvent;
use crate::engine::{AudioEngine, PendingVoice, StartedVoice};
use crate::{Position, SoundHandle};

/// `AmbienceDriver.AMBIENCE_EVENT`.
pub const AMBIENCE_EVENT: u32 = 0x155;
/// `AmbienceDriver.ONE_SHOT_ATMOS_EVENT`.
pub const ONE_SHOT_ATMOS_EVENT: u32 = 0x2EA;
/// `AmbienceDriver.TORCH_EVENT`.
pub const TORCH_EVENT: u32 = 0xFB;
/// `AmbienceDriver.OBJECT_TORCH`.
pub const OBJECT_TORCH: &str = "OBJECT_TORCH";
/// «Отдыхающая» интенсивность музыки (`BED_PROPERTY`): на ней всегда играет
/// one-shot atmos, а ambience следует за интенсивностью музыки и стихает
/// под громкой музыкой.
pub const BED_PROPERTY: i32 = 0;

/// `AmbienceBeds.GRID_SIZE`.
pub const GRID_SIZE: usize = 11;
/// `AmbienceBeds.GRID_CENTER`.
pub const GRID_CENTER: usize = GRID_SIZE / 2;
/// `AmbienceBeds.LAYER_ONE`.
pub const LAYER_ONE: u32 = 0x2EA;
/// `AmbienceBeds.LAYER_TWO`.
pub const LAYER_TWO: u32 = 0x2EB;
/// `AmbienceBeds.MAX_BEDS`.
pub const MAX_BEDS: usize = 2;
/// `AmbienceBeds.TENT_WEIGHTS`.
const TENT_WEIGHTS: [i32; GRID_SIZE] = [1, 1, 1, 2, 2, 3, 2, 2, 1, 1, 1];
/// `AmbienceBeds.DEAD_ZONE`.
const DEAD_ZONE: i32 = 2;
/// `AmbienceState.GRID_RADIUS`.
pub const GRID_RADIUS: i32 = 5;
/// `AmbienceState.TORCH_RADIUS`.
pub const TORCH_RADIUS: i32 = 1;
/// `AmbienceState.SCAN_INTERVAL_MS`.
pub const SCAN_INTERVAL_MS: u64 = 250;

/// Поведение слоя (`AmbienceLayer.REPEATER_GAP_MS`/`RETRY_MS`/
/// `MAX_LIVE_VOICES`).
const REPEATER_GAP_MS: u64 = 250;
const RETRY_MS: u64 = 1000;
const MAX_LIVE_VOICES: usize = 3;

/// Порт `SoundVoice.Behaviour` в части, нужной слою.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behaviour {
    OneShot,
    PlayOnceSegmented,
    Repeat,
    RepeatLoopEach,
    LinearSequence,
    BackendEvent,
}

/// Порт `SoundEvent.getBehaviour`.
pub fn behaviour(flags: u16) -> Behaviour {
    if flags & crate::category::event_flag::BACKEND_EVENT != 0 {
        return Behaviour::BackendEvent;
    }
    if flags & crate::category::event_flag::REPEATING != 0 {
        if flags & crate::category::event_flag::LOOP_EACH != 0 {
            return Behaviour::RepeatLoopEach;
        }
        if flags & crate::category::event_flag::SEGMENTED != 0 {
            return Behaviour::LinearSequence;
        }
        return Behaviour::Repeat;
    }
    if flags & crate::category::event_flag::SEGMENTED != 0 {
        return Behaviour::PlayOnceSegmented;
    }
    Behaviour::OneShot
}

/// Порт `SoundEngine.chainsItself`: движок сам проигрывает клипы события
/// подряд (репитеры и сегментированные циклы никогда не кончаются сами).
pub fn chains_itself(flags: u16) -> bool {
    flags & crate::category::event_flag::REPEATING != 0
        && flags & crate::category::event_flag::PROPERTY_LINKS == 0
        && flags & crate::category::event_flag::LOOP_EACH == 0
        && flags & crate::category::event_flag::LINEAR_SEQUENCE == 0
        && flags & crate::category::event_flag::BACKEND_EVENT == 0
}

/// Порт `AmbienceLayer`: один слой звука (набор поющих голосов события).
pub struct AmbienceLayer {
    category: Arc<SoundCategory>,
    event_id: u32,
    position: Option<Position>,
    property: i32,
    live: Vec<SoundHandle>,
    pending: Option<PendingVoice>,
    volume_scale: Option<f32>,
    next_at: u64,
    scheduled: bool,
    ended: bool,
    stopped: bool,
}

impl AmbienceLayer {
    pub fn new(
        category: Arc<SoundCategory>,
        event_id: u32,
        position: Option<Position>,
        property: i32,
    ) -> Self {
        Self {
            category,
            event_id,
            position,
            property,
            live: Vec::new(),
            pending: None,
            volume_scale: None,
            next_at: 0,
            scheduled: false,
            ended: false,
            stopped: false,
        }
    }

    pub fn category(&self) -> &SoundCategory {
        &self.category
    }

    /// `move`: переезд слоя, т.е. всего, что он играет сейчас и потом.
    pub fn move_to(&mut self, engine: &AudioEngine, position: Position) {
        if self.position == Some(position) {
            return;
        }
        self.position = Some(position);
        for &handle in &self.live {
            engine.move_voice(handle, position);
        }
    }

    /// `setVolumeScale`: масштаб громкости голосов относительно группы.
    pub fn set_volume_scale(&mut self, engine: &AudioEngine, scale: Option<f32>) {
        self.volume_scale = scale;
        self.apply_volume(engine);
    }

    /// `stop`: слой гаснет и больше не используется.
    pub fn stop(&mut self, engine: &AudioEngine) {
        self.stopped = true;
        self.pending = None;
        for &handle in &self.live {
            engine.stop(handle);
        }
        self.live.clear();
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// `tick(now)`: поддерживает голоса и запускает следующий клип, когда пора.
    pub fn tick(&mut self, engine: &AudioEngine, now: u64) {
        if self.stopped || self.ended {
            return;
        }
        self.live.retain(|&handle| engine.voice_is_live(handle));
        let category = self.category.clone();
        let Some(event) = category.events.get(&self.event_id) else {
            self.ended = true;
            return;
        };
        if let Some(pending) = self.pending.as_ref() {
            if let Poll::Ready(started) = pending.poll() {
                self.pending = None;
                if let Some(voice) = started {
                    if let Some(position) = self.position {
                        engine.move_voice(voice.handle, position);
                    }
                    self.accept_start(now, event, voice);
                } else {
                    self.retry_later(now);
                }
            }
            self.apply_volume(engine);
            return;
        }
        let due = if self.next_at == 0 {
            true
        } else if self.scheduled {
            now >= self.next_at
        } else {
            self.live.is_empty() && now >= self.next_at
        };
        if due {
            self.spawn(engine, now, event);
        }
        self.apply_volume(engine);
    }

    fn spawn(&mut self, engine: &AudioEngine, now: u64, event: &SoundEvent) {
        if self.live.len() >= MAX_LIVE_VOICES {
            self.retry_later(now);
            return;
        }
        // Событие со ссылками по свойству не играет, пока ни одна ссылка не
        // совпадает (ambience под громкой музыкой).
        if event.has_property_links() && !has_matching_link(event, self.property) {
            self.retry_later(now);
            return;
        }
        self.pending = Some(engine.play_ambience(
            &self.category.name, self.event_id, self.position, self.property,
        ));
    }

    fn accept_start(&mut self, now: u64, event: &SoundEvent, voice: StartedVoice) {
        self.live.push(voice.handle);
        let delay = delay(voice.delay_min, voice.delay_max);
        if chains_itself(event.flags) {
            // Движок сам играет следующие клипы, слой не должен запускать
            // больше голосов: каждый зацепился бы сам, и все звучали бы разом.
            if behaviour(event.flags) == Behaviour::Repeat && delay == 0 {
                // Репитер без задержки кончается после первого клипа.
                self.ended = true;
                return;
            }
            self.scheduled = false;
            self.next_at = now;
            return;
        }
        match behaviour(event.flags) {
            Behaviour::Repeat => {
                if delay == 0 {
                    self.ended = true;
                    return;
                }
                self.scheduled = true;
                self.next_at = now + REPEATER_GAP_MS + delay as u64;
            }
            Behaviour::RepeatLoopEach => {
                // Голос зациклен сам; слой заменяет его, если тот исчезнет.
                self.scheduled = false;
                self.next_at = now;
            }
            _ => {
                let duration = voice.duration_ms;
                if duration <= 0 {
                    self.scheduled = false;
                    self.next_at = now;
                    return;
                }
                // Без зазора следующий сегмент вступает под конец этого.
                let lead = if delay == 0 { FADE_IN_MS } else { 0 };
                self.scheduled = true;
                self.next_at = now + (i64::from(duration) + i64::from(delay) - lead as i64).max(REPEATER_GAP_MS as i64) as u64;
            }
        }
    }

    fn retry_later(&mut self, now: u64) {
        self.scheduled = true;
        self.next_at = now + RETRY_MS;
    }

    fn apply_volume(&self, engine: &AudioEngine) {
        let Some(scale) = self.volume_scale else {
            return;
        };
        for &handle in &self.live {
            engine.scale_voice_volume(handle, scale);
        }
    }
}

/// `SoundEngine.FADE_IN_MS`.
const FADE_IN_MS: u64 = 250;

/// `SoundRng.delay(group)`.
pub(crate) fn delay(min: u16, max: u16) -> u32 {
    if max == 0 {
        return 0;
    }
    let min = min.min(max);
    let span = u32::from(max) - u32::from(min) + 1;
    u32::from(min) + crate::engine::sound_rng_next_int(span)
}

/// `AmbienceLayer.hasMatchingLink`: у события есть группа со ссылкой,
/// подходящей под свойство.
fn has_matching_link(event: &SoundEvent, property: i32) -> bool {
    event.groups.iter().any(|group| {
        group
            .links
            .iter()
            .any(|link| link.matches(property))
    })
}

/// Порт `AmbienceBeds.Region`.
#[derive(Debug, Default)]
struct Region {
    sum_x: i32,
    sum_y: i32,
    count: i32,
    weight: i32,
}

impl Region {
    fn add(&mut self, x: usize, y: usize) {
        self.sum_x += x as i32;
        self.sum_y += y as i32;
        self.count += 1;
        self.weight += TENT_WEIGHTS[x] + TENT_WEIGHTS[y];
    }

    fn centroid_x(&self) -> f64 {
        f64::from(self.sum_x) / f64::from(self.count)
    }

    fn centroid_y(&self) -> f64 {
        f64::from(self.sum_y) / f64::from(self.count)
    }
}

/// Порт `AmbienceBeds.Bed`.
struct Bed {
    first: AmbienceLayer,
    second: Option<AmbienceLayer>,
    category: Arc<SoundCategory>,
    position: Position,
}

impl Bed {
    fn update(&mut self, engine: &AudioEngine, now: u64, position: Position) {
        self.position = position;
        self.first.move_to(engine, position);
        self.first.tick(engine, now);

        // Второй слой — роскошь: нужен свободный голос.
        if self.second.is_none()
            && self.category.events.contains_key(&LAYER_TWO)
            && engine.can_take_extra_voice()
        {
            self.second = Some(AmbienceLayer::new(
                self.category.clone(),
                LAYER_TWO,
                Some(position),
                0,
            ));
        }
        if let Some(second) = self.second.as_mut() {
            second.move_to(engine, position);
            second.tick(engine, now);
        }
    }

    fn stop(&mut self, engine: &AudioEngine) {
        self.first.stop(engine);
        if let Some(second) = self.second.as_mut() {
            second.stop(engine);
        }
    }
}

/// Порт `AmbienceBeds`: кровати комнат и местности вокруг слушателя.
pub struct AmbienceBeds {
    categories: HashMap<String, Option<Arc<SoundCategory>>>,
    beds: Vec<(String, Bed)>,
}

impl Default for AmbienceBeds {
    fn default() -> Self {
        Self::new()
    }
}

impl AmbienceBeds {
    pub fn new() -> Self {
        Self {
            categories: HashMap::new(),
            beds: Vec::new(),
        }
    }

    /// `update(now, cells, listener)`: `cells` — имена категорий 11x11 тайлов
    /// вокруг слушателя построчно (`None`/пусто — тайл без звука).
    pub fn update(
        &mut self,
        engine: &AudioEngine,
        now: u64,
        cells: Option<&[Option<String>]>,
        listener: Position,
    ) {
        let regions = self.collect_regions(engine, cells);
        let winners = select_winners(regions);

        self.beds.retain_mut(|(name, bed)| {
            let keep = winners.iter().any(|(winner, _)| winner == name);
            if !keep {
                bed.stop(engine);
            }
            keep
        });

        for (name, region) in winners {
            let position = Position::new(
                listener.x + dead_zone(region.centroid_x() - GRID_CENTER as f64) as f32,
                listener.y + dead_zone(region.centroid_y() - GRID_CENTER as f64) as f32,
            );
            if let Some((_, bed)) = self.beds.iter_mut().find(|(key, _)| *key == name) {
                bed.update(engine, now, position);
            } else {
                let Some(category) = self.categories.get(&name).cloned().flatten() else {
                    continue;
                };
                let mut bed = Bed {
                    first: AmbienceLayer::new(category.clone(), LAYER_ONE, Some(position), 0),
                    second: None,
                    category,
                    position,
                };
                bed.update(engine, now, position);
                self.beds.push((name, bed));
            }
        }
    }

    /// `stop`: всё гаснет.
    pub fn stop(&mut self, engine: &AudioEngine) {
        for (_, bed) in self.beds.iter_mut() {
            bed.stop(engine);
        }
        self.beds.clear();
    }

    pub fn bed_count(&self) -> usize {
        self.beds.len()
    }

    pub fn bed_position(&self, category: &str) -> Option<Position> {
        self.beds
            .iter()
            .find(|(name, _)| name == category)
            .map(|(_, bed)| bed.position)
    }

    fn collect_regions(
        &mut self,
        engine: &AudioEngine,
        cells: Option<&[Option<String>]>,
    ) -> Vec<(String, Region)> {
        let mut regions: Vec<(String, Region)> = Vec::new();
        let Some(cells) = cells else {
            return regions;
        };
        for (i, name) in cells.iter().take(GRID_SIZE * GRID_SIZE).enumerate() {
            let Some(name) = name else { continue };
            if name.is_empty() {
                continue;
            }
            if !self.bed_category(engine, name) {
                continue;
            }
            let (x, y) = (i % GRID_SIZE, i / GRID_SIZE);
            match regions.iter_mut().find(|(key, _)| key == name) {
                Some((_, region)) => region.add(x, y),
                None => {
                    let mut region = Region::default();
                    region.add(x, y);
                    regions.push((name.clone(), region));
                }
            }
        }
        regions
    }

    /// `getBedCategory`: `true`, если у категории есть слой 1.
    fn bed_category(&mut self, engine: &AudioEngine, name: &str) -> bool {
        if !self.categories.contains_key(name) {
            let category = engine
                .category(name)
                .filter(|category| category.events.contains_key(&LAYER_ONE));
            self.categories.insert(name.to_string(), category);
        }
        self.categories.get(name).is_some_and(Option::is_some)
    }
}

/// `selectWinners`: сортировка по весу (стабильная, при равенстве побеждает
/// встреченная раньше), не больше `MAX_BEDS`.
fn select_winners(regions: Vec<(String, Region)>) -> Vec<(String, Region)> {
    let mut sorted = regions;
    sorted.sort_by_key(|(_, region)| std::cmp::Reverse(region.weight));
    sorted.truncate(MAX_BEDS);
    sorted
}

/// `deadZone`: кровать не ближе мёртвой зоны.
fn dead_zone(offset: f64) -> i32 {
    let abs = offset.abs();
    if abs <= f64::from(DEAD_ZONE) {
        return 0;
    }
    (offset.signum() * (abs - f64::from(DEAD_ZONE))).round() as i32
}

/// Порт `AmbienceDriver`: ведёт четыре слоя атмосферы.
pub struct AmbienceDriver {
    beds: AmbienceBeds,
    ambience: Option<AmbienceLayer>,
    atmos: Option<AmbienceLayer>,
    torch: Option<AmbienceLayer>,
    torch_position: Option<Position>,
    started: bool,
    torch_missing: bool,
}

impl AmbienceDriver {
    pub fn new() -> Self {
        Self {
            beds: AmbienceBeds::new(),
            ambience: None,
            atmos: None,
            torch: None,
            torch_position: None,
            started: false,
            torch_missing: false,
        }
    }

    /// `update(now, cells, listener, nearestTorch)`: `now` в миллисекундах.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        engine: &AudioEngine,
        now: u64,
        cells: Option<&[Option<String>]>,
        listener: Position,
        nearest_torch: Option<Position>,
        music_intensity: i32,
    ) {
        if !self.started {
            self.started = true;
            self.ambience = create_layer(engine, "AMBIENCE", AMBIENCE_EVENT, music_intensity);
            self.atmos = create_layer(engine, "ONE_SHOT_ATMOS", ONE_SHOT_ATMOS_EVENT, BED_PROPERTY);
        }

        if let Some(ambience) = self.ambience.as_mut() {
            ambience.property = music_intensity;
            ambience.tick(engine, now);
        }
        if let Some(atmos) = self.atmos.as_mut() {
            atmos.tick(engine, now);
        }
        self.beds.update(engine, now, cells, listener);
        self.update_torch(engine, now, listener, nearest_torch);
    }

    /// `stop`: всё гаснет.
    pub fn stop(&mut self, engine: &AudioEngine) {
        for layer in [&mut self.ambience, &mut self.atmos, &mut self.torch] {
            if let Some(layer) = layer.as_mut() {
                layer.stop(engine);
            }
        }
        self.ambience = None;
        self.atmos = None;
        self.torch = None;
        self.torch_position = None;
        self.beds.stop(engine);
        self.started = false;
        self.torch_missing = false;
    }

    fn update_torch(
        &mut self,
        engine: &AudioEngine,
        now: u64,
        listener: Position,
        nearest_torch: Option<Position>,
    ) {
        let mut scale = 0.0f32;
        if let Some(torch) = nearest_torch {
            let dx = f64::from(listener.x - torch.x);
            let dy = f64::from(listener.y - torch.y);
            let distance = (dx * dx + dy * dy).sqrt();
            scale = (1.0 - 0.25 * distance * distance).max(0.0) as f32;
        }
        if scale <= 0.0 {
            if let Some(torch) = self.torch.as_mut() {
                torch.stop(engine);
                self.torch = None;
                self.torch_position = None;
            }
            return;
        }

        if self.torch.is_none() {
            let category = if self.torch_missing {
                None
            } else {
                engine.category(OBJECT_TORCH)
            };
            let Some(category) = category.filter(|category| category.events.contains_key(&TORCH_EVENT)) else {
                self.torch_missing = true;
                return;
            };
            self.torch = Some(AmbienceLayer::new(
                category,
                TORCH_EVENT,
                nearest_torch,
                0,
            ));
        } else if nearest_torch != self.torch_position {
            if let (Some(torch), Some(position)) = (self.torch.as_mut(), nearest_torch) {
                torch.move_to(engine, position);
            }
        }
        self.torch_position = nearest_torch;
        if let Some(torch) = self.torch.as_mut() {
            torch.set_volume_scale(engine, Some(scale));
            torch.tick(engine, now);
        }
    }

    /// Для тестов.
    pub fn beds(&self) -> &AmbienceBeds {
        &self.beds
    }
}

impl Default for AmbienceDriver {
    fn default() -> Self {
        Self::new()
    }
}

fn create_layer(
    engine: &AudioEngine,
    category_name: &str,
    event_id: u32,
    property: i32,
) -> Option<AmbienceLayer> {
    let category = engine.category(category_name)?;
    if !category.events.contains_key(&event_id) {
        return None;
    }
    Some(AmbienceLayer::new(category, event_id, None, property))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn category() -> Arc<SoundCategory> {
        Arc::new(SoundCategory {
            name: "AMBIENCE".into(), folder: std::path::PathBuf::new(), channel_mask: 0,
            eax_environment: 0, eax_volume: 0.0, eax_decay: 0.0, eax_damping: 0.0,
            events: Default::default(),
        })
    }

    #[test]
    fn layer_schedules_from_the_started_voice_metadata() {
        let event = SoundEvent { id: 1, priority: 0, flags: 0, groups: Vec::new() };
        let mut layer = AmbienceLayer::new(category(), 1, None, 50);
        layer.accept_start(100, &event, StartedVoice {
            handle: SoundHandle(1, 1), duration_ms: 2100, delay_min: 250, delay_max: 250,
        });
        assert!(layer.scheduled);
        assert_eq!(layer.next_at, 2450);
    }

    #[cfg(not(windows))]
    #[test]
    fn stopping_ambience_preserves_unrelated_music_voice() {
        use crate::mixer::{MixCategory, SAMPLE_RATE};
        let engine = AudioEngine::new(std::env::temp_dir()).unwrap();
        let ambient = engine.play_pcm_stream(SAMPLE_RATE, MixCategory::Sfx);
        let music = engine.play_pcm_stream(SAMPLE_RATE, MixCategory::Music);
        assert!(!ambient.handle().is_none() && !music.handle().is_none());
        let mut driver = AmbienceDriver::new();
        driver.started = true;
        let mut layer = AmbienceLayer::new(category(), 1, None, 50);
        layer.live.push(ambient.handle());
        driver.ambience = Some(layer);
        driver.stop(&engine);
        assert!(!engine.is_playing(ambient.handle())); // worker FIFO barrier
        assert!(engine.is_playing(music.handle()));
        assert!(driver.ambience.is_none() && !driver.started);
    }
}
