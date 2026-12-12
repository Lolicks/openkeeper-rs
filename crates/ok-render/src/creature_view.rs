//! Состояния `CreatureViewSystem` и проигрывание KMF в `CreatureViewControl`.
//!
//! Порт выбора анимации из `CreatureViewSystem.processTick` (Java 107-166,
//! 262-318): приоритет падения, ходьбы, смерти, бессознательного состояния,
//! плена/пыток, затем состояние `CreatureAi` и задачи работы.
//!
//! Зацикливание — порт `AnimationLoader.getLoopModeOnChannel` /
//! `onAnimationDone` и `CreatureViewControl.isStopAnimation`.

use std::collections::HashMap;

use ok_assets::kwd::art::{art_resource_flag, ArtResource, ArtResourceData};
use ok_assets::kwd::creatures::animation_type as animation;
use ok_assets::kwd::KwdFile;
use ok_game::world::{
    AiState, CreatureCondition, MoodTask, WorldCreature, WorldCreatureId, FLOOR_HEIGHT,
};
use ok_game::World;

use crate::mesh_cache::{AnimationInfo, MeshCache, MeshData};

const CLIP_FPS: f32 = 30.0;
/// Допуск «существо ещё в воздухе» (мировые единицы; тайл = 1).
const FLOOR_EPSILON: f32 = 0.01;

#[derive(Default)]
pub(crate) struct CreatureViews(HashMap<WorldCreatureId, CreatureView>);

struct CreatureView {
    animation: u8,
    clip_time: f64,
    last_position: [f32; 2],
    /// `CreatureViewControl.isStopAnimation`: работа/ходьба/рука повторяются.
    repeat: bool,
    /// `InHand`: существо скрыто из мира и рисуется hand-viewport-ом.
    hidden_in_world: bool,
    /// Фаза `CreatureFall` (порт `CreatureFallSystem` + `CreatureViewSystem`).
    fall_phase: Option<FallPhase>,
    /// Время в `FALLEN`/`GETTING_UP` после приземления (секунды).
    recovery_elapsed: f32,
}

/// `CreatureFall.FallType` в объёме, который виден рендеру, плюс две фазы
/// восстановления после приземления (`FALLEN`/`GETTING_UP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FallPhase {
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

impl CreatureViews {
    /// Как в `CreatureViewSystem`, состояние меняется в конце такта логики,
    /// а не в момент, когда отдельный такт движения удалил `Navigation`.
    pub(crate) fn observe(&mut self, world: &World, kwd: &KwdFile) {
        self.0.retain(|id, _| world.creature(*id).is_some());
        for (id, creature) in world.creatures() {
            let fallback = animation_seconds(kwd, creature.creature_id, animation::FALLBACK);
            // Новая запись стартует с нулём; у существующей фаза уже
            // обновляется в `advance` по времени кадра.
            let mut recovery_elapsed = self.0.get(&id).map_or(0.0, |v| v.recovery_elapsed);
            let phase = infer_fall_phase(creature, 0.0, fallback, &mut recovery_elapsed);
            let input = AnimInput::from_creature(creature, phase, kwd);
            let animation = choose_animation(input);
            let repeat = animation_repeats(input);
            let hidden = hidden_in_world(creature);
            let view = self.0.entry(id).or_insert(CreatureView {
                animation,
                clip_time: 0.0,
                last_position: creature.pose.position,
                repeat,
                hidden_in_world: hidden,
                fall_phase: phase,
                recovery_elapsed,
            });
            view.fall_phase = phase;
            view.recovery_elapsed = recovery_elapsed;
            view.hidden_in_world = hidden;
            if view.animation != animation {
                view.animation = animation;
                view.clip_time = 0.0;
            }
            view.repeat = repeat;
        }
    }

