//! Порт `toniarts.openkeeper.game.logic.DungeonHeartConstruction`.
//!
//! Строительство сердца: пока идёт постройка, центральную яму закрывает
//! плаг (`OBJECT_PLUG_ID`). Пока уровень ждёт начала (`delay`), на плаге
//! каждые `1 / ticksPerSecond` секунды играет статика (`223`). С началом
//! строительства играет эффект уровня (`225`), через 6 секунд плаг
//! разлетается собственным эффектом (id из объекта `96`), через 7 секунд
//! начинают проявляться арки (`314`), а через 11 секунд показываются шаги и
//! арки.
//!
//! Эффекты не рисуются в `ok-game`: порт возвращает их через
//! [`DungeonHeartConstruction::take_effects`], а `ok-render` передаёт их в
//! `EffectSystem` (порт `PlayerEntityViewState.showGeneratedEffect`).
//!
//! Оригинал: Copyright (C) 2014-2018 OpenKeeper, GPL-3.0-or-later.

use crate::game_time::GameTimeCounter;
use crate::world::{WorldObjectId, OBJECT_ARCHES_ID, OBJECT_BIG_STEPS_ID, OBJECT_PLUG_ID};

/// Порт `DungeonHeartConstruction.PLUG_REMOVAL_TIME`.
pub const PLUG_REMOVAL_TIME: f64 = 6.0;
/// Порт `DungeonHeartConstruction.PLUG_PIECES_FALL_TIME`.
///
/// В Java в этой точке начинается блок физики кусков плага, но он целиком
/// закомментирован (`// This I think is effect rather than real objects`),
/// поэтому в порте, как и в оригинале, отдельных эффектов здесь нет.
pub const PLUG_PIECES_FALL_TIME: f64 = 9.0;
/// Порт `DungeonHeartConstruction.CONSTRUCTION_TIME`.
pub const CONSTRUCTION_TIME: f64 = 11.0;
/// Порт `DungeonHeartConstruction.ARCHES_FADE_IN_TIME`.
pub const ARCHES_FADE_IN_TIME: f64 = 7.0;

/// Порт `DungeonHeartConstruction.PLUG_STATIC_LIT_EFFECT_ID`.
pub const PLUG_STATIC_LIT_EFFECT_ID: u16 = 223;
/// Порт `DungeonHeartConstruction.START_LEVEL_EFFECT_ID`.
pub const START_LEVEL_EFFECT_ID: u16 = 225;
/// Порт `DungeonHeartConstruction.ARCHES_FADE_IN_EFFECT_ID`.
pub const ARCHES_FADE_IN_EFFECT_ID: u16 = 314;

/// Один плаг сердца: позиция и владелец.
///
/// Порт элемента `dungeonHeartPlugs` и `dungeonHeartPositions`: Java находит
/// сущности плагов в `EntityData`, а позицию эффектов ставит на пол в центре
/// сердца. Владелец нужен для связи плага с его шагами и арками (как в
/// конструкторе Java).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeartPlug {
    /// jME-позиция плага: x, y (на полу), z = координата карты y.
    pub position: [f32; 3],
    /// Порт `Owner.ownerId`.
    pub owner_id: u8,
    /// Объект плага в мире: в момент разлёта удаляется из мира
    /// (`entityData.removeEntity`, Java DungeonHeartConstruction.java:192),
    /// а не только скрывается из вида.
    pub object: WorldObjectId,
}

/// Порт `GameEventService.emitEffect`: эффект и точка, где он играет.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeartEffect {
    pub effect_id: u16,
    pub position: [f32; 3],
}

/// Immutable view data for the renderer. Construction effects and removals
/// are simulation events; the renderer never advances these flags itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeartConstructionView {
    plug_removed: bool,
    complete: bool,
}

impl HeartConstructionView {
    pub fn object_visible(self, object_id: u8) -> bool {
        match object_id {
            OBJECT_PLUG_ID => !self.plug_removed,
            OBJECT_ARCHES_ID | OBJECT_BIG_STEPS_ID => self.complete,
            _ => true,
        }
    }

    pub fn done(self) -> bool {
        self.complete
    }

    pub fn visibility_phase(self) -> (bool, bool) {
        (self.plug_removed, self.complete)
    }
}

