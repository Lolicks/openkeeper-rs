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
use ok_audio::Footstep;
use ok_assets::kwd::creatures::animation_type as animation;
use ok_assets::kwd::KwdFile;
use ok_game::world::{
    AiState, CreatureCondition, MoodTask, WorldCreature, WorldCreatureId, FLOOR_HEIGHT,
};
use ok_game::World;

use crate::mesh_cache::{AnimationInfo, MeshCache, MeshData, MeshPickRay};

const CLIP_FPS: f32 = 30.0;
/// `FootstepSounds.FRAME_DURATION`: отметки шагов заданы в кадрах по 30 fps.
const FRAME_DURATION: f64 = 1.0 / 30.0;

/// Порт `FootstepSounds.getStep`: прошло ли время клипа между двумя кадрами
/// через отметку (кадр) анимации. `marks` — кадры шагов, `previous`/
/// `current` — время клипа в секундах, `length` — длина анимации в секундах.
fn footstep_step(marks: &[u16], previous: f64, current: f64, length: f64) -> Option<Footstep> {
    if length <= 0.0 || current == previous {
        return None;
    }
    let delta = current - previous;
    // Отметки заданы в кадрах, время клипа — в секундах: кадр длины
    // анимации (`FRAME_DURATION` в `FootstepSounds`).
    let crossed = |from: f64, to: f64| {
        marks.iter().any(|&mark| {
            let time = f64::from(mark) * FRAME_DURATION;
            time > from && time <= to
        })
    };
    if (delta as f32).abs() < length as f32 / 2.0 {
        // Обычное движение, вперёд и назад.
        return crossed(previous.min(current), previous.max(current)).then_some(Footstep::A);
    }
    if delta < 0.0 {
        // Цикл перемотался вперёд.
        if crossed(previous, length) {
            return Some(Footstep::A);
        }
        return crossed(-FRAME_DURATION, current).then_some(Footstep::B);
    }
    // Цикл перемотался назад.
    if crossed(-FRAME_DURATION, previous) {
        return Some(Footstep::A);
    }
    crossed(current, length).then_some(Footstep::B)
}
/// Java's CreatureViewControl guards footsteps with the owning model's fog cull hint.
pub(crate) fn visible_footstep_tile(
    position: [f32; 2], visible: impl FnOnce(u16, u16) -> bool,
) -> Option<(u16, u16)> {
    ok_game::movement::position_tile(position).filter(|&(x, y)| visible(x, y))
}

/// Допуск «существо ещё в воздухе» (мировые единицы; тайл = 1).
const FLOOR_EPSILON: f32 = 0.01;

#[derive(Default)]
pub(crate) struct CreatureViews(HashMap<WorldCreatureId, CreatureView>);

#[derive(Default)]
struct ScriptedFlower(f32);

impl ScriptedFlower {
    fn show(&mut self, now: f32, seconds: i32) {
        if seconds > 0 {
            // UnitFlowerControl.show extends an already visible interval,
            // but never shortens it.
            self.0 = self.0.max(now + seconds as f32);
        }
    }

    fn visible(&self, now: f32) -> bool {
        now < self.0
    }
}

struct CreatureView {
    scripted_flower: ScriptedFlower,
    animation: u8,
    clip_time: f64,
    /// Previous audible sample of the KMF action. Fog or changing the action invalidates it.
    previous_step_time: Option<f64>,
    last_position: [f32; 2],
    /// `CreatureViewControl.isStopAnimation`: работа/ходьба/рука повторяются.
    repeat: bool,
    /// `InHand`: существо скрыто из мира и рисуется hand-viewport-ом.
    hidden_in_world: bool,
    /// Фаза `CreatureFall` (порт `CreatureFallSystem` + `CreatureViewSystem`).
    fall_phase: Option<FallPhase>,
    /// Время в `FALLEN`/`GETTING_UP` после приземления (секунды).
    recovery_elapsed: f32,
    /// Растущий счётчик входов в `TORTURED_CHAIR_SKELETON`: выбор
    /// `ElectrocuteN`, когда у вида нет своего ресурса скелета
    /// (`CreatureViewControl.getAnimationData`, случайный выбор на шок).
    skeleton_pick: u8,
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
    pub(crate) fn show_scripted_flower(&mut self, id: WorldCreatureId, now: f32, seconds: i32) {
        if let Some(view) = self.0.get_mut(&id) {
            view.scripted_flower.show(now, seconds);
        }
    }

    pub(crate) fn scripted_flower_visible(&self, id: WorldCreatureId, now: f32) -> bool {
        self.0.get(&id).is_some_and(|view| view.scripted_flower.visible(now))
    }

    /// Как в `CreatureViewSystem`, состояние меняется в конце такта логики,
    /// а не в момент, когда отдельный такт движения удалил `Navigation`.
    pub(crate) fn observe(&mut self, world: &World, kwd: &KwdFile) {
        self.0.retain(|id, _| world.creature(*id).is_some());
        for (id, creature) in world.creatures() {
            let fallback = animation_seconds(kwd, creature.creature_id, animation::FALLBACK);
            let get_up = animation_seconds(kwd, creature.creature_id, animation::GET_UP);
            // Новая запись стартует с нулём; у существующей фаза уже
            // обновляется в `advance` по времени кадра.
            let mut recovery_elapsed = self.0.get(&id).map_or(0.0, |v| v.recovery_elapsed);
            let phase = infer_fall_phase(creature, 0.0, fallback, get_up, &mut recovery_elapsed);
            // Текущая анимация нужна ветке «нет AI» (`CreatureViewSystem`
            // оставляет `state.state` без изменений).
            let current = self.0.get(&id).map_or(0, |view| view.animation);
            let input = AnimInput::from_creature(world, id, creature, phase, kwd, current);
            let animation = choose_animation(input);
            let repeat = animation_repeats(input);
            let hidden = hidden_in_world(creature);
            let view = self.0.entry(id).or_insert(CreatureView {
                scripted_flower: ScriptedFlower::default(),
                animation,
                clip_time: 0.0,
                previous_step_time: None,
                last_position: creature.pose.position,
                repeat,
                hidden_in_world: hidden,
                fall_phase: phase,
                recovery_elapsed,
                skeleton_pick: 0,
            });
            view.fall_phase = phase;
            view.recovery_elapsed = recovery_elapsed;
            view.hidden_in_world = hidden;
            if view.animation != animation {
                view.animation = animation;
                view.clip_time = 0.0;
                view.previous_step_time = None;
                if animation == TORTURED_CHAIR_SKELETON_ANIM {
                    view.skeleton_pick = view.skeleton_pick.wrapping_add(1);
                }
            }
            view.repeat = repeat;
        }
    }