    pub(crate) fn advance(&mut self, world: &World, kwd: &KwdFile, dt: f32) {
        let Some(definitions) = &kwd.creatures else {
            return;
        };
        for (id, creature) in world.creatures() {
            let Some(view) = self.0.get_mut(&id) else {
                continue;
            };
            // Подъём/сброс могут случиться между тактами логики, поэтому
            // флаг обновляется и в кадровом `advance`.
            view.hidden_in_world = hidden_in_world(creature);
            // `CreatureFallSystem`: FALLEN/GETTING_UP отсчитываются по кадрам,
            // а `CreatureViewSystem` в это время показывает FALLBACK/GET_UP.
            let fallback = animation_seconds(kwd, creature.creature_id, animation::FALLBACK);
            let phase = infer_fall_phase(
                creature,
                dt,
                fallback,
                &mut view.recovery_elapsed,
            );
            if phase != view.fall_phase {
                view.fall_phase = phase;
                let input = AnimInput::from_creature(creature, phase, kwd);
                let animation = choose_animation(input);
                view.repeat = animation_repeats(input);
                if view.animation != animation {
                    view.animation = animation;
                    view.clip_time = 0.0;
                }
            }
            let position = creature.pose.position;
            let speed = if matches!(view.animation, animation::WALK | animation::RUN) {
                definitions
                    .get(&creature.creature_id)
                    .and_then(|def| def.animation(view.animation))
                    .map_or(1.0, |resource| {
                        walk_speed(
                            &resource.data,
                            position[0] - view.last_position[0],
                            position[1] - view.last_position[1],
                            dt,
                            world.logic_ticks_per_second(),
                        )
                    })
            } else {
                1.0
            };
            view.last_position = position;
            view.clip_time += f64::from(dt * speed);
        }
    }

    pub(crate) fn mesh(
        &self,
        id: WorldCreatureId,
        creature: &WorldCreature,
        kwd: &KwdFile,
        meshes: &mut MeshCache,
    ) -> Option<MeshData> {
        // `CreatureViewSystem` в Java не видит `InHand`-существо: у него
        // снят `Position`. Мировой меш не отдаём; для руки — `hand_mesh`.
        if hidden_in_world(creature) {
            return None;
        }
        self.hand_mesh(id, creature, kwd, meshes)
    }

    /// Меш для hand-viewport (`InHandLoader`): то же, что [`Self::mesh`],
    /// но поднятое существо не скрывается — его рисует hand-viewport.
    #[allow(dead_code)] // Интегратор hand-viewport ещё не подключён.
    pub(crate) fn hand_mesh(
        &self,
        id: WorldCreatureId,
        creature: &WorldCreature,
        kwd: &KwdFile,
        meshes: &mut MeshCache,
    ) -> Option<MeshData> {
        let view = self.0.get(&id)?;
        let resource = kwd
            .creatures
            .as_ref()?
            .get(&creature.creature_id)?
            .animation(view.animation)?;
        let Some(main) = meshes.animation_info(&resource.name) else {
            return meshes.get(&resource.name).cloned();
        };
        let start = companion(
            resource,
            art_resource_flag::HAS_START_ANIMATION,
            "Start",
            meshes,
        );
        let end = companion(
            resource,
            art_resource_flag::HAS_END_ANIMATION,
            "End",
            meshes,
        );
        // `CreatureViewControl.isStopAnimation` + `AnimationLoader`:
        // ходьба/рука/работа повторяются, остальные проигрываются один раз.
        let mode = loop_mode(main.cycle, view.repeat);
        let (part, frame) = clip_pose(
            view.clip_time,
            start.as_ref().map_or(0, |(_, frames)| *frames),
            main,
            end.as_ref().map_or(0, |(_, frames)| *frames),
            mode,
        );
        let name = match part {
            ClipPart::Start => &start.as_ref()?.0,
            ClipPart::Main => &resource.name,
            ClipPart::End => &end.as_ref()?.0,
        };
        meshes.get_frame(name, frame as f32)
    }

    /// `fps` анимированной текстуры текущей анимации (R30). `None`, если у
    /// ресурса нет `ANIMATING_TEXTURE` (или он для выделения).
    pub(crate) fn texture_animation_fps(
        &self,
        id: WorldCreatureId,
        creature: &WorldCreature,
        kwd: &KwdFile,
    ) -> Option<u32> {
        let view = self.0.get(&id)?;
        let resource = kwd
            .creatures
            .as_ref()?
            .get(&creature.creature_id)?
            .animation(view.animation)?;
        animated_texture_fps(resource)
    }

    /// `CreatureViewSystem`: поднятое существо (`InHand`) не рисуется в
    /// мире. Java `GameWorldController.putToKeeperHand` снимает `Position`,
    /// поэтому мировой вид существа не создаётся; здесь остаётся флаг.
    #[allow(dead_code)] // Проверяется интегратором мировой сцены.
    pub(crate) fn is_hidden_in_world(&self, id: WorldCreatureId) -> bool {
        self.0
            .get(&id)
            .is_some_and(|view| view.hidden_in_world)
    }
}