/// Порт `DungeonHeartConstruction`.
pub struct DungeonHeartConstruction {
    /// Порт `delay` — `TIME_BEFORE_DUNGEON_HEART_CONSTRUCTION_BEGINS`.
    delay: f32,
    /// Порт `GameTimeCounter.timeElapsed` (`double` в Java).
    time: GameTimeCounter,
    /// Порт `dungeonHeartPositions`: позиции плагов (на полу).
    plugs: Vec<HeartPlug>,
    /// Порт `tickTime`: `1.0 / ticksPerSecond`.
    tick_time: f64,
    /// Порт `plugEffectId`: `miscEffectId` объекта плага.
    plug_effect_id: u16,
    /// Порт `nextPlugStaticTime`.
    next_plug_static_time: f64,
    /// Порт `started`.
    started: bool,
    /// Порт `plugsRemoved`.
    plugs_removed: bool,
    /// Порт `archesFadingIn`.
    arches_fading_in: bool,
    /// Порт `done` (шаги и арки показаны).
    done: bool,
    /// Эффекты, ожидающие передачи в `ok-render`.
    pending_effects: Vec<HeartEffect>,
    /// Plugs to remove from the simulation world on this animation phase.
    pending_removed: Vec<WorldObjectId>,
}

impl DungeonHeartConstruction {
    /// Порт конструктора `DungeonHeartConstruction`.
    ///
    /// `ticks_per_second` — `GameLevel.getTicksPerSec()`, `plug_effect_id` —
    /// `ObjectData.getMiscEffectId()` объекта `OBJECT_PLUG_ID`,
    /// `plugs` — найденные плаги с их владельцами и позициями.
    pub fn new(
        delay: f32,
        ticks_per_second: u16,
        plug_effect_id: u16,
        plugs: Vec<HeartPlug>,
    ) -> Self {
        Self {
            delay,
            time: GameTimeCounter::new(),
            plugs,
            // Java `1.0 / ticksPerSecond`: деление double на int. Ноль даст
            // бесконечность, как и в Java (uint -> double).
            tick_time: 1.0 / ticks_per_second as f64,
            plug_effect_id,
            next_plug_static_time: 0.0,
            started: false,
            plugs_removed: false,
            arches_fading_in: false,
            done: false,
            pending_effects: Vec::new(),
            pending_removed: Vec::new(),
        }
    }

    /// Порт `processTick`.
    pub fn process_tick(&mut self, tpf: f32) {
        // Java вызывает super.processTick(tpf) до проверки done: время
        // продолжает идти и после завершения строительства.
        self.time.process_tick(tpf);

        if self.done {
            return;
        }

        // Пока уровень ждёт начала, плаг потрескивает статикой каждый игровой
        // тик. Сравнение с `delay` идёт по общему времени, а не по времени
        // строительства (как в Java).
        if self.time.time_elapsed() < self.delay as f64 {
            if self.time.time_elapsed() >= self.next_plug_static_time {
                self.trigger_at_hearts(PLUG_STATIC_LIT_EFFECT_ID);
                self.next_plug_static_time = self.time.time_elapsed() + self.tick_time;
            }
            return;
        }

        if !self.started {
            self.trigger_at_hearts(START_LEVEL_EFFECT_ID);
            self.started = true;
        }

        // Шаги строительства считаются от начала строительства; уровень
        // может задержать его (`delay`).
        let construction_time_elapsed = self.time.time_elapsed() - self.delay as f64;

        // Плаг всегда исчезает до появления шагов и арок, даже если тик
        // перескочил его время. В Java сущность плага удаляется, а на её
        // месте играет собственный эффект (разлёт кусков).
        if !self.plugs_removed && construction_time_elapsed > PLUG_REMOVAL_TIME {
            for plug in &self.plugs {
                self.pending_effects.push(HeartEffect {
                    effect_id: self.plug_effect_id,
                    position: plug.position,
                });
                // Java: `entityData.removeEntity(entityId)` (строка 192) —
                // плаг уходит из мира, вызывающий удаляет его объектом.
                self.pending_removed.push(plug.object);
            }
            self.plugs_removed = true;
        }

        if !self.arches_fading_in && construction_time_elapsed >= ARCHES_FADE_IN_TIME {
            self.trigger_at_hearts(ARCHES_FADE_IN_EFFECT_ID);
            self.arches_fading_in = true;
        }

        // Порт цикла `for (EntityId entityId : dungeonHeartPlugs)`: `done`
        // выставляется только при наличии плагов (иначе в Java цикл пуст).
        // Отдельного состояния 9 секунд нет: физика кусков в Java
        // закомментирована, см. `PLUG_PIECES_FALL_TIME`.
        if construction_time_elapsed > CONSTRUCTION_TIME && !self.plugs.is_empty() {
            self.done = true;
            // Java после `done` очищает все коллекции, включая позиции.
            self.plugs.clear();
        }
    }

