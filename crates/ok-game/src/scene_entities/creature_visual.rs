//! Owned single-player creature presentation facts. No path, AI controller,
//! mutable simulation entity, or per-frame renderer state crosses threads.
use std::collections::HashMap;
use ok_assets::kwd::{KwdFile, art::ArtResourceData, creatures::animation_type as animation};
use crate::world::{AiState, CreatureCondition, MoodTask, World, WorldCreature, WorldCreatureId};
const ELECTRIC_CHAIR_OBJECT_ID: u8 = 61;
const ELECTROCUTION_SECONDS: f64 = 3.;
/// `CreatureFall.FallType` в объёме, который виден рендеру, плюс две фазы
/// восстановления после приземления (`FALLEN`/`GETTING_UP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallPhase {
    /// `DROPPED`: падает из руки, приземляется оглушённым (`FALLBACK`).
    Dropped,
    /// `CONJURED`: вызванное существо приземляется стоя (`IDLE_1`).
    #[allow(dead_code)]
    Conjured,
    /// `PORTAL_DROP`: проваливается в портал, барахтается (`IN_HAND`).
    PortalDrop,
    /// `FALLEN`: лежит после приземления (`FALLBACK`).
    Fallen,
    /// `GETTING_UP`: встаёт (`GET_UP`).
    GettingUp,
}

/// Вход выбора анимации — перенос `CreatureViewSystem.processTick` на
/// доступные рендеру поля `WorldCreature`.
/// Вид работы по тайлам для анимации (`TaskType` в Java): зеркало
/// `DigWorkKind` из ok-game (код приходит через `DigWork.kind_code`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigKindView {
    Dig,
    ClaimTile,
    ClaimRoom,
    RepairWall,
    ClaimWall,
}