/// Вход выбора анимации — перенос `CreatureViewSystem.processTick` на
/// доступные рендеру поля `WorldCreature`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AnimInput {
    pub condition: CreatureCondition,
    pub hand_carried: bool,
    pub navigation: bool,
    /// `PossessedMovement.SPEED_RUN` (в Rust вселение не перенесено).
    pub run: bool,
    pub fall: Option<FallPhase>,
    pub ai_state: Option<AiState>,
    pub dig_work: bool,
    pub research_work: bool,
    /// `Train` у манекена (`taskStarted`): взмахи (`MELEE_ATTACK`).
    pub training: bool,
    /// Анимация `Manufacture` (`MANUFACTURING` или `MELEE_ATTACK`); 0 — задачи нет.
    pub manufacture_animation: u8,
    pub eat_work: bool,
    pub pray_work: bool,
    pub imprisoned: bool,
    pub tortured: bool,
}

impl AnimInput {
    fn from_creature(
        creature: &WorldCreature,
        fall: Option<FallPhase>,
        kwd: &ok_assets::kwd::KwdFile,
    ) -> Self {
        Self {
            condition: creature.condition,
            hand_carried: creature.hand_carried(),
            navigation: creature.navigation().is_some(),
            // `PossessedMovement.SPEED_RUN` не перенесён (N1), поэтому RUN
            // выбирается только когда флаг явно выставлен вызывающим.
            run: false,
            fall,
            ai_state: creature.ai_state(),
            dig_work: creature.dig_work().is_some(),
            research_work: creature.research_work().is_some(),
            training: creature.train_work().is_some() && creature.training_started(),
            // `CreatureViewSystem.getManufactureAnimation`.
            manufacture_animation: if creature.manufacture_work().is_some() {
                let has_manufacturing = kwd
                    .creatures
                    .as_ref()
                    .and_then(|defs| defs.get(&creature.creature_id))
                    .is_some_and(|def| def.animation(animation::MANUFACTURING).is_some());
                if has_manufacturing {
                    animation::MANUFACTURING
                } else {
                    animation::MELEE_ATTACK
                }
            } else {
                0
            },
            eat_work: creature.eat_work().is_some(),
            pray_work: creature.pray_work().is_some(),
            imprisoned: creature.is_imprisoned(),
            tortured: creature.is_tortured(),
        }
    }

    /// Вход hand-viewport: `InHandLoader` создаёт `CreatureViewControl`
    /// сразу с `Creature.AnimationType.IN_HAND`, поэтому мировой приоритет
    /// падения/ходьбы к руке не применяется.
    pub(crate) fn hand_view() -> Self {
        Self {
            condition: CreatureCondition::Mobile,
            hand_carried: true,
            navigation: false,
            run: false,
            fall: None,
            ai_state: None,
            dig_work: false,
            research_work: false,
            training: false,
            manufacture_animation: 0,
            eat_work: false,
            pray_work: false,
            imprisoned: false,
            tortured: false,
        }
    }
}

/// Порт `CreatureViewSystem.processTick` (порядок веток 107-159) и
/// `getAnimation(CreatureState)` (262-295).
pub(crate) fn choose_animation(input: AnimInput) -> u8 {
    if let Some(fall) = input.fall {
        return match fall {
            FallPhase::Dropped | FallPhase::Fallen => animation::FALLBACK,
            FallPhase::Conjured => animation::IDLE_1,
            FallPhase::PortalDrop => animation::IN_HAND,
            FallPhase::GettingUp => animation::GET_UP,
        };
    }
    // Java рисует существо в руке отдельным viewport (`KeeperHandState`).
    // Порт рисует его в мире у курсора, поэтому IN_HAND выбирается здесь.
    if input.hand_carried {
        return animation::IN_HAND;
    }
    if input.navigation {
        return if input.run {
            animation::RUN
        } else {
            animation::WALK
        };
    }
    match input.condition {
        CreatureCondition::Dead => return animation::DEATH_POSE,
        CreatureCondition::Unconscious => return animation::DIE,
        CreatureCondition::Mobile => {}
    }
    if input.imprisoned {
        return animation::ANGRY;
    }
    if input.tortured {
        return animation::TORTURED_WHEEL;
    }
    match input.ai_state {
        Some(AiState::Idle) | None => animation::IDLE_1,
        Some(AiState::Work) => {
            if input.dig_work {
                animation::DIG
            } else if input.research_work {
                animation::RESEARCHING
            } else if input.training {
                animation::MELEE_ATTACK
            } else if input.manufacture_animation != 0 {
                input.manufacture_animation
            } else if input.eat_work {
                animation::EATING
            } else if input.pray_work {
                animation::PRAYING
            } else {
                animation::STAND_STILL
            }
        }
        Some(AiState::Eating) => animation::EATING,
        Some(AiState::Sleeping) => animation::SLEEPING,
        Some(AiState::MeleeAttack | AiState::TellingOff) => animation::MELEE_ATTACK,
        Some(AiState::Celebrating) => animation::HAPPY,
        Some(AiState::Dancing) => animation::DANCE,
        Some(AiState::CastSpell) => animation::CAST_SPELL,
        // Java `getAnimation` для этих состояний отдаёт `STAND_STILL`.
        Some(
            AiState::Fight
            | AiState::Flee
            | AiState::BackOff
            | AiState::CallToArms
            | AiState::Stunned
            | AiState::HeroRecuperating
            | AiState::Follow
            | AiState::CombatPit
            | AiState::Chicken,
        ) => {
            animation::STAND_STILL
        }
    }
}