    pub(crate) fn advance(&mut self, world: &World, kwd: &KwdFile, dt: f32) {
        let Some(definitions) = &kwd.creatures else {
            return;
        };
        for (id, creature) in world.creatures() {
            let current = self.0.get(&id).map_or(0, |view| view.animation);
            let Some(view) = self.0.get_mut(&id) else {
                continue;
            };
            // Подъём/сброс могут случиться между тактами логики, поэтому
            // флаг обновляется и в кадровом `advance`.
            view.hidden_in_world = hidden_in_world(creature);
            // `CreatureFallSystem`: FALLEN/GETTING_UP отсчитываются по кадрам,
            // а `CreatureViewSystem` в это время показывает FALLBACK/GET_UP.
            let fallback = animation_seconds(kwd, creature.creature_id, animation::FALLBACK);
            let get_up = animation_seconds(kwd, creature.creature_id, animation::GET_UP);
            let phase = infer_fall_phase(
                creature,
                dt,
                fallback,
                get_up,
                &mut view.recovery_elapsed,
            );
            if phase != view.fall_phase {
                view.fall_phase = phase;
                let input = AnimInput::from_creature(world, id, creature, phase, kwd, current);
                let animation = choose_animation(input);
                view.repeat = animation_repeats(input);
                if view.animation != animation {
                    view.animation = animation;
                    view.clip_time = 0.0;
                    view.previous_step_time = None;
                    if animation == TORTURED_CHAIR_SKELETON_ANIM {
                        view.skeleton_pick = view.skeleton_pick.wrapping_add(1);
                    }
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

    /// Шаг анимации этого кадра (`FootstepSounds.getStep`): какие отметки
    /// (кадры) анимации пересеклись между прошлым и текущим временем клипа.
    /// `Footstep::A`/`B`, `None` без шага. Только для анимаций с отметками
    /// (`getMarkSlot`: WALK/RUN/RECOIL_FORWARDS/ANGRY/BACK_OFF), пока
    /// существо видно и не в руке.
    pub(crate) fn animation(&self, id: WorldCreatureId) -> Option<u8> {
        self.0.get(&id).map(|view| view.animation)
    }

    pub(crate) fn footstep(
        &mut self, id: WorldCreatureId, creature: &WorldCreature, kwd: &KwdFile,
        visible: bool, meshes: &mut MeshCache,
    ) -> Option<Footstep> {
        let view = self.0.get_mut(&id)?;
        let old_time = view.previous_step_time.take();
        if !visible || hidden_in_world(creature) {
            return None;
        }
        let def = kwd.creatures.as_ref()?.get(&creature.creature_id)?;
        let slot = match view.animation {
            animation::WALK => 1,
            animation::RUN => 2,
            animation::RECOIL_FORWARDS => 4,
            animation::ANGRY => 9,
            animation::BACK_OFF => 38,
            _ => return None,
        };
        let frames = def.footstep_frames.get(slot)?;
        if frames.left == 0 && frames.right == 0 {
            return None;
        }
        let marks = [frames.left, if frames.right != 0 { frames.right } else { frames.left }];
        let resource = animation_resource(def, view.animation)?;
        let main = meshes.animation_info(&resource.name)?;
        let start = companion(resource, art_resource_flag::HAS_START_ANIMATION, "Start", meshes);
        let time = step_clock(view.clip_time, start.as_ref().map_or(0, |(_, count)| *count),
            main.frames, loop_mode(main.cycle, view.repeat))?;
        view.previous_step_time = Some(time);
        footstep_step(&marks, old_time?, time, duration(main.frames))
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

    pub(crate) fn mesh_for_pick(
        &self, id: WorldCreatureId, creature: &WorldCreature, kwd: &KwdFile,
        meshes: &mut MeshCache, ray: MeshPickRay,
    ) -> Option<MeshData> {
        if hidden_in_world(creature) {
            return None;
        }
        self.pose_mesh(id, creature, kwd, meshes, Some(ray))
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
        self.pose_mesh(id, creature, kwd, meshes, None)
    }

    fn pose_mesh(
        &self, id: WorldCreatureId, creature: &WorldCreature, kwd: &KwdFile,
        meshes: &mut MeshCache, ray: Option<MeshPickRay>,
    ) -> Option<MeshData> {
        let view = self.0.get(&id)?;
        let def = kwd.creatures.as_ref()?.get(&creature.creature_id)?;
        let resource = animation_resource(def, view.animation);
        // `CreatureViewControl.getAnimationData`: у существа без ресурса
        // `TORTURED_CHAIR_SKELETON` (нет записи или тип NONE) Java играет
        // случайный `ElectrocuteN`; без fallback существо на электростуле
        // было бы невидимо.
        if view.animation == animation::TORTURED_CHAIR_SKELETON
            && resource
                .is_none_or(|r| matches!(r.data, ArtResourceData::None) || r.name.is_empty())
        {
            let name = electrocute_pick(view.skeleton_pick, creature.creature_id);
            if ray.is_some_and(|ray| !meshes.may_pick_resource(name, ray)) {
                return None;
            }
            let main = meshes.animation_info(name)?;
            let mode = loop_mode(main.cycle, view.repeat);
            let (_, frame) = clip_pose(view.clip_time, 0, main, 0, mode);
            return meshes.get_frame(name, frame as f32);
        }
        animated_resource_mesh_for_ray(resource?, view.clip_time, view.repeat, meshes, false, ray)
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
        let def = kwd.creatures.as_ref()?.get(&creature.creature_id)?;
        let resource = animation_resource(def, view.animation)?;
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

/// Evaluate a KMF clip independently from any world pose or AI state.
pub(crate) fn animated_resource_mesh(
    resource: &ArtResource,
    clip_time: f64,
    repeat: bool,
    meshes: &mut MeshCache,
    held: bool,
) -> Option<MeshData> {
    animated_resource_mesh_for_ray(resource, clip_time, repeat, meshes, held, None)
}

fn animated_resource_mesh_for_ray(
    resource: &ArtResource, clip_time: f64, repeat: bool, meshes: &mut MeshCache,
    held: bool, ray: Option<MeshPickRay>,
) -> Option<MeshData> {
    let Some(main) = meshes.animation_info(&resource.name) else {
        if ray.is_some_and(|ray| !meshes.may_pick_resource(&resource.name, ray)) {
            return None;
        }
        let mesh = meshes.get(&resource.name).cloned()?;
        return Some(apply_hand_origin(meshes, &resource.name, mesh, held));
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
    let mode = loop_mode(main.cycle, repeat);
    let (part, frame) = clip_pose(
        clip_time,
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
    if ray.is_some_and(|ray| !meshes.may_pick_resource(name, ray)) {
        return None;
    }
    let mesh = meshes.get_frame(name, frame as f32)?;
    Some(apply_hand_origin(meshes, name, mesh, held))
}

fn apply_hand_origin(
    meshes: &mut MeshCache,
    name: &str,
    mut mesh: MeshData,
    held: bool,
) -> MeshData {
    if let Some(origin) = held.then(|| meshes.local_origin(name)).flatten() {
        // KeeperHandState sets CurrentItem's rotation from Matrix3f.ZERO.
        // jME normalizes the rotation for geometry matrices but applies its
        // quarter-scale to child translations when composing the transforms.
        for vertex in mesh.groups.iter_mut().flat_map(|g| &mut g.positions) {
            for axis in 0..3 {
                vertex[axis] += origin[axis] * 0.25;
            }
        }
    }
    mesh
}

/// Вход выбора анимации — перенос `CreatureViewSystem.processTick` на
/// доступные рендеру поля `WorldCreature`.
/// Вид работы по тайлам для анимации (`TaskType` в Java): зеркало
/// `DigWorkKind` из ok-game (код приходит через `DigWork.kind_code`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DigKindView {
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
pub(crate) struct AnimInput {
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
    pub(crate) fn hand_view() -> Self {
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

/// `CreatureViewSystem.ELECTRIC_CHAIR_OBJECT_ID`.
const ELECTRIC_CHAIR_OBJECT_ID: u8 = 61;
/// Отдельная константа: в `observe`/`advance` имя `animation` занято
/// локальной переменной выбранной анимации.
const TORTURED_CHAIR_SKELETON_ANIM: u8 = animation::TORTURED_CHAIR_SKELETON;
/// `CreatureViewControl.ELECTROCUTE_SKELETONS`: скелеты электростула для
/// существ без собственного ресурса `TORTURED_CHAIR_SKELETON`.
const ELECTROCUTE_SKELETONS: [&str; 6] = [
    "Electrocute1",
    "Electrocute2",
    "Electrocute3",
    "Electrocute4",
    "Electrocute5",
    "Electrocute6",
];
/// `CreatureViewSystem.ELECTROCUTION_TIME`: 3 с шока, 3 с сидения.
const ELECTROCUTION_SECONDS: f64 = 3.0;
/// `Sulk.SOUND_INTERVAL`: возглас каждые 4 с стояния.
const SULK_SOUND_INTERVAL: f32 = 4.0;

/// Ресурс анимации вида с fallback-ами выбора имени меша.
///
/// Общий случай — как в Java `Creature.getAnimation`: запись как есть
/// (отсутствующая анимация — невидимое существо, общего fallback нет).
/// Исключение — `DIG`: тайминг взмаха копания в логике Java
/// (`DigTileTask.getSwingEnd`) берётся из `MELEE_ATTACK` («the imp's is
/// called Imp_Dig», «Swings are the creatures' melee animations in the
/// shipped data»), а пустой/NONE-слот `DIG` в поставленных данных виду
/// нечего показать. Поэтому при отсутствующем или NONE `DIG` играется
/// ресурс взмаха `MELEE_ATTACK`; при настоящем `DIG` поведение не меняется.
fn animation_resource(
    def: &ok_assets::kwd::creatures::Creature,
    kind: u8,
) -> Option<&ArtResource> {
    fn usable(resource: Option<&ArtResource>) -> Option<&ArtResource> {
        resource.filter(|r| !matches!(r.data, ArtResourceData::None) && !r.name.is_empty())
    }
    if kind == animation::DIG && usable(def.animation(kind)).is_none() {
        if let Some(melee) = usable(def.animation(animation::MELEE_ATTACK)) {
            return Some(melee);
        }
    }
    def.animation(kind)
}

/// Выбор скелета электростула (`CreatureViewControl.ELECTROCUTE_SKELETONS`):
/// в Java — случайный на каждый шок; здесь детерминированно от вида и
/// счётчика шоков этого существа (стабилен внутри одного шока).
fn electrocute_pick(pick: u8, creature_id: i16) -> &'static str {
    let index = (usize::from(pick) + creature_id.rem_euclid(6) as usize) % 6;
    ELECTROCUTE_SKELETONS[index]
}

/// Есть ли настоящая анимация: ресурс есть и его тип не `None`
/// (`hasAnimation` в Java; в порте тип `None` — это `ArtResourceData::None`).
fn has_animation(kwd: &KwdFile, creature_id: i16, kind: u8) -> bool {
    kwd.creatures
        .as_ref()
        .and_then(|defs| defs.get(&creature_id))
        .and_then(|def| def.animation(kind))
        .is_some_and(|resource| !matches!(resource.data, ArtResourceData::None))
}

/// Анимация жертвы/добровольца на устройстве: электростул — скелет
/// во время шока и стул между шоками, всё остальное — колесо
/// (`getTortureAnimation`; отдельных анимаций углей/воды в Java нет,
/// подставки с углями и водой устройствами не считаются).
fn torture_device_animation(device: Option<u8>, chair_skeleton: bool) -> u8 {
    if device == Some(ELECTRIC_CHAIR_OBJECT_ID) {
        if chair_skeleton {
            animation::TORTURED_CHAIR_SKELETON
        } else {
            animation::TORTURED_CHAIR
        }
    } else {
        animation::TORTURED_WHEEL
    }
}

/// Анимация азартной игры (`getGambleAnimation`): в Java бросок
/// `rand(100)` каждые три проигрывания анимации — `<50` research
/// (только если есть и happy, и researching), `<75` happy, иначе
/// idle; без happy всегда idle. Без состояния это аппроксимируется
/// детерминированным циклом: номер трёхкратного блока из времени
/// игры даёт «бросок» `(cycle*37+11)%100` — распределение по блокам
/// то же (50/25/25), последовательность псевдослучайна.
fn gamble_animation(
    has_happy: bool,
    has_researching: bool,
    started: bool,
    elapsed: f32,
    cycle_len: f32,
) -> u8 {
    if !started || !has_happy {
        return animation::IDLE_1;
    }
    let len = if cycle_len > 0.0 { cycle_len } else { 1.0 };
    let cycle = (elapsed.max(0.0) / (3.0 * len)).floor() as u64;
    let roll = (cycle * 37 + 11) % 100;
    if roll < 50 && has_researching {
        animation::RESEARCHING
    } else if roll < 75 {
        animation::HAPPY
    } else {
        animation::IDLE_1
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
    // `getPossessedAnimation`: взмах — половину перезарядки после
    // старта, иначе ходьба при движении и стояние без него.
    if input.possessed {
        return if input.possessed_attack {
            animation::MELEE_ATTACK
        } else if input.possessed_moving {
            animation::WALK
        } else {
            animation::STAND_STILL
        };
    }
    // Ветка задачи (`TaskComponent`) в Java идёт до ветки состояния AI:
    // наличие задачи бьёт и `IMPRISONED`/`CELEBRATING`/`TORTURED`.
    // Палач с жертвой на устройстве хлещет её (`SPECIAL_1`).
    if input.torture_whip {
        return animation::SPECIAL_1;
    }
    if input.gamble_present {
        return gamble_animation(
            input.gamble_has_happy,
            input.gamble_has_researching,
            input.gamble_started,
            input.gamble_elapsed,
            input.gamble_cycle_len,
        );
    }
    // `Sulk`: возглас каждые 4 с — `ANGRY` на одно проигрывание,
    // иначе стояние (Java держит состояние по `isPlaying(state, 1)`;
    // время задачи — `duration` с начала стояния).
    if input.sulking {
        let angry_len = if input.sulk_angry_len > 0.0 {
            input.sulk_angry_len
        } else {
            1.0
        };
        return if input.sulk_elapsed.rem_euclid(SULK_SOUND_INTERVAL) < angry_len {
            animation::ANGRY
        } else {
            animation::STAND_STILL
        };
    }
    if input.torture_device.is_some() {
        // Палач-доброволец сам терпит пытку на устройстве.
        return torture_device_animation(input.torture_device, input.device_chair_skeleton);
    }
    if input.training {
        // `Train`: настенная мишень (`targetEntity != null`) — каст,
        // манекен — удар ближнего боя.
        return if input.training_wall_target {
            animation::CAST_SPELL
        } else {
            animation::MELEE_ATTACK
        };
    }
    if let Some(kind) = input.dig_kind {
        // `getAnimation(TaskComponent)`: DIG_TILE -> DIG,
        // CLAIM_* -> EATING, REPAIR/CLAIM_WALL -> SLEEPING.
        return match kind {
            DigKindView::Dig => animation::DIG,
            DigKindView::ClaimTile | DigKindView::ClaimRoom => animation::EATING,
            DigKindView::RepairWall | DigKindView::ClaimWall => animation::SLEEPING,
        };
    }
    if input.research_work {
        return animation::RESEARCHING;
    }
    if input.manufacture_animation != 0 {
        return input.manufacture_animation;
    }
    if input.eat_work {
        // Java `GO_TO_EAT` — default `STAND_STILL`, а по прибытии
        // контроллер переходит в `EATING`; `started` — тот же момент.
        return if input.eat_started {
            animation::EATING
        } else {
            animation::STAND_STILL
        };
    }
    if input.pray_work {
        return animation::PRAYING;
    }
    if input.default_task_work {
        // `default` Java: перевозка/охрана/жалованье/логово/настроение.
        // В движении выше уже выиграла ходьба.
        return animation::STAND_STILL;
    }
    if input.tortured {
        return torture_device_animation(input.tortured_device, input.device_chair_skeleton);
    }
    // Java `IMPRISONED` — внутри `getAnimation(CreatureState)`, после
    // специальных веток `CELEBRATING`/`TORTURED` и ветки задач.
    if input.imprisoned && input.ai_state != Some(AiState::Celebrating) {
        return animation::ANGRY;
    }
    match input.ai_state {
        // Без `CreatureAi` Java оставляет текущую анимацию вида.
        None => {
            if input.current_animation != 0 {
                input.current_animation
            } else {
                animation::IDLE_1
            }
        }
        Some(AiState::Idle) => animation::IDLE_1,
        Some(AiState::Wander) => animation::STAND_STILL,
        // Задачи обработаны веткой выше; `WORK` без задачи у Java —
        // `default` в `getAnimation(CreatureState)`.
        Some(AiState::Work) => animation::STAND_STILL,
        Some(AiState::Eating) => animation::EATING,
        Some(AiState::Sleeping) => animation::SLEEPING,
        Some(AiState::MeleeAttack) => {
            if input.swipe {
                animation::SWIPE
            } else {
                animation::MELEE_ATTACK
            }
        }
        Some(AiState::TellingOff) => animation::MELEE_ATTACK,
        // Победитель Казино: один танец (если есть), затем `HAPPY`.
        Some(AiState::Celebrating) => {
            let dancing = input.dance_len > 0.0
                && input
                    .celebrating_elapsed
                    .is_some_and(|elapsed| elapsed < input.dance_len);
            if dancing {
                animation::DANCE
            } else {
                animation::HAPPY
            }
        }
        Some(AiState::Dancing) => animation::DANCE,
        Some(AiState::CastSpell) => animation::CAST_SPELL,
        Some(AiState::Stunned) => animation::STUNNED,
        // `CreatureViewSystem.getAnimation(ENTERING_DUNGEON)`: ENTRANCE.
        Some(AiState::EnteringDungeon) => animation::ENTRANCE,
        // Java `getAnimation` для этих состояний отдаёт `STAND_STILL`.
        Some(
            AiState::Fight
            | AiState::Flee
            | AiState::BackOff
            | AiState::CallToArms
            | AiState::HeroRecuperating
            | AiState::Follow
            | AiState::CombatPit
            | AiState::Chicken,
        ) => {
            animation::STAND_STILL
        }
    }
}

/// Порт `CreatureViewControl.isStopAnimation` / `isWorkAnimation`.
///
/// Java: `isStop = (target != current) || (current != WALK && current !=
/// IN_HAND && !isWork)`, где `isWork` — состояния `WORK`, `DANCING`,
/// `CELEBRATING`, `SLEEPING`, `RECUPERATING`. В порту цель `choose`
/// каждый такт равна текущей анимации вида, поэтому остаётся:
/// повторяется `WALK`/`IN_HAND` либо любая анимация в рабочем состоянии
/// (для падения — тоже: `FALLBACK`/`IDLE_1` при рабочем AI). `RUN` в
/// always-repeat набор Java не входит (и видом не выбирается вовсе).
/// `RECUPERATING` в Rust слит с `Sleeping`.
pub(crate) fn animation_repeats(input: AnimInput) -> bool {
    matches!(choose_animation(input), animation::WALK | animation::IN_HAND)
        || matches!(
            input.ai_state,
            Some(
                AiState::Work | AiState::Dancing | AiState::Celebrating | AiState::Sleeping
            )
        )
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
/// `MoodWork::Leave`). `FALLEN`/`GETTING_UP` — после приземления:
/// когда остаток восстановления <= длины `GET_UP`, уже подъём.
fn fall_phase_at_height(
    height: f32,
    elapsed: f32,
    fallback: f32,
    recovery_remaining: Option<f32>,
    get_up: f32,
) -> Option<FallPhase> {
    if height < FLOOR_HEIGHT - FLOOR_EPSILON {
        return Some(FallPhase::PortalDrop);
    }
    if height > FLOOR_HEIGHT + FLOOR_EPSILON {
        return Some(FallPhase::Dropped);
    }
    if let Some(remaining) = recovery_remaining {
        return Some(if remaining <= get_up.max(0.0) {
            FallPhase::GettingUp
        } else {
            FallPhase::Fallen
        });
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
    get_up: f32,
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
    // `CONJURED`: вызванное существо спускается стоя (`IDLE_1`).
    if creature.is_conjured_falling() {
        return Some(FallPhase::Conjured);
    }
    *recovery_elapsed += dt.max(0.0);
    fall_phase_at_height(
        creature.position()[1],
        *recovery_elapsed,
        fallback,
        creature.fall_recovery_remaining(),
        get_up,
    )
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
#[allow(dead_code)] // Цветок уровня рисуется рендером позже.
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

/// Java samples AnimComposer's *current action* clock, which wraps in the clip.
/// The Rust view clock only grows; sampling it unmodified silences later loops.
fn step_clock(time: f64, start: u32, main: u32, mode: LoopMode) -> Option<f64> {
    let length = duration(main);
    let time = time - duration(start);
    if length <= 0.0 || time < 0.0 {
        return None;
    }
    Some(match mode {
        LoopMode::Loop => time.rem_euclid(length),
        LoopMode::Cycle => {
            let cycle = time.rem_euclid(2.0 * length);
            cycle.min(2.0 * length - cycle)
        }
        LoopMode::Once => time.min(length),
    })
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

    #[test]
    fn footsteps_continue_on_later_animated_walk_cycles_and_skip_start_clip() {
        assert_eq!(step_clock(0.2, 12, 30, LoopMode::Loop), None);
        let start = step_clock(2.2, 0, 30, LoopMode::Loop).unwrap();
        let end = step_clock(2.4, 0, 30, LoopMode::Loop).unwrap();
        assert_eq!(footstep_step(&[9, 9], start, end, 1.0), Some(Footstep::A));
        assert_eq!(step_clock(2.2, 0, 30, LoopMode::Once), Some(1.0));
    }

    #[test]
    fn steps_outside_fog_do_not_reach_the_shared_step_budget() {
        assert_eq!(visible_footstep_tile([2.1, 3.1], |_, _| false), None);
        assert_eq!(visible_footstep_tile([2.1, 3.1], |x, y| (x, y) == (2, 3)), Some((2, 3)));
        assert_eq!(visible_footstep_tile([-2., 3.], |_, _| true), None);
    }


    #[test]
    fn scripted_health_flower_expires_and_shorter_requests_do_not_truncate_it() {
        let mut flower = ScriptedFlower::default();
        assert!(!flower.visible(12.0));
        flower.show(12.0, 3);
        flower.show(13.0, 1);
        assert!(flower.visible(14.5));
        assert!(!flower.visible(15.0));
        flower.show(14.0, 5);
        assert!(flower.visible(18.9));
        assert!(!flower.visible(19.0));
        flower.show(19.0, 0);
        assert!(!flower.visible(19.0));
    }

    fn input() -> AnimInput {
        AnimInput {
            condition: CreatureCondition::Mobile,
            hand_carried: false,
            navigation: false,
            run: false,
            fall: None,
            ai_state: Some(AiState::Idle),
            dig_kind: None,
            research_work: false,
            training: false,
            training_wall_target: false,
            default_task_work: false,
            manufacture_animation: 0,
            eat_work: false,
            eat_started: false,
            pray_work: false,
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
        i.dig_kind = Some(DigKindView::Dig);
        assert_eq!(choose_animation(i), animation::DIG);
        i.dig_kind = None;
        i.research_work = true;
        assert_eq!(choose_animation(i), animation::RESEARCHING);
        i.research_work = false;
        i.eat_work = true;
        // Еда на месте (`started`) — EATING, в пути к ней — стояние.
        assert_eq!(choose_animation(i), animation::STAND_STILL);
        i.eat_started = true;
        assert_eq!(choose_animation(i), animation::EATING);
        i.eat_work = false;
        i.eat_started = false;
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
        i.ai_state = Some(AiState::EnteringDungeon);
        assert_eq!(choose_animation(i), animation::ENTRANCE);
        i.ai_state = Some(AiState::Idle);
        assert_eq!(choose_animation(i), animation::IDLE_1);
        i.ai_state = None;
        assert_eq!(choose_animation(i), animation::IDLE_1);
    }

    #[test]
    fn dig_kinds_map_like_java_task_animation() {
        let mut i = input();
        i.ai_state = Some(AiState::Work);
        for (kind, expected) in [
            (DigKindView::Dig, animation::DIG),
            (DigKindView::ClaimTile, animation::EATING),
            (DigKindView::ClaimRoom, animation::EATING),
            (DigKindView::RepairWall, animation::SLEEPING),
            (DigKindView::ClaimWall, animation::SLEEPING),
        ] {
            i.dig_kind = Some(kind);
            assert_eq!(choose_animation(i), expected, "{kind:?}");
        }
    }

    #[test]
    fn train_dummy_melees_wall_target_casts() {
        // Java `getAnimation(Task TRAIN)`: `targetEntity == null` —
        // MELEE_ATTACK, у настенной мишени — CAST_SPELL.
        let mut i = input();
        i.ai_state = Some(AiState::Work);
        i.training = true;
        assert_eq!(choose_animation(i), animation::MELEE_ATTACK, "манекен");
        i.training_wall_target = true;
        assert_eq!(choose_animation(i), animation::CAST_SPELL, "стенная мишень");

        // Задача в Java бьёт ветку состояния без задачи.
        i.ai_state = Some(AiState::Idle);
        assert_eq!(choose_animation(i), animation::CAST_SPELL, "задача важнее AI");
    }

    #[test]
    fn default_tasks_stand_still_over_ai_states() {
        // Java `getAnimation(TaskComponent)` default: перевозка
        // (FETCH/CARRY/DELIVER), GUARD, COLLECT_PAY, логово, настроение —
        // STAND_STILL на месте (в движении выше выигрывает WALK).
        for ai in [AiState::Idle, AiState::Eating, AiState::Work] {
            let mut i = input();
            i.ai_state = Some(ai);
            i.default_task_work = true;
            assert_eq!(choose_animation(i), animation::STAND_STILL, "{ai:?}");
        }
        // Задача важнее и пленника: IMPRISONED в Java — ветка AI.
        let mut i = input();
        i.ai_state = Some(AiState::Idle);
        i.default_task_work = true;
        i.imprisoned = true;
        assert_eq!(choose_animation(i), animation::STAND_STILL);
    }

    #[test]
    fn task_branch_beats_celebrating_and_imprisoned_ai() {
        // GAMBLE-задача в Java проверяется до CELEBRATING-AI.
        let mut i = input();
        i.ai_state = Some(AiState::Celebrating);
        i.celebrating_elapsed = Some(0.0);
        i.dance_len = 10.0;
        i.gamble_present = true;
        i.gamble_started = true;
        i.gamble_has_happy = true;
        i.gamble_has_researching = true;
        i.gamble_cycle_len = 2.0;
        assert_eq!(choose_animation(i), animation::RESEARCHING);

        // Пленник с задачей копания: задача важнее IMPRISONED-AI.
        let mut i = input();
        i.ai_state = Some(AiState::Work);
        i.imprisoned = true;
        i.dig_kind = Some(DigKindView::Dig);
        assert_eq!(choose_animation(i), animation::DIG);

        // Жертва пыток: специальная ветка TORTURED идёт до IMPRISONED.
        let mut i = input();
        i.imprisoned = true;
        i.tortured = true;
        assert_eq!(choose_animation(i), animation::TORTURED_WHEEL);
    }

    #[test]
    fn repeat_set_matches_java_is_stop_animation_full_list() {
        // RUN не входит в always-repeat Java (только WALK и IN_HAND).
        let mut i = input();
        i.navigation = true;
        i.run = true;
        assert_eq!(choose_animation(i), animation::RUN);
        assert!(!animation_repeats(i), "RUN без рабочего AI останавливается");
        i.run = false;
        assert!(animation_repeats(i), "WALK повторяется");

        // Падение: FALLBACK/IDLE_1 повторяются только в рабочем состоянии.
        let mut i = input();
        i.fall = Some(FallPhase::Conjured);
        i.ai_state = Some(AiState::Work);
        assert!(animation_repeats(i), "IDLE_1 при WORK — isWorkAnimation");
        i.ai_state = Some(AiState::Idle);
        assert!(!animation_repeats(i), "IDLE_1 при IDLE останавливается");
    }

    #[test]
    fn electrocute_pick_cycles_all_skeletons_deterministically() {
        let picks: Vec<&str> = (0..6).map(|pick| electrocute_pick(pick, 1)).collect();
        let mut sorted = picks.clone();
        sorted.sort_unstable();
        let mut expected: Vec<&str> = ELECTROCUTE_SKELETONS.to_vec();
        expected.sort_unstable();
        assert_eq!(sorted, expected);
        assert_eq!(electrocute_pick(3, 7), electrocute_pick(3, 7));
    }

    #[test]
    fn dig_resource_falls_back_to_melee_swing_when_slot_empty() {
        use std::collections::HashMap;

        use ok_assets::kwd::creatures::Creature;

        let resource = |name: &str, data| ArtResource {
            name: name.into(),
            flags: 0,
            type_raw: 0,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data,
        };
        let melee = resource(
            "melee-swing",
            ArtResourceData::AnimatingMesh {
                frames: 15,
                fps: 20,
                start_dist: 0,
                end_dist: 0,
            },
        );
        let def_with = |animations: HashMap<u8, Option<ArtResource>>| Creature {
            creature_id: 1,
            animations,
            ..Creature::default()
        };

        // DIG — NONE-запись: показывается взмах MELEE_ATTACK (Imp_Dig).
        let def = def_with(HashMap::from([
            (animation::DIG, Some(resource("dig-slot", ArtResourceData::None))),
            (animation::MELEE_ATTACK, Some(melee.clone())),
        ]));
        assert_eq!(
            animation_resource(&def, animation::DIG).map(|r| r.name.as_str()),
            Some("melee-swing")
        );

        // DIG отсутствует вовсе — тот же fallback.
        let def = def_with(HashMap::from([(
            animation::MELEE_ATTACK,
            Some(melee.clone()),
        )]));
        assert_eq!(
            animation_resource(&def, animation::DIG).map(|r| r.name.as_str()),
            Some("melee-swing")
        );

        // Настоящий DIG важнее MELEE.
        let def = def_with(HashMap::from([
            (
                animation::DIG,
                Some(resource(
                    "dig-slot",
                    ArtResourceData::AnimatingMesh {
                        frames: 9,
                        fps: 9,
                        start_dist: 0,
                        end_dist: 0,
                    },
                )),
            ),
            (animation::MELEE_ATTACK, Some(melee)),
        ]));
        assert_eq!(
            animation_resource(&def, animation::DIG).map(|r| r.name.as_str()),
            Some("dig-slot")
        );

        // Общего fallback у других анимаций нет (как в Java).
        let def = def_with(HashMap::from([(
            animation::WALK,
            Some(resource("walk-slot", ArtResourceData::None)),
        )]));
        assert_eq!(
            animation_resource(&def, animation::WALK).map(|r| r.name.as_str()),
            Some("walk-slot")
        );
        assert!(animation_resource(&def, animation::RUN).is_none());
    }

    #[test]
    fn gamble_animation_cycles_by_three_play_blocks() {
        // Блоки по 3 проигрывания (len=2 с => блок 6 с); «бросок»
        // (cycle*37+11)%100: 11, 48 — research, 59 — happy, 85 — idle.
        let at = |elapsed: f32| gamble_animation(true, true, true, elapsed, 2.0);
        assert_eq!(at(0.0), animation::RESEARCHING);
        assert_eq!(at(5.9), animation::RESEARCHING, "тот же блок");
        assert_eq!(at(6.0), animation::RESEARCHING, "блок 1: roll 48");
        assert_eq!(at(12.0), animation::IDLE_1, "блок 2: roll 85");
        assert_eq!(at(24.0), animation::HAPPY, "блок 4: roll 59");
        // Без happy — всегда idle; без researching research не выпадает.
        assert_eq!(gamble_animation(false, true, true, 0.0, 2.0), animation::IDLE_1);
        assert_eq!(gamble_animation(true, false, true, 0.0, 2.0), animation::HAPPY);
        // Не начата — idle.
        assert_eq!(gamble_animation(true, true, false, 0.0, 2.0), animation::IDLE_1);

        // Ветка Work выбирает азартную анимацию.
        let mut i = input();
        i.ai_state = Some(AiState::Work);
        i.gamble_present = true;
        i.gamble_started = true;
        i.gamble_has_happy = true;
        i.gamble_has_researching = true;
        i.gamble_cycle_len = 2.0;
        assert_eq!(choose_animation(i), animation::RESEARCHING);
    }

    #[test]
    fn torture_whip_device_and_chair_cycle() {
        // Палач с жертвой хлещет (`SPECIAL_1`) — важнее состояния.
        let mut i = input();
        i.ai_state = Some(AiState::Work);
        i.torture_whip = true;
        assert_eq!(choose_animation(i), animation::SPECIAL_1);

        // Доброволец на колесе.
        let mut i = input();
        i.ai_state = Some(AiState::Work);
        i.torture_device = Some(60);
        assert_eq!(choose_animation(i), animation::TORTURED_WHEEL);

        // Жертва на электростуле: шок — скелет, пауза — стул.
        let mut i = input();
        i.tortured = true;
        i.tortured_device = Some(ELECTRIC_CHAIR_OBJECT_ID);
        i.device_chair_skeleton = true;
        assert_eq!(choose_animation(i), animation::TORTURED_CHAIR_SKELETON);
        i.device_chair_skeleton = false;
        assert_eq!(choose_animation(i), animation::TORTURED_CHAIR);
    }

    #[test]
    fn stunned_swipe_possessed_and_sulk_branches() {
        let mut i = input();
        i.ai_state = Some(AiState::Stunned);
        assert_eq!(choose_animation(i), animation::STUNNED);

        let mut i = input();
        i.ai_state = Some(AiState::MeleeAttack);
        i.swipe = true;
        assert_eq!(choose_animation(i), animation::SWIPE);
        i.swipe = false;
        assert_eq!(choose_animation(i), animation::MELEE_ATTACK);

        // Вселение: взмах > ходьба > стояние.
        let mut i = input();
        i.possessed = true;
        assert_eq!(choose_animation(i), animation::STAND_STILL);
        i.possessed_moving = true;
        assert_eq!(choose_animation(i), animation::WALK);
        i.possessed_attack = true;
        assert_eq!(choose_animation(i), animation::MELEE_ATTACK);

        // Sulk: ANGRY в первую секунду после возгласа (каждые 4 с).
        let mut i = input();
        i.sulking = true;
        i.sulk_angry_len = 1.0;
        i.sulk_elapsed = 0.5;
        assert_eq!(choose_animation(i), animation::ANGRY);
        i.sulk_elapsed = 2.0;
        assert_eq!(choose_animation(i), animation::STAND_STILL);
        i.sulk_elapsed = 4.5;
        assert_eq!(choose_animation(i), animation::ANGRY);
    }

    #[test]
    fn celebrating_dances_once_then_happy_and_no_ai_keeps_animation() {
        let mut i = input();
        i.ai_state = Some(AiState::Celebrating);
        i.dance_len = 2.0;
        i.celebrating_elapsed = Some(1.0);
        assert_eq!(choose_animation(i), animation::DANCE);
        // Java `isWorkAnimation` включает CELEBRATING целиком: танец
        // повторяется загрузчиком, но вид переключает его на HAPPY после
        // одной длины по KWD (`choose_animation` выше).
        assert!(animation_repeats(i), "CELEBRATING — рабочее состояние Java");
        i.celebrating_elapsed = Some(3.0);
        assert_eq!(choose_animation(i), animation::HAPPY);
        assert!(animation_repeats(i), "HAPPY в праздновании повторяется");

        let mut i = input();
        i.ai_state = None;
        i.current_animation = animation::PRAYING;
        assert_eq!(choose_animation(i), animation::PRAYING, "без AI — текущая");
        i.current_animation = 0;
        assert_eq!(choose_animation(i), animation::IDLE_1, "новая запись — IDLE_1");

        let mut i = input();
        i.ai_state = Some(AiState::Dancing);
        assert!(animation_repeats(i), "DANCING повторяется");
    }

    /// Шаг ищется по пересечению отметки кадра между прошлым и текущим
    /// временем клипа (`FootstepSounds.getStep`): отметка 12 кадров =
    /// 0.4 с; шаг в момент её пересечения, без повторения в тихом кадре.
    /// Шаг ищется по пересечению отметки кадра между прошлым и текущим
    /// временем клипа (`FootstepSounds.getStep`): отметка 12 кадров =
    /// 0.4 с; шаг в момент её пересечения, без повторения в тихом кадре.
    #[test]
    fn footstep_crosses_mark_between_frames() {
        let marks = [12u16, 12];
        // Отметка 0.4 с ещё не пересечена.
        assert_eq!(footstep_step(&marks, 0.2, 0.3, 2.0), None);
        // Пересечена между 0.3 и 0.5.
        assert_eq!(footstep_step(&marks, 0.3, 0.5, 2.0), Some(Footstep::A));
        // Уже позади — тихо.
        assert_eq!(footstep_step(&marks, 0.5, 0.6, 2.0), None);
        // Без отметок и без длины анимации шага нет.
        assert_eq!(footstep_step(&[0, 0], 0.3, 0.5, 2.0), None);
        assert_eq!(footstep_step(&marks, 0.3, 0.5, 0.0), None);
        // Цикл перемотался вперёд, но отметка 0.4 с не лежит ни между 1.9 и
        // концом 2.0, ни между началом и 0.1 — шага нет.
        assert_eq!(footstep_step(&marks, 1.9, 0.1, 2.0), None);
        // А отметка 1.95 с (58 кадров) на пути к концу цикла пересекается.
        assert_eq!(footstep_step(&[58u16, 58], 1.9, 0.1, 2.0), Some(Footstep::A));
    }

    #[test]
    fn manufacture_none_resource_falls_back_to_melee() {
        use std::collections::HashMap;

        use ok_assets::kwd::creatures::Creature;

        let resource = |data| ArtResource {
            name: "test".into(),
            flags: 0,
            type_raw: 0,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data,
        };
        let kwd_with = |data| KwdFile {
            creatures: Some(
                [(
                    7,
                    Creature {
                        creature_id: 7,
                        animations: HashMap::from([(
                            animation::MANUFACTURING,
                            Some(resource(data)),
                        )]),
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            ..KwdFile::default()
        };
        assert!(!has_animation(
            &kwd_with(ArtResourceData::None),
            7,
            animation::MANUFACTURING
        ));
        assert!(has_animation(
            &kwd_with(ArtResourceData::Mesh {
                scale: 1.0,
                frames: 1,
                unknown: 0,
            }),
            7,
            animation::MANUFACTURING
        ));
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
            fall_phase_at_height(FLOOR_HEIGHT + 0.5, 0.0, 1.0, None, 0.5),
            Some(FallPhase::Dropped)
        );
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT - 0.5, 0.0, 1.0, None, 0.5),
            Some(FallPhase::PortalDrop)
        );
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT, 0.2, 1.0, None, 0.5),
            Some(FallPhase::Fallen)
        );
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT, 1.2, 1.0, None, 0.5),
            Some(FallPhase::GettingUp)
        );
        // Живой остаток восстановления важнее локального таймера:
        // подъём начинается, когда осталось не больше GET_UP.
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT, 9.0, 1.0, Some(2.0), 0.5),
            Some(FallPhase::Fallen)
        );
        assert_eq!(
            fall_phase_at_height(FLOOR_HEIGHT, 9.0, 1.0, Some(0.5), 0.5),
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