impl DigKindView {
    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::ClaimTile,
            2 => Self::ClaimRoom,
            3 => Self::RepairWall,
            4 => Self::ClaimWall,
            _ => Self::Dig,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AnimInput {
    pub condition: CreatureCondition,
    pub hand_carried: bool,
    pub navigation: bool,
    /// `PossessedMovement.SPEED_RUN` (в Rust вселение не перенесено).
    pub run: bool,
    pub fall: Option<FallPhase>,
    pub ai_state: Option<AiState>,
    /// Текущий вид работы по тайлам; `None` — такой работы нет.
    pub dig_kind: Option<DigKindView>,
    pub research_work: bool,
    /// Задача `Train` назначена (гейта `taskStarted` у Java нет).
    pub training: bool,
    /// `Train` по настенной мишени (`wallTarget`/`targetEntity != null`):
    /// в Java это `CAST_SPELL`, по манекену — `MELEE_ATTACK`.
    pub training_wall_target: bool,
    /// Задача из «default»-ветки Java `getAnimation(TaskComponent)`
    /// (`STAND_STILL`): перевозка (`FETCH_*`/`CARRY_*`/`DELIVER_*`:
    /// ящики, тела, пленные, золото), `GUARD`, `COLLECT_PAY`, задачи логова
    /// (`CLAIM_LAIR`/`GO_TO_SLEEP`) и настроения, кроме `Sulk`/`Leave`.
    /// В Java наличие задачи бьёт ветку состояния уже без задачи.
    pub default_task_work: bool,
    /// Анимация `Manufacture` (`MANUFACTURING` или `MELEE_ATTACK`); 0 — задачи нет.
    pub manufacture_animation: u8,
    pub eat_work: bool,
    /// `EatWork.started`: существо у еды, а не в пути к ней.
    pub eat_started: bool,
    pub pray_work: bool,
    /// The gem has actually been collected, not just assigned to this Reaper.
    pub carrying_portal_gem: bool,
    pub imprisoned: bool,
    pub tortured: bool,
    /// Задача `Gamble`: есть работа, она начата (`taskStarted`) и
    /// сколько секунд идёт игра у стола.
    pub gamble_present: bool,
    pub gamble_started: bool,
    pub gamble_elapsed: f32,
    /// Есть ли у вида анимации `HAPPY` / `RESEARCHING` (ресурс не `None`).
    pub gamble_has_happy: bool,
    pub gamble_has_researching: bool,
    /// Длительность опорной анимации цикла азартной игры (секунды).
    pub gamble_cycle_len: f32,
    /// Задача `Torture` палача бьёт жертву на устройстве (хлыст).
    pub torture_whip: bool,
    /// Устройство добровольца-палача (object id), если он сам на устройстве.
    pub torture_device: Option<u8>,
    /// Устройство жертвы (object id), если существо — жертва пыток.
    pub tortured_device: Option<u8>,
    /// Электростул сейчас в фазе шока (скелет), а не сидения (стул).
    pub device_chair_skeleton: bool,
    /// Задача настроения `Sulk` и время её исполнения.
    pub sulking: bool,
    pub sulk_elapsed: f32,
    /// Длительность анимации `ANGRY` (секунды, 0 — нет данных).
    pub sulk_angry_len: f32,
    /// Вселённое существо: есть ли движение и активен ли взмах атаки
    /// (половина перезарядки после взмаха, как в Java).
    pub possessed: bool,
    pub possessed_moving: bool,
    pub possessed_attack: bool,
    /// `CreatureMeleeAttack.swipe`: текущий взмах — `SWIPE`.
    pub swipe: bool,
    /// Секунды с входа в `CELEBRATING`; длина `DANCE` (0 — танца нет).
    pub celebrating_elapsed: Option<f32>,
    pub dance_len: f32,
    /// Анимация, которую вид уже играет; 0 — неизвестна (новое существо).
    /// Ветка «нет AI» в Java оставляет её без изменений.
    pub current_animation: u8,
}

impl AnimInput {
    #[allow(clippy::too_many_arguments)]
    fn from_creature(
        world: &World,
        id: WorldCreatureId,
        creature: &WorldCreature,
        fall: Option<FallPhase>,
        kwd: &ok_assets::kwd::KwdFile,
        current_animation: u8,
    ) -> Self {
        let now = world.game_time();
        let creature_id = creature.creature_id;

        // Задача `Gamble` (`casino.rs`): поля `elapsed`/`seconds_gambled`
        // видны только модулю `world`, наружу отданы аксессоры существа.
        let gamble_work = creature.gamble_work();
        let gamble_cycle_len = if has_animation(kwd, creature_id, animation::RESEARCHING) {
            animation_seconds(kwd, creature_id, animation::RESEARCHING)
        } else if has_animation(kwd, creature_id, animation::HAPPY) {
            animation_seconds(kwd, creature_id, animation::HAPPY)
        } else {
            animation_seconds(kwd, creature_id, animation::IDLE_1)
        };

        // Пытки: палач с хлыстом или доброволец на устройстве; жертва —
        // устройство и фаза электростула. У жертвы время посадки
        // восстанавливается из `torture_check_time - time_tortured *
        // интервал` (`next_shock_time` в `torture.rs` приватно): шок
        // идёт первые 3 с каждого 6-секундного цикла от посадки.
        let (torture_whip, torture_device) = match creature.torture_work() {
            Some(work) if work.whip => (true, None),
            Some(work) => (
                false,
                world.object(work.device).map(|object| object.object_id),
            ),
            None => (false, None),
        };
        let tortured_device = creature
            .tortured_info()
            .and_then(|info| world.object(info.device))
            .map(|object| object.object_id);
        let device_chair_skeleton = if tortured_device == Some(ELECTRIC_CHAIR_OBJECT_ID) {
            let tps = f64::from(world.logic_ticks_per_second().max(1));
            let interval = (tps + 1.0) / tps;
            creature.tortured_info().is_some_and(|info| {
                let seated_at = info.torture_check_time - info.time_tortured * interval;
                (now - seated_at).rem_euclid(2.0 * ELECTROCUTION_SECONDS) < ELECTROCUTION_SECONDS
            })
        } else if torture_device == Some(ELECTRIC_CHAIR_OBJECT_ID) {
            // Доброволец: времени посадки в задаче нет, фаза — от входа
            // в состояние WORK (приближение, см. отчёт).
            (now - creature.state_started_at())
                .rem_euclid(2.0 * ELECTROCUTION_SECONDS)
                < ELECTROCUTION_SECONDS
        } else {
            false
        };

        // Вселение: взмах виден половину перезарядки после старта
        // взмаха (`getPossessedAnimation`); без старта — по намерению.
        let possessed_movement = creature.possessed_movement();
        let possessed_attack = possessed_movement.is_some_and(|movement| {
            let melee = creature.melee();
            match melee.started_at {
                Some(started) if melee.recharge > 0.0 => {
                    now >= started && now < started + f64::from(melee.recharge) / 2.0
                }
                _ => movement.is_attack_pending(),
            }
        });

        let has_dance = has_animation(kwd, creature_id, animation::DANCE);
        let dance_len = if has_dance {
            let seconds = animation_seconds(kwd, creature_id, animation::DANCE);
            if seconds > 0.0 { seconds } else { 1.0 }
        } else {
            0.0
        };

        Self {
            condition: creature.condition,
            hand_carried: creature.hand_carried(),
            navigation: creature.navigation().is_some(),
            // `PossessedMovement.SPEED_RUN` не перенесён (N1), поэтому RUN
            // выбирается только когда флаг явно выставлен вызывающим;
            // вселённое существо ведёт отдельная ветка ниже.
            run: false,
            fall,
            ai_state: creature.ai_state(),
            dig_kind: creature
                .dig_work()
                .map(|work| DigKindView::from_code(work.kind_code())),
            research_work: creature.research_work().is_some(),
            training: creature.train_work().is_some(),
            training_wall_target: creature
                .train_work()
                .is_some_and(|work| work.wall_target.is_some()),
            // `HaulWork`/`GuardWork`/`PayWork`/`LairWork` и настроение,
            // кроме `Sulk` (выше) и `Leave` (падение в портал выше):
            // все — `default`-ветка Java, `STAND_STILL` на месте.
            default_task_work: creature.haul_work().is_some()
                || creature.collect_work().is_some()
                || world.gold_work_target(id).is_some()
                || creature.guard_work().is_some()
                || creature.pay_work().is_some()
                || creature.lair_work().is_some()
                || creature.mood_work().is_some_and(|work| {
                    !matches!(work.task, MoodTask::Sulk | MoodTask::Leave { .. })
                }),
            // `CreatureViewSystem.getManufactureAnimation`: только
            // настоящий ресурс (не `ArtResourceData::None`).
            manufacture_animation: if creature.manufacture_work().is_some() {
                if has_animation(kwd, creature_id, animation::MANUFACTURING) {
                    animation::MANUFACTURING
                } else {
                    animation::MELEE_ATTACK
                }
            } else {
                0
            },
            eat_work: creature.eat_work().is_some(),
            eat_started: creature.eat_work().is_some_and(|work| work.started),
            pray_work: creature.pray_work().is_some(),
            carrying_portal_gem: world.portal_gem_collected_by(id),
            imprisoned: creature.is_imprisoned(),
            tortured: creature.is_tortured(),
            gamble_present: gamble_work.is_some(),
            gamble_started: gamble_work.is_some_and(|work| work.started),
            gamble_elapsed: creature.gamble_elapsed().unwrap_or(0.0),
            gamble_has_happy: has_animation(kwd, creature_id, animation::HAPPY),
            gamble_has_researching: has_animation(kwd, creature_id, animation::RESEARCHING),
            gamble_cycle_len,
            torture_whip,
            torture_device,
            tortured_device,
            device_chair_skeleton,
            sulking: creature.is_sulking(),
            sulk_elapsed: creature.mood_work().map_or(0.0, |work| work.duration),
            sulk_angry_len: animation_seconds(kwd, creature.creature_id, animation::ANGRY),
            possessed: possessed_movement.is_some(),
            possessed_moving: possessed_movement
                .is_some_and(|movement| movement.direction != [0.0, 0.0]),
            possessed_attack,
            swipe: creature.melee().swipe,
            celebrating_elapsed: (creature.ai_state() == Some(AiState::Celebrating))
                .then(|| (now - creature.state_started_at()).max(0.0) as f32),
            dance_len,
            current_animation,
        }
    }