/// Порт `CreatureViewControl.isStopAnimation` / `isWorkAnimation`:
/// ходьба и рука повторяются, работа и сон — тоже; остальные анимации
/// проигрываются один раз (и `AnimationLoader` их останавливает).
pub(crate) fn animation_repeats(input: AnimInput) -> bool {
    if let Some(fall) = input.fall {
        // `PORTAL_DROP` показывает IN_HAND, который не останавливается.
        return fall == FallPhase::PortalDrop;
    }
    match choose_animation(input) {
        animation::WALK | animation::RUN | animation::IN_HAND => true,
        _ => matches!(input.ai_state, Some(AiState::Work | AiState::Sleeping)),
    }
}

/// Порт `InHandLoaderCreatureModelContainer`: модель в руке всегда играет
/// `IN_HAND`. Выбор — через общий `choose_animation`, чтобы hand-view не
/// дублировал правила выбора анимации.
pub(crate) fn hand_view_animation() -> u8 {
    choose_animation(AnimInput::hand_view())
}

/// `CreatureViewControl.isStopAnimation` для hand-view: `IN_HAND`
/// повторяется.
pub(crate) fn hand_view_repeats() -> bool {
    animation_repeats(AnimInput::hand_view())
}

/// `CreatureViewSystem`: поднятое существо скрыто из мира.
///
/// Java `GameWorldController.putToKeeperHand` снимает `Position` и `CreatureAi`,
/// поэтому мировой вид (и его `CreatureViewSystem`) существо больше не видит;
/// в Rust сущность остаётся, а `WorldCreature::hand_carried` — её флаг.
pub(crate) fn hidden_in_world(creature: &WorldCreature) -> bool {
    hidden_from_world(creature.hand_carried())
}

fn hidden_from_world(hand_carried: bool) -> bool {
    hand_carried
}

/// Порт `AnimationLoader.LoopMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopMode {
    /// `FrameFactorFunction.WRAP`: повтор с начала.
    Loop,
    /// `FrameFactorFunction.CLAMP`: вперёд, затем назад.
    Cycle,
    /// `isStopAnimation`: проиграть один раз и остановиться.
    Once,
}

/// `AnimationLoader.getLoopModeOnChannel` + `isStopAnimation`.
pub(crate) fn loop_mode(frame_factor_cycle: bool, repeat: bool) -> LoopMode {
    if !repeat {
        LoopMode::Once
    } else if frame_factor_cycle {
        LoopMode::Cycle
    } else {
        LoopMode::Loop
    }
}