    /// Порт `triggerAtHearts`: эффект играет у каждого сердца.
    fn trigger_at_hearts(&mut self, effect_id: u16) {
        for plug in &self.plugs {
            self.pending_effects.push(HeartEffect {
                effect_id,
                position: plug.position,
            });
        }
    }

    /// Забрать накопленные эффекты (порт `gameEventService.emitEffect`).
    ///
    /// Вызывающий (`ok-render`) передаёт их в `EffectSystem::spawn`.
    pub fn take_effects(&mut self) -> Vec<HeartEffect> {
        std::mem::take(&mut self.pending_effects)
    }

    /// Забрать плаги, подлежащие удалению из мира (`removeEntity` в Java).
    pub fn take_removed_plugs(&mut self) -> Vec<WorldObjectId> {
        std::mem::take(&mut self.pending_removed)
    }

    /// Порт `ObjectViewState.visible` для объектов сердца.
    ///
    /// Плаг виден до удаления; шаги и арки скрыты, пока строительство не
    /// закончится; остальные объекты не затрагиваются.
    pub fn object_visible(&self, object_id: u8) -> bool {
        self.view().object_visible(object_id)
    }

    pub fn view(&self) -> HeartConstructionView {
        HeartConstructionView { plug_removed: self.plugs_removed, complete: self.done }
    }