    /// Вход hand-viewport: `InHandLoader` создаёт `CreatureViewControl`
    /// сразу с `Creature.AnimationType.IN_HAND`, поэтому мировой приоритет
    /// падения/ходьбы к руке не применяется.
    pub fn hand_view() -> Self {
        Self {
            condition: CreatureCondition::Mobile,
            hand_carried: true,
            navigation: false,
            run: false,
            fall: None,
            ai_state: None,
            dig_kind: None,
            research_work: false,
            training: false,
            training_wall_target: false,
            default_task_work: false,
            manufacture_animation: 0,
            eat_work: false,
            eat_started: false,
            pray_work: false,
            carrying_portal_gem: false,
            imprisoned: false,
            tortured: false,
            gamble_present: false,
            gamble_started: false,
            gamble_elapsed: 0.0,
            gamble_has_happy: false,
            gamble_has_researching: false,
            gamble_cycle_len: 0.0,
            torture_whip: false,
            torture_device: None,
            tortured_device: None,
            device_chair_skeleton: false,
            sulking: false,
            sulk_elapsed: 0.0,
            sulk_angry_len: 0.0,
            possessed: false,
            possessed_moving: false,
            possessed_attack: false,
            swipe: false,
            celebrating_elapsed: None,
            dance_len: 0.0,
            current_animation: 0,
        }
    }
}

/// Есть ли настоящая анимация: ресурс есть и его тип не `None`
/// (`hasAnimation` в Java; в порте тип `None` — это `ArtResourceData::None`).
pub fn has_animation(kwd: &KwdFile, creature_id: i16, kind: u8) -> bool {
    kwd.creatures
        .as_ref()
        .and_then(|defs| defs.get(&creature_id))
        .and_then(|def| def.animation(kind))
        .is_some_and(|resource| !matches!(resource.data, ArtResourceData::None))
}

/// Длительность анимации существа по данным KWD (секунды).
pub fn animation_seconds(kwd: &KwdFile, creature_id: i16, kind: u8) -> f32 {
    let Some(resource) = kwd
        .creatures
        .as_ref()
        .and_then(|defs| defs.get(&creature_id))
        .and_then(|def| def.animation(kind))
    else {
        return 0.0;
    };
    match resource.data {
        ArtResourceData::AnimatingMesh { frames, fps, .. } if frames > 0 && fps > 0 => {
            frames as f32 / fps as f32
        }
        _ => 0.0,
    }
}

/// Simulation-owned observation of one creature; interpolation and clips remain renderer-local.
#[derive(Debug, Clone, Copy)]
pub struct CreatureVisual {
    pub id: WorldCreatureId,
    pub creature_id: i16,
    pub position: [f32; 3],
    pub animation: AnimInput,
    pub falling: bool,
    pub conjured_falling: bool,
    pub portal_drop: bool,
    pub fall_recovery: Option<f32>,
    /// None at a non-visible or invalid tile. Do not emit sound there.
    pub visible_tile: Option<(u16,u16)>,
    pub in_water: bool,
    /// Is carrying an existing load, not merely walking toward its pickup.
    pub hauling: bool,
}
impl CreatureVisual {
    pub fn capture(world: &World, kwd: &KwdFile, id: WorldCreatureId, creature: &WorldCreature) -> Self {
        let visible_tile = crate::movement::position_tile(creature.pose.position)
            .filter(|&(x, y)| !creature.hand_carried() && world.is_visible(x, y));
        Self { id, creature_id: creature.creature_id, position: creature.position(),
            animation: AnimInput::from_creature(world, id, creature, None, kwd, 0),
            falling: creature.is_falling(), conjured_falling: creature.is_conjured_falling(),
            portal_drop: matches!(creature.mood_work().map(|work| work.task), Some(MoodTask::Leave { .. })),
            fall_recovery: creature.fall_recovery_remaining(), visible_tile,
            in_water: visible_tile.is_some_and(|(x,y)| world.is_water(kwd, x,y)),
            hauling: creature.haul_work().and_then(|work| work.object_in_transit())
                .is_some_and(|object| world.object(object).is_some()),
        }
    }
}
/// All active creatures in simulator iteration order, including carried ones.
/// Rendering and footsteps explicitly gate fog; hand lookup must not use
/// visible-only SceneCreature rows because an in-hand creature has no tile view.
#[derive(Debug, Default)]
pub struct CreatureVisuals {
    pub rows: Vec<CreatureVisual>,
    pub logic_hz: u16,
    by_id: HashMap<WorldCreatureId,usize>,
}
impl CreatureVisuals {
    pub fn capture(world: &World, kwd: &KwdFile) -> Self {
        let mut value = Self::default();
        value.observe(world, kwd);
        value
    }
    pub fn observe(&mut self, world: &World, kwd: &KwdFile) {
        self.rows.clear();
        self.by_id.clear();
        self.logic_hz = world.logic_ticks_per_second();
        for (id, creature) in world.creatures() {
            self.by_id.insert(id, self.rows.len());
            self.rows.push(CreatureVisual::capture(world, kwd, id, creature));
        }
        // Creature/corpse loads own the reverse reference. Preserve their
        // current hauler by ID; the carried creature never plays the drag.
        for hauler in world.creatures().filter_map(|(_, creature)| creature.hauled_by()) {
            if let Some(index) = self.by_id.get(&hauler) {
                self.rows[*index].hauling = true;
            }
        }
    }
    pub fn get(&self, id: WorldCreatureId) -> Option<&CreatureVisual> {
        self.by_id.get(&id).and_then(|i| self.rows.get(*i))
    }
}