/// Длительность анимации существа по данным KWD (секунды).
fn animation_seconds(kwd: &KwdFile, creature_id: i16, kind: u8) -> f32 {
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

/// Высота над полом → фаза падения (без учёта `Leave`, который виден по
/// `MoodWork::Leave`). `FALLEN`/`GETTING_UP` — после приземления.
fn fall_phase_at_height(height: f32, elapsed: f32, fallback: f32) -> Option<FallPhase> {
    if height < FLOOR_HEIGHT - FLOOR_EPSILON {
        return Some(FallPhase::PortalDrop);
    }
    if height > FLOOR_HEIGHT + FLOOR_EPSILON {
        return Some(FallPhase::Dropped);
    }
    if elapsed < fallback.max(0.0) {
        Some(FallPhase::Fallen)
    } else {
        Some(FallPhase::GettingUp)
    }
}

fn infer_fall_phase(
    creature: &WorldCreature,
    dt: f32,
    fallback: f32,
    recovery_elapsed: &mut f32,
) -> Option<FallPhase> {
    if !creature.is_falling() {
        *recovery_elapsed = 0.0;
        return None;
    }
    // `Leave` выставляет только `falling` (+ MoodWork::Leave): это
    // `CreatureFall(PORTAL_DROP)` с самого начала, а не обычное падение.
    if matches!(
        creature.mood_work().map(|work| work.task),
        Some(MoodTask::Leave { .. })
    ) {
        return Some(FallPhase::PortalDrop);
    }
    *recovery_elapsed += dt.max(0.0);
    fall_phase_at_height(creature.position()[1], *recovery_elapsed, fallback)
}

/// `AssetUtils.assignAnimatingTextures`: `fps` из данных ресурса, иначе 30.
pub(crate) fn animated_texture_fps(resource: &ArtResource) -> Option<u32> {
    if resource.flags & art_resource_flag::ANIMATING_TEXTURE == 0
        || resource.flags & art_resource_flag::USE_ANIMATING_TEXTURE_FOR_SELECTION != 0
    {
        return None;
    }
    Some(match resource.data {
        ArtResourceData::AnimatingMesh { fps, .. } => fps,
        _ => 30,
    })
}

/// `LightingSprite.vert`: `int(g_Time * Speed) % NumberOfTiles`.
pub(crate) fn texture_frame_index(fps: u32, time: f32, frames: usize) -> Option<usize> {
    if frames == 0 {
        return None;
    }
    let selected = (f64::from(time) * f64::from(fps)) as i64;
    Some(selected.rem_euclid(frames as i64) as usize)
}

/// `UnitFlowerControl.HEALTH_SEGMENTS`.
pub(crate) const FLOWER_HEALTH_SEGMENTS: u8 = 5;

/// Порт `UnitFlowerControl.getHealthIndex`: 0 — полное здоровье,
/// `HEALTH_SEGMENTS` — нет здоровья. Целочисленная арифметика, чтобы
/// здоровье ровно на границе не округлялось вверх.
pub(crate) fn flower_health_index(current: i32, maximum: i32) -> u8 {
    if maximum <= 0 {
        return FLOWER_HEALTH_SEGMENTS;
    }
    let clamped = current.clamp(0, maximum) as i64;
    let maximum = i64::from(maximum);
    let segments =
        (clamped * i64::from(FLOWER_HEALTH_SEGMENTS) + maximum - 1) / maximum;
    (i64::from(FLOWER_HEALTH_SEGMENTS) - segments) as u8
}

/// Порт `UnitFlowerControl.show`/`onHover`: выделение важнее урона.
pub(crate) fn flower_visible(selected: bool, damaged: bool, impaired: bool) -> bool {
    selected || damaged || impaired
}

/// Уровень показывается не длиннее десяти делений.
pub(crate) fn flower_level_pips(level: u8) -> u8 {
    level.min(10)
}

fn walk_speed(data: &ArtResourceData, dx: f32, dz: f32, dt: f32, logic_hz: u16) -> f32 {
    let ArtResourceData::AnimatingMesh {
        frames,
        fps,
        start_dist,
        ..
    } = *data
    else {
        return 0.0;
    };
    if start_dist == 0 || dt <= 0.0 {
        return 0.0;
    }
    let (x, z) = (dx.abs(), dz.abs());
    let per_second = fps as f32 * (x.max(z) + x.min(z) / 2.0) * 4096.0 / f32::from(start_dist) / dt;
    let limit = frames as f32 * f32::from(logic_hz) * 4095.0 / 4096.0;
    per_second.min(limit) / CLIP_FPS
}

fn companion(
    resource: &ArtResource,
    flag: u32,
    suffix: &str,
    meshes: &mut MeshCache,
) -> Option<(String, u32)> {
    if resource.flags & flag == 0 {
        return None;
    }
    let name = format!("{}{suffix}", resource.name);
    let frames = meshes.animation_info(&name)?.frames;
    Some((name, frames))
}

#[derive(Debug, PartialEq, Eq)]
enum ClipPart {
    Start,
    Main,
    End,
}

fn duration(frames: u32) -> f64 {
    f64::from(frames as f32 / CLIP_FPS)
}

/// `KmfModelLoader` puts key i at (i + 1)/30. `DefaultPoseTrackEvaluator`
/// uses the next key, holds frame 0 before the first key, and clamps at the end.
fn pose_at(time: f64, frames: u32) -> u32 {
    if frames <= 1 || time < duration(1) {
        return 0;
    }
    let (mut low, mut high) = (0, frames);
    while low < high {
        let mid = low + (high - low) / 2;
        if duration(mid + 1) < time {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low.clamp(1, frames - 1)
}

fn clip_pose(
    time: f64,
    start: u32,
    main: AnimationInfo,
    end: u32,
    mode: LoopMode,
) -> (ClipPart, u32) {
    if time < duration(start) {
        return (ClipPart::Start, pose_at(time, start));
    }
    let time = time - duration(start);
    let length = duration(main.frames);
    if mode == LoopMode::Once && end != 0 && time >= length {
        return (ClipPart::End, pose_at(time - length, end));
    }
    let time = if length > 0.0 {
        match mode {
            // `CLAMP`: вперёд, затем назад.
            LoopMode::Cycle => {
                let cycle = time.rem_euclid(2.0 * length);
                cycle.min(2.0 * length - cycle)
            }
            // `WRAP`: повтор с начала.
            LoopMode::Loop => time.rem_euclid(length),
            LoopMode::Once => time,
        }
    } else {
        time
    };
    (ClipPart::Main, pose_at(time, main.frames))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> AnimInput {
        AnimInput {
            condition: CreatureCondition::Mobile,
            hand_carried: false,
            navigation: false,
            run: false,
            fall: None,
            ai_state: Some(AiState::Idle),
            dig_work: false,
            research_work: false,
            training: false,
            manufacture_animation: 0,
            eat_work: false,
            pray_work: false,
            imprisoned: false,
            tortured: false,
        }
    }

    #[test]
    fn sample_uses_jme_key_times_and_never_wraps_an_inactive_clip() {
        assert_eq!(pose_at(duration(1) - 0.001, 5), 0);
        assert_eq!(pose_at(duration(1), 5), 1);
        assert_eq!(pose_at(duration(3), 5), 2);
        assert_eq!(pose_at(20.0, 5), 4);
        let info = AnimationInfo {
            frames: 30,
            cycle: false,
        };
        assert_eq!(
            clip_pose(0.02, 15, info, 10, LoopMode::Loop),
            (ClipPart::Start, 0)
        );
        assert_eq!(
            clip_pose(1.7, 15, info, 10, LoopMode::Once),
            (ClipPart::End, 5)
        );
        assert_eq!(
            clip_pose(3.0, 15, info, 10, LoopMode::Once),
            (ClipPart::End, 9)
        );
        assert_eq!(
            clip_pose(3.0, 15, info, 0, LoopMode::Once),
            (ClipPart::Main, 29)
        );
        assert_eq!(
            clip_pose(1.51, 15, info, 10, LoopMode::Loop),
            (ClipPart::Main, 0)
        );
    }

    #[test]
    fn clamp_cycles_forward_and_back_and_wrap_repeats_forward() {
        let cycle = AnimationInfo {
            frames: 30,
            cycle: true,
        };
        let wrap = AnimationInfo {
            cycle: false,
            ..cycle
        };
        assert_eq!(
            clip_pose(0.24, 0, cycle, 0, LoopMode::Cycle),
            (ClipPart::Main, 7)
        );
        assert_eq!(
            clip_pose(1.76, 0, cycle, 0, LoopMode::Cycle),
            (ClipPart::Main, 7)
        );
        assert_eq!(
            clip_pose(1.76, 0, wrap, 0, LoopMode::Loop),
            (ClipPart::Main, 22)
        );
    }

    #[test]
    fn loop_mode_matches_animation_loader() {
        // `CLAMP` -> Cycle (пинг-понг), `WRAP` -> Loop, остановка -> Once.
        assert_eq!(loop_mode(true, true), LoopMode::Cycle);
        assert_eq!(loop_mode(false, true), LoopMode::Loop);
        assert_eq!(loop_mode(true, false), LoopMode::Once);
        assert_eq!(loop_mode(false, false), LoopMode::Once);
    }

    #[test]
    fn animation_selection_follows_state_priority() {
        let mut i = input();
        i.fall = Some(FallPhase::Dropped);
        assert_eq!(choose_animation(i), animation::FALLBACK);
        i.fall = Some(FallPhase::Conjured);
        assert_eq!(choose_animation(i), animation::IDLE_1);
        i.fall = Some(FallPhase::PortalDrop);
        assert_eq!(choose_animation(i), animation::IN_HAND);
        i.fall = Some(FallPhase::Fallen);
        assert_eq!(choose_animation(i), animation::FALLBACK);
        i.fall = Some(FallPhase::GettingUp);
        assert_eq!(choose_animation(i), animation::GET_UP);

        // Существо в руке важнее ходьбы (в Java — отдельный IN_HAND viewport).
        let mut i = input();
        i.hand_carried = true;
        i.navigation = true;
        assert_eq!(choose_animation(i), animation::IN_HAND);

        let mut i = input();
        i.navigation = true;
        assert_eq!(choose_animation(i), animation::WALK);
        i.run = true;
        assert_eq!(choose_animation(i), animation::RUN);

        let mut i = input();
        i.condition = CreatureCondition::Dead;
        assert_eq!(choose_animation(i), animation::DEATH_POSE);
        i.condition = CreatureCondition::Unconscious;
        assert_eq!(choose_animation(i), animation::DIE);
        i.condition = CreatureCondition::Mobile;
        i.imprisoned = true;
        assert_eq!(choose_animation(i), animation::ANGRY);
        i.imprisoned = false;
        i.tortured = true;
        assert_eq!(choose_animation(i), animation::TORTURED_WHEEL);

        let mut i = input();
        i.ai_state = Some(AiState::Work);
        i.dig_work = true;
        assert_eq!(choose_animation(i), animation::DIG);
        i.dig_work = false;
        i.research_work = true;
        assert_eq!(choose_animation(i), animation::RESEARCHING);
        i.research_work = false;
        i.eat_work = true;
        assert_eq!(choose_animation(i), animation::EATING);
        i.eat_work = false;
        assert_eq!(choose_animation(i), animation::STAND_STILL);

        i.ai_state = Some(AiState::Eating);
        assert_eq!(choose_animation(i), animation::EATING);
        i.ai_state = Some(AiState::Sleeping);
        assert_eq!(choose_animation(i), animation::SLEEPING);
        i.ai_state = Some(AiState::MeleeAttack);
        assert_eq!(choose_animation(i), animation::MELEE_ATTACK);
        i.ai_state = Some(AiState::TellingOff);
        assert_eq!(choose_animation(i), animation::MELEE_ATTACK);
        i.ai_state = Some(AiState::Fight);
        assert_eq!(choose_animation(i), animation::STAND_STILL);
        i.ai_state = Some(AiState::Idle);
        assert_eq!(choose_animation(i), animation::IDLE_1);
        i.ai_state = None;
        assert_eq!(choose_animation(i), animation::IDLE_1);
    }

    #[test]
    fn hand_view_always_selects_in_hand_animation() {
        // `InHandLoader` создаёт `CreatureViewControl` с IN_HAND. Вход руки
        // не содержит мировой ходьбы/работы/падения.
        let hand = AnimInput::hand_view();
        assert!(hand.hand_carried);
        assert!(hand.fall.is_none());
        assert_eq!(hand_view_animation(), animation::IN_HAND);
        assert!(hand_view_repeats());
        assert_eq!(hand_view_animation(), choose_animation(hand));

        // В мировом входе падение приоритетнее руки; hand-view такой вход
        // не получает, поэтому `InHandLoader` всегда показывает IN_HAND.
        let mut world_input = input();
        world_input.hand_carried = true;
        world_input.fall = Some(FallPhase::Dropped);
        assert_eq!(choose_animation(world_input), animation::FALLBACK);
    }

    #[test]
    fn in_hand_creature_is_hidden_from_world() {
        // `putToKeeperHand` в Java снимает `Position`: мировая сцена
        // существо не рисует, пока `hand_carried` не сброшен.
        assert!(hidden_from_world(true));
        assert!(!hidden_from_world(false));
    }

    #[test]
    fn repeat_set_matches_is_stop_animation() {
        let mut i = input();
        i.navigation = true;
        assert!(animation_repeats(i));
        i.navigation = false;
        i.ai_state = Some(AiState::Work);
        assert!(animation_repeats(i));
        i.ai_state = Some(AiState::Sleeping);
        assert!(animation_repeats(i));
        i.ai_state = Some(AiState::MeleeAttack);
        assert!(!animation_repeats(i));
        i.ai_state = Some(AiState::Eating);
        assert!(!animation_repeats(i));
        i.hand_carried = true;
        assert!(animation_repeats(i));
        // Обычное падение проигрывается один раз; PORTAL_DROP — IN_HAND.
        let mut i = input();
        i.fall = Some(FallPhase::Dropped);
        assert!(!animation_repeats(i));
        i.fall = Some(FallPhase::PortalDrop);
        assert!(animation_repeats(i));
    }

    #[test]
    fn fall_phase_uses_height_and_recovery_timer() {
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT + 0.5, 0.0, 1.0),
            Some(FallPhase::Dropped)
        );
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT - 0.5, 0.0, 1.0),
            Some(FallPhase::PortalDrop)
        );
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT, 0.2, 1.0),
            Some(FallPhase::Fallen)
        );
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT, 1.2, 1.0),
            Some(FallPhase::GettingUp)
        );
    }

    #[test]
    fn flower_health_index_matches_java_integer_formula() {
        assert_eq!(flower_health_index(100, 100), 0);
        assert_eq!(flower_health_index(50, 100), 2);
        assert_eq!(flower_health_index(1, 100), 4);
        assert_eq!(flower_health_index(0, 100), 5);
        assert_eq!(flower_health_index(150, 100), 0);
        assert_eq!(flower_health_index(-10, 100), 5);
        // Нет максимального здоровья — полная шкала отсутствует.
        assert_eq!(flower_health_index(10, 0), FLOWER_HEALTH_SEGMENTS);
        // Ровно на границе сегмента не округляется вверх.
        assert_eq!(flower_health_index(80, 100), 1);
        assert_eq!(flower_health_index(79, 100), 1);
        assert_eq!(flower_health_index(81, 100), 0);
    }

    #[test]
    fn flower_visibility_prioritizes_selection() {
        // Полностью здоровое выделенное существо всё равно показывает цветок.
        assert!(flower_visible(true, false, false));
        assert!(flower_visible(false, true, false));
        assert!(flower_visible(false, false, true));
        assert!(!flower_visible(false, false, false));
    }

    #[test]
    fn flower_level_pips_are_capped_at_ten() {
        assert_eq!(flower_level_pips(0), 0);
        assert_eq!(flower_level_pips(3), 3);
        assert_eq!(flower_level_pips(10), 10);
        assert_eq!(flower_level_pips(42), 10);
    }

    #[test]
    fn animating_texture_frame_wraps_like_lightning_sprite_shader() {
        // `int(g_Time * Speed) % NumberOfTiles`.
        assert_eq!(texture_frame_index(30, 0.0, 4), Some(0));
        assert_eq!(texture_frame_index(30, 0.05, 4), Some(1)); // 1.5 -> 1
        assert_eq!(texture_frame_index(30, 0.14, 4), Some(0)); // 4.2 -> 0
        assert_eq!(texture_frame_index(0, 9.0, 4), Some(0));
        assert_eq!(texture_frame_index(30, 1.0, 0), None);
    }

    fn art_resource(data: ArtResourceData, flags: u32) -> ArtResource {
        ArtResource {
            name: "test".into(),
            flags,
            type_raw: 6,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data,
        }
    }

    #[test]
    fn animating_texture_fps_uses_data_or_default_30() {
        let mesh = ArtResourceData::AnimatingMesh {
            frames: 10,
            fps: 12,
            start_dist: 0,
            end_dist: 0,
        };
        assert_eq!(
            animated_texture_fps(&art_resource(mesh, art_resource_flag::ANIMATING_TEXTURE)),
            Some(12)
        );
        // У MESH/SPRITE fps в данных нет — Java подставляет 30.
        let still = ArtResourceData::Mesh {
            scale: 1.0,
            frames: 4,
            unknown: 0,
        };
        assert_eq!(
            animated_texture_fps(&art_resource(still, art_resource_flag::ANIMATING_TEXTURE)),
            Some(30)
        );
        // Без флага и с флагом «для выделения» анимации нет.
        assert_eq!(animated_texture_fps(&art_resource(mesh, 0)), None);
        assert_eq!(
            animated_texture_fps(&art_resource(
                mesh,
                art_resource_flag::ANIMATING_TEXTURE
                    | art_resource_flag::USE_ANIMATING_TEXTURE_FOR_SELECTION
            )),
            None
        );
    }

    #[test]
    fn walking_plays_to_distance_and_is_capped_by_level_rate() {
        let data = ArtResourceData::AnimatingMesh {
            frames: 25,
            fps: 25,
            start_dist: 4096,
            end_dist: 0,
        };
        assert!((walk_speed(&data, 0.08, -0.04, 0.1, 4) - 25.0 / 30.0).abs() < 0.00001);
        assert_eq!(walk_speed(&data, 0.0, 0.0, 0.1, 4), 0.0);
        assert_eq!(
            walk_speed(&data, 6.0, 0.0, 0.1, 4),
            100.0 * 4095.0 / 4096.0 / 30.0
        );
    }
}