    /// Строительство завершено — сцену больше не нужно перестраивать
    /// из-за смены видимости.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Фаза видимости объектов сердца (плаг убран, строительство завершено) —
    /// ключ кеша статической геометрии.
    pub fn visibility_phase(&self) -> (bool, bool) {
        (self.plugs_removed, self.done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{
        WorldObjectId, FLOOR_HEIGHT, OBJECT_ARCHES_ID, OBJECT_BIG_STEPS_ID, OBJECT_PLUG_ID,
    };

    const PLUG_EFFECT_ID: u16 = 208;
    const TICKS_PER_SECOND: u16 = 4;
    const TICK: f32 = 1.0 / 60.0;

    fn heart(delay: f32) -> DungeonHeartConstruction {
        DungeonHeartConstruction::new(
            delay,
            TICKS_PER_SECOND,
            PLUG_EFFECT_ID,
            vec![HeartPlug {
                position: [0.0, FLOOR_HEIGHT, 0.0],
                owner_id: 3,
                object: WorldObjectId(7),
            }],
        )
    }

    fn run_for(construction: &mut DungeonHeartConstruction, seconds: f32) {
        for _ in 0..(seconds / TICK).round() as usize {
            construction.process_tick(TICK);
        }
    }

    fn count_effects(effects: &[HeartEffect], effect_id: u16) -> usize {
        effects
            .iter()
            .filter(|effect| effect.effect_id == effect_id)
            .count()
    }

    #[test]
    fn construction_visibility_times_match_original() {
        let mut heart = heart(0.0);
        assert!(heart.object_visible(OBJECT_PLUG_ID));
        assert!(!heart.object_visible(OBJECT_BIG_STEPS_ID));
        assert!(!heart.object_visible(OBJECT_ARCHES_ID));
        assert_eq!(heart.visibility_phase(), (false, false));

        // PLUG_REMOVAL_TIME = 6, сравнение строгое: ровно 6.0 ещё не убирает.
        run_for(&mut heart, 5.9);
        assert!(heart.object_visible(OBJECT_PLUG_ID));
        assert!(!heart.object_visible(OBJECT_BIG_STEPS_ID));
        run_for(&mut heart, 0.2);
        assert!(!heart.object_visible(OBJECT_PLUG_ID));
        assert!(!heart.object_visible(OBJECT_ARCHES_ID));
        assert_eq!(heart.visibility_phase(), (true, false));

        // CONSTRUCTION_TIME = 11, шаги и арки появляются после него.
        run_for(&mut heart, 5.0);
        assert!(heart.done());
        assert!(heart.object_visible(OBJECT_BIG_STEPS_ID));
        assert!(heart.object_visible(OBJECT_ARCHES_ID));
        assert_eq!(heart.visibility_phase(), (true, true));
    }

    #[test]
    fn delay_shifts_construction_start() {
        let mut heart = heart(15.0);

        run_for(&mut heart, 20.9);
        assert!(heart.object_visible(OBJECT_PLUG_ID));
        assert!(!heart.object_visible(OBJECT_ARCHES_ID));

        run_for(&mut heart, 0.2);
        assert!(!heart.object_visible(OBJECT_PLUG_ID));
        assert!(!heart.object_visible(OBJECT_ARCHES_ID));

        run_for(&mut heart, 5.0);
        assert!(heart.done());
        assert!(heart.object_visible(OBJECT_BIG_STEPS_ID));
        assert!(heart.object_visible(OBJECT_ARCHES_ID));
    }

    #[test]
    fn plug_is_removed_even_if_a_tick_skips_past_the_whole_construction() {
        let mut heart = heart(0.0);

        heart.process_tick(12.0);

        assert!(!heart.object_visible(OBJECT_PLUG_ID));
        assert!(heart.object_visible(OBJECT_BIG_STEPS_ID));
        assert!(heart.object_visible(OBJECT_ARCHES_ID));
        assert!(heart.done());
    }

    #[test]
    fn level_starts_with_its_effect_at_the_heart() {
        let mut heart = heart(0.0);

        heart.process_tick(TICK);
        let effects = heart.take_effects();

        assert_eq!(count_effects(&effects, START_LEVEL_EFFECT_ID), 1);
        assert_eq!(count_effects(&effects, PLUG_STATIC_LIT_EFFECT_ID), 0);
    }

    #[test]
    fn plug_crackles_with_static_while_the_level_waits() {
        let mut heart = heart(15.0);

        run_for(&mut heart, 2.0);
        let effects = heart.take_effects();

        // Every game tick, four a second.
        assert_eq!(count_effects(&effects, PLUG_STATIC_LIT_EFFECT_ID), 8);
        assert_eq!(count_effects(&effects, START_LEVEL_EFFECT_ID), 0);
    }

    #[test]
    fn plug_breaks_apart_with_its_effect() {
        let mut heart = heart(0.0);

        run_for(&mut heart, 5.9);
        let effects = heart.take_effects();
        assert_eq!(count_effects(&effects, PLUG_EFFECT_ID), 0);

        run_for(&mut heart, 0.2);
        let effects = heart.take_effects();
        assert_eq!(count_effects(&effects, PLUG_EFFECT_ID), 1);
        // Плаг уходит из мира (`removeEntity`), а не только скрывается.
        assert_eq!(heart.take_removed_plugs(), vec![WorldObjectId(7)]);
        assert!(heart.take_removed_plugs().is_empty());
    }

    #[test]
    fn arches_fade_in_with_their_effect() {
        let mut heart = heart(0.0);

        run_for(&mut heart, 6.9);
        let effects = heart.take_effects();
        assert_eq!(count_effects(&effects, ARCHES_FADE_IN_EFFECT_ID), 0);

        run_for(&mut heart, 0.2);
        let effects = heart.take_effects();
        assert_eq!(count_effects(&effects, ARCHES_FADE_IN_EFFECT_ID), 1);
    }

    #[test]
    fn no_extra_effects_between_the_pieces_fall_and_construction_end() {
        let mut heart = heart(0.0);

        // Физика кусков в Java закомментирована: между 9 и 11 секундами
        // новых эффектов нет.
        run_for(&mut heart, 9.1);
        let _ = heart.take_effects();
        assert!(!heart.done());

        run_for(&mut heart, 1.5);
        assert!(heart.take_effects().is_empty());
        assert!(!heart.done());

        run_for(&mut heart, 0.5);
        assert!(heart.done());
    }

    #[test]
    fn effects_play_on_the_floor_in_the_middle_of_the_heart() {
        let mut heart = heart(0.0);

        heart.process_tick(TICK);
        let effects = heart.take_effects();

        assert_eq!(
            effects[0].position,
            [0.0, FLOOR_HEIGHT, 0.0],
            "эффект должен играть на полу в центре сердца"
        );
    }

    #[test]
    fn every_heart_gets_its_own_effects() {
        let mut heart = DungeonHeartConstruction::new(
            0.0,
            TICKS_PER_SECOND,
            PLUG_EFFECT_ID,
            vec![
                HeartPlug {
                    position: [10.0, FLOOR_HEIGHT, 20.0],
                    owner_id: 3,
                    object: WorldObjectId(0),
                },
                HeartPlug {
                    position: [30.0, FLOOR_HEIGHT, 40.0],
                    owner_id: 4,
                    object: WorldObjectId(1),
                },
            ],
        );

        heart.process_tick(TICK);
        let effects = heart.take_effects();

        assert_eq!(count_effects(&effects, START_LEVEL_EFFECT_ID), 2);
    }
}
