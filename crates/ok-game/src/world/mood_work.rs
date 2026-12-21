//! Работы настроения существа, которое не рабочий: `CreatureController.
//! findMoodJob`/`assignMoodJob`, ветки `TaskManager.assignTask` для работ из
//! списков недовольства и ярости, `assignLeaveTask`, задачи `Sulk`, `Leave`,
//! `Rebel` и `Explore` и `CreatureController.rebel` (OpenKeeper,
//! GPL-3.0-or-later).
//!
//! Недовольное существо (наибольший гнев не ниже `unhappyThreshold`) в
//! `findWork` раньше любимых работ бросает `FastMath.rand.nextInt(100)` по
//! списку недовольства, а в ярости (гнев выше 32767) — сперва по списку
//! ярости. Работа, на которую выпал бросок, пробуется первой, затем весь
//! список по порядку (выпавшая — ещё раз). Давший работу список отдыхает
//! 5 секунд (`CreatureMoodJob`). Работ настроения нет у рабочих, Рогатого
//! жнеца (`isNeedAngerHeld`), нейтральных и героев.
//!
//! Последствия:
//! - `SULK` — к своей кровати, если существо спит и до неё можно дойти;
//!   там стоит 5–8 секунд, поворачиваясь раз в 2 секунды, затем отходит на
//!   0,4 тайла в случайную сторону. Раз в секунду работы получает к прочему
//!   гневу `MODIFY_ANGER_OF_CREATURE_IN_LAIR_PER_SECOND` и лечится на
//!   `MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND`. Задача действует, пока
//!   прочий гнев больше нуля (или пока работа не начата): существо без
//!   прочего гнева доходит до кровати и в следующий такт бросает задачу.
//! - `LEAVE` — к ближайшему по прямой порталу (любого владельца, без
//!   проверки пути); дойдя, существо падает в портал (`CreatureFall`).
//! - `REBEL` — к ближайшему своему порталу, до которого есть путь; без
//!   такого существо стоит на месте и больше чем через 30 тактов работы
//!   переходит к героям с целью убить своего хранителя.
//! - `EXPLORE` — до 20 случайных тайлов карты (`Utils.getRandom`): первый
//!   ничейный, не твёрдый и достижимый. Дойдя, существо снимает задачу и в
//!   следующий такт уходит в `IDLE`.
//!
//! Комнатные работы настроения `TRAIN`/`MANUFACTURE`/`GUARD`/`TORTURE`
//! перенесены прямыми назначениями (`assign_job`); `DRINK` — задача
//! `Gamble` с гейтом золота, как в Java. Для `MANUFACTURE`/`GUARD`
//! настроение использует варианты без гейта `JobPicked` и без
//! `ROOM_WANTED` (как `assign_research_task`); для пыток —
//! `try_assign_torture` с её просьбой о Пыточной.
//!
//! `Leave` запускает обычное падение в портал (`tick_creature_falls`);
//! `Sulk` публикует `CREATURE_SULK`, а вид существа подбирает `ANGRY`.

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::creatures::{job_type, Creature, JobPreference};
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::mood::{is_held_by_call_to_arms, is_need_anger_held, CreatureMood, REASON_OTHER};
use super::pay::misc_value;
use super::research_work::AiState;
use super::{GameEvent, GameEventType, World, WorldCreatureId, NEUTRAL_PLAYER_ID};
use crate::keeper::{GOOD_PLAYER_ID, KEEPER1_ID};
use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{JavaRandom, Point};

/// `CreatureController.MOOD_JOB_INTERVAL_SECONDS`.
const MOOD_JOB_INTERVAL: f64 = 5.0;
/// `TaskManager.EXPLORE_TRIES`.
const EXPLORE_TRIES: u32 = 20;
/// `Rebel.TICKS_BEFORE_TURNING`.
const TICKS_BEFORE_TURNING: f32 = 30.0;
/// Константы `Sulk`.
const STAND_TIME: i32 = 5;
const STAND_TIME_RANDOM: u32 = 4;
const SOUND_INTERVAL: f32 = 4.0;
const TURN_INTERVAL: i32 = 2;
const SPOT_DISTANCE: f32 = 0.4;
/// `FastMath.TWO_PI` и `FastMath.HALF_PI` (из `float` PI).
const TWO_PI: f32 = 2.0 * std::f32::consts::PI;
const HALF_PI: f32 = 0.5 * std::f32::consts::PI;

/// Вид задачи настроения.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoodTask {
    Sulk,
    /// Портал по номеру комнаты.
    Leave { room: u32 },
    Rebel,
    Explore,
    /// `KillPlayer`: цель `KILL_PLAYER` взбунтовавшегося — хранитель
    /// (`keeper`), путь к ближайшему тайлу его Сердца.
    KillPlayer { keeper: u8 },
}

/// Задача работы настроения и `TaskComponent` существа с ней.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoodWork {
    pub task: MoodTask,
    /// `getTaskLocation`: кровать, середина портала, тайл бунтаря или разведки.
    pub tile: Point,
    /// `TaskComponent.taskStarted`.
    pub started: bool,
    /// `TaskComponent.taskDuration`.
    pub duration: f32,
    /// `AbstractTask.assignees`: время работы последнего шага (`isWorkStepDue`).
    step: f32,
    /// Поля `Sulk`.
    spot: Option<PlanePoint>,
    stand_end: f32,
    next_sound: f32,
    next_turn: f32,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

impl MoodWork {
    fn new(task: MoodTask, tile: Point) -> Self {
        Self {
            task,
            tile,
            started: false,
            duration: 0.0,
            step: 0.0,
            spot: None,
            stand_end: -1.0,
            next_sound: 0.0,
            next_turn: 0.0,
        }
    }

    /// `getTaskType`.
    pub fn name(&self) -> &'static str {
        match self.task {
            MoodTask::Sulk => "SULK",
            MoodTask::Leave { .. } => "LEAVE",
            MoodTask::Rebel => "REBEL",
            MoodTask::Explore => "EXPLORE",
            MoodTask::KillPlayer { .. } => "KILL_PLAYER",
        }
    }

    /// `getTarget`: у портала — тайл над его серединой.
    pub fn target(&self) -> PlanePoint {
        let [x, z] = center(self.tile);
        match self.task {
            MoodTask::Leave { .. } => [x, z - 1.0],
            _ => [x, z],
        }
    }

    /// `getWorkPosition`: у портала — четверть тайла от середины, у
    /// дующегося — выбранное место у кровати.
    pub fn work_position(&self) -> PlanePoint {
        let [x, z] = center(self.tile);
        match self.task {
            MoodTask::Leave { .. } => [x, z - 0.25],
            MoodTask::Sulk => self.spot.unwrap_or([x, z]),
            _ => [x, z],
        }
    }

    /// `AbstractTask.isWorkStepDue`: раз в секунду работы.
    fn work_step_due(&mut self, duration: f32) -> bool {
        if duration - self.step < 1.0 {
            return false;
        }
        self.step += 1.0;
        true
    }
}

impl World {
    /// Засев `FastMath.rand` (в Java — статический генератор, засеянный временем).
    pub fn set_fast_math_seed(&mut self, seed: i64) {
        self.fast_math = JavaRandom::new(seed);
    }

    /// Засев `Utils.getRandom()` (в Java — статический `Utils.RANDOM`,
    /// засеянный временем).
    pub fn set_utils_random_seed(&mut self, seed: i64) {
        self.utils_random = JavaRandom::new(seed);
    }

    /// Засев собственного `Random` `CreatureTorturingSystem` (в Java
    /// пакетный конструктор принимает генератор — им паритетный шаблон
    /// и выравнивает последовательность).
    pub fn set_torture_random_seed(&mut self, seed: i64) {
        self.torture_random = JavaRandom::new(seed);
    }

    /// Пропустить `count` бросков `nextInt(4)` генератора мира. Только
    /// для parity-шаблонов: в Java `Utils.getRandom()` и
    /// `FastMath.rand` — РАЗНЫЕ генераторы, засеваемые харнессом в
    /// разных точках, а в порте один общий `fast_math`; расход его
    /// бросков шаблоном между засевом и проверяемым событием может
    /// отличаться от Java, и выравнивание последовательности делается
    /// здесь, в тесте, а не в игровой логике.
    pub fn discard_fast_math_rolls(&mut self, count: u32) {
        for _ in 0..count {
            self.fast_math.next_int(4);
        }
    }

    /// `chooseOnWeight` из `findWork`: бросок `nextDouble` по весам
    /// доступных любимых работ; возвращается индекс выбранной работы.
    /// Как в Java, бросок тратится всегда, когда список непуст.
    pub(super) fn choose_job_on_weight(&mut self, chances: &[i32]) -> Option<usize> {
        if chances.is_empty() {
            return None;
        }
        let complete: i32 = chances.iter().sum();
        let roll = self.fast_math.next_double() * f64::from(complete);
        let mut count = 0.0;
        for (index, &chance) in chances.iter().enumerate() {
            count += f64::from(chance);
            if count >= roll {
                return Some(index);
            }
        }
        // Java здесь вернул бы null;float-округление выбора не меняет.
        Some(chances.len() - 1)
    }

    /// `CreatureController.findMoodJob`.
    pub(super) fn find_mood_job(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        let threshold = CreatureMood::runtime_threshold(i32::from(def.attributes.unhappy_threshold));
        let state = creature.mood.map_or(0, |mood| mood.state(threshold));
        // `findMoodJob`: ни гнев нужд (`isNeedAngerHeld`), ни Призыв к
        // оружию (`isHeldByCallToArms` в `CreatureMoodSystem`) работы
        // настроения не дают.
        if state == 0 || is_need_anger_held(def, creature) || is_held_by_call_to_arms(self, creature) {
            return false;
        }
        let (unhappy, angry) = creature.mood_job;
        if state == 2 && time - angry >= MOOD_JOB_INTERVAL && self.assign_mood_job(kwd, id, def, &def.angry_jobs, time, rng) {
            self.creatures[id.0].mood_job = (unhappy, time);
            return true;
        }
        if time - unhappy >= MOOD_JOB_INTERVAL && self.assign_mood_job(kwd, id, def, &def.unhappy_jobs, time, rng) {
            self.creatures[id.0].mood_job = (time, angry);
            return true;
        }
        false
    }

    /// `CreatureController.assignMoodJob`: работа, на которую выпал бросок,
    /// вставляется в начало списка, затем пробуются все по порядку.
    fn assign_mood_job(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        jobs: &[JobPreference],
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let mut order: Vec<u32> = jobs.iter().map(|job| job.job_type).collect();
        let roll = self.fast_math.next_int(100) as i32;
        let mut chance = 0;
        for job in jobs {
            chance += i32::from(job.chance);
            if roll <= chance {
                order.insert(0, job.job_type);
                break;
            }
        }
        order.into_iter().any(|job| self.assign_job(kwd, id, def, job, time, rng))
    }

    /// `TaskManager.assignTask` для работ настроения.
    pub(super) fn assign_job(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, job: u32, time: f64, rng: &mut JavaRandom) -> bool {
        match job {
            job_type::RESEARCH => self.assign_research_task(kwd, id, def, rng),
            job_type::MANUFACTURE => self.assign_manufacture_task(kwd, id, def, rng),
            job_type::GUARD => self.assign_guard_task(kwd, id, rng),
            job_type::TORTURE => self.try_assign_torture(kwd, id, def, time, rng),
            job_type::PRAY => self.assign_pray_task(kwd, id, def, rng),
            job_type::TRAIN => self.try_assign_train(kwd, id, time, rng),
            // `DRINK` в Java — та же задача `Gamble` с гейтом золота
            // (`TaskManager.java:1262-1268`), отдельной задачи питья нет.
            job_type::DRINK => self.go_gambling(kwd, id, def, time, rng),
            job_type::SULK => self.assign_sulk_task(kwd, id, def),
            job_type::LEAVE => self.assign_leave_task(kwd, id, false),
            job_type::EXPLORE => {
                let Some(tile) = self.explore_job_tile(kwd, id, rng) else { return false };
                self.set_mood_work(id, MoodWork::new(MoodTask::Explore, tile));
                true
            }
            job_type::REBEL => {
                if self.assign_leave_task(kwd, id, true) {
                    return true;
                }
                let creature = &self.creatures[id.0];
                if i16::from(creature.owner_id) == GOOD_PLAYER_ID {
                    return false;
                }
                let Some(tile) = position_tile(creature.pose.position) else { return false };
                self.set_mood_work(id, MoodWork::new(MoodTask::Rebel, tile));
                true
            }
            // Прочие работы в оригинале недоступны
            _ => false,
        }
    }

    /// TaskManager.isTaskAvailable probes these jobs without assignment.
    pub(super) fn other_happy_job_available(
        &mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, job: u32,
        time: f64, rng: &mut JavaRandom,
    ) -> bool {
        match job {
            job_type::TRAIN => self.train_available(kwd, id, time, rng),
            job_type::DRINK => self.drink_available(kwd, id, rng),
            job_type::SULK => self.sulk_job_tile(kwd, id, def).is_some(),
            job_type::LEAVE => self.leave_work(kwd, id, false).is_some(),
            job_type::EXPLORE => self.explore_job_tile(kwd, id, rng).is_some(),
            job_type::REBEL => self.leave_work(kwd, id, true).is_some()
                || i16::from(self.creatures[id.0].owner_id) != GOOD_PLAYER_ID,
            _ => false,
        }
    }

    /// `setAssignedTask`: новая задача снимает прежнюю.
    fn set_mood_work(&mut self, id: WorldCreatureId, work: MoodWork) {
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.mood_work = Some(work);
    }

    /// `SULK`: только спящее существо с кроватью, до которой можно дойти.
    fn assign_sulk_task(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature) -> bool {
        let Some(tile) = self.sulk_job_tile(kwd, id, def) else { return false };
        self.set_mood_work(id, MoodWork::new(MoodTask::Sulk, tile));
        true
    }

    fn sulk_job_tile(&self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature) -> Option<Point> {
        if !self.has_lair(id) || def.attributes.time_sleep == 0 {
            return None;
        }
        let tile = self.lair_location(id)?;
        self.task_reachable(kwd, id, tile).then_some(tile)
    }

    /// `TaskManager.assignLeaveTask`: ближайший по прямой портал (квадрат
    /// расстояния `float` до его середины, первый из равных). Бунтарь берёт
    /// только порталы своего хранителя и только достижимые.
    pub(super) fn assign_leave_task(&mut self, kwd: &KwdFile, id: WorldCreatureId, rebel: bool) -> bool {
        let Some(work) = self.leave_work(kwd, id, rebel) else { return false };
        self.set_mood_work(id, work);
        true
    }

    fn leave_work(&self, kwd: &KwdFile, id: WorldCreatureId, rebel: bool) -> Option<MoodWork> {
        let creature = &self.creatures[id.0];
        let [x, z] = creature.pose.position;
        let mut nearest = None;
        let mut nearest_distance = f32::MAX;
        // getRoomControllers: HashMap по EntityId, для малых id — порядок создания
        for (index, room) in self.rooms.iter().enumerate() {
            let portal = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&room.terrain_id))
                .is_some_and(|def| def.tile_construction == TileConstruction::ThreeByThree);
            if room.destroyed || !portal || (rebel && room.owner_id != creature.owner_id) {
                continue;
            }
            let Some((cx, cz)) = room.center() else { continue };
            let (dx, dz) = (cx as f32 - x, cz as f32 - z);
            let distance = dx * dx + dz * dz;
            if distance < nearest_distance {
                nearest = Some((index as u32, (cx, cz)));
                nearest_distance = distance;
            }
        }
        let (room, (cx, cz)) = nearest?;
        let (tx, tz) = (u16::try_from(cx).ok()?, u16::try_from(cz).ok()?);
        let work = MoodWork::new(MoodTask::Leave { room }, (tx, tz));
        if rebel && !position_tile(work.target()).is_some_and(|target| self.task_reachable(kwd, id, target)) {
            return None;
        }
        Some(work)
    }

    /// `EXPLORE`: до 20 случайных тайлов (x, затем y), первый ничейный, не
    /// твёрдый и достижимый. Броски принадлежат тому же потоку Utils
    /// игровой логики, что и выбор пути при блуждании и работы в комнате.
    /// И проба наличия работы, и её назначение расходуют этот поток.
    fn explore_job_tile(&self, kwd: &KwdFile, id: WorldCreatureId, rng: &mut JavaRandom) -> Option<Point> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        for _ in 0..EXPLORE_TRIES {
            let x = rng.next_int(u32::from(self.width)) as u16;
            let z = rng.next_int(u32::from(self.height)) as u16;
            let Some(tile) = self.tile(x, z) else { continue };
            if tile.owner_id == NEUTRAL_PLAYER_ID
                && !Self::has_flag(kwd, tile.terrain_id, terrain_flag::SOLID)
                && self.task_reachable(kwd, id, (x, z))
            {
                return Some((x, z));
            }
        }
        None
    }

    /// `isValid` задачи настроения.
    fn mood_work_valid(&self, id: WorldCreatureId, work: &MoodWork) -> bool {
        match work.task {
            MoodTask::Sulk => {
                let Some(mood) = self.creatures[id.0].mood else { return false };
                self.has_lair(id) && (mood.get(REASON_OTHER) > 0 || !work.started)
            }
            // `KillPlayer.isValid`: цель жива, у неё есть Сердце, и задача всё
            // ещё та (Objective(KILL_PLAYER, keeper)).
            MoodTask::KillPlayer { keeper } => {
                self.creatures[id.0].kill_player == Some(keeper) && self.kill_player_present(keeper)
            }
            // Java Leave держит ссылку на конкретный контроллер портала.
            // У удалённого/заменённого инстанса не остаётся привязанных тайлов.
            MoodTask::Leave { room } => self.rooms.get(room as usize).is_some_and(|instance| {
                instance.coordinates.iter().any(|&(x, z)| {
                    self.tile(x, z).is_some_and(|tile| tile.room_id == Some(room))
                })
            }),
            MoodTask::Rebel | MoodTask::Explore => true,
        }
    }

    /// `navigateToAssignedTask` для задачи настроения: лица у неё нет.
    pub(super) fn navigate_to_mood_work(&mut self, kwd: &KwdFile, id: WorldCreatureId, work: MoodWork, time: f64) {
        self.navigate_creature_to_work(kwd, id, work.target(), Some(work.work_position()), None, time);
    }

    /// `WORK.update` с задачей настроения: нуждами она не прерывается.
    pub(super) fn mood_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        work: MoodWork,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if !self.mood_work_valid(id, &work) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        if creature.is_at_work_target(work.target(), work.work_position()) {
            // executeAssignedTask: отметка начала, повторная проверка, затем
            // executeTask со временем работы до отметки
            let mut work = work;
            work.started = true;
            self.creatures[id.0].mood_work = Some(work);
            if self.mood_work_valid(id, &work) {
                self.execute_mood_work(kwd, id, def, work, time, rng);
            }
        } else if creature.navigation().is_none() {
            self.navigate_to_mood_work(kwd, id, work, time);
        }
    }

    /// `executeTask` задач настроения.
    fn execute_mood_work(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        work: MoodWork,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let duration = work.duration;
        match work.task {
            MoodTask::Sulk => self.sulk(kwd, id, work, time),
            // Leave.executeTask: CreatureFall(PORTAL_DROP) подхватит система падения.
            MoodTask::Leave { .. } => self.creatures[id.0].falling = true,
            MoodTask::Rebel => {
                if duration * f32::from(self.logic_ticks_per_second()) > TICKS_BEFORE_TURNING {
                    self.rebel(kwd, id, def, time, rng);
                }
            }
            // Explore.executeTask: unassingCurrentTask, состояние остаётся WORK
            MoodTask::Explore => self.creatures[id.0].mood_work = None,
            // KillPlayer.executeTask пуст: дойдя до Сердца, существо остаётся
            // с задачей, как в оригинале.
            MoodTask::KillPlayer { .. } => {}
        }
    }

    /// `Sulk.executeTask`: стояние у кровати, затем шаг гнева и лечения раз в секунду.
    fn sulk(&mut self, kwd: &KwdFile, id: WorldCreatureId, mut work: MoodWork, time: f64) {
        let duration = work.duration;
        let mut navigate = false;
        let mut turn = true;
        if work.stand_end < 0.0 {
            let stand_time = STAND_TIME + self.fast_math.next_int(STAND_TIME_RANDOM) as i32;
            work.stand_end = duration + stand_time as f32;
            work.next_sound = work.stand_end - SOUND_INTERVAL;
            work.next_turn = work.stand_end - (stand_time / TURN_INTERVAL * TURN_INTERVAL) as f32;
            // sulkOutLoud: событие CREATURE_SULK и анимация ANGRY
            self.emit_creature_event(GameEventType::CreatureSulk, id, work.tile);
        } else if duration >= work.stand_end {
            // событие CREATURE_SULK
            self.emit_creature_event(GameEventType::CreatureSulk, id, work.tile);
            let angle = self.fast_math.next_float() * TWO_PI;
            let [x, z] = center(work.tile);
            let (cos, sin) = (f64::from(angle).cos() as f32, f64::from(angle).sin() as f32);
            work.spot = Some([x + cos * SPOT_DISTANCE, z + sin * SPOT_DISTANCE]);
            work.stand_end = -1.0;
            navigate = true;
            turn = false;
        } else if duration >= work.next_sound {
            // sulkOutLoud
            self.emit_creature_event(GameEventType::CreatureSulk, id, work.tile);
            work.next_sound = work.stand_end;
        }
        if turn && duration >= work.next_turn {
            work.next_turn += TURN_INTERVAL as f32;
            let creature = &mut self.creatures[id.0];
            creature.pose.rotation =
                (creature.pose.rotation + self.fast_math.next_float() * HALF_PI) % TWO_PI;
        }
        self.creatures[id.0].mood_work = Some(work);
        if navigate {
            self.navigate_to_mood_work(kwd, id, work, time);
        }
        let Some(stored) = self.creatures[id.0].mood_work.as_mut() else { return };
        if !stored.work_step_due(duration) {
            return;
        }
        let anger = misc_value(kwd, MiscType::ModifyAngerOfCreatureInLairPerSecond) as i32;
        let heal = misc_value(kwd, MiscType::ModifyHealthOfCreatureInLairPerSecond) as i32;
        let creature = &mut self.creatures[id.0];
        if let Some(mood) = creature.mood.as_mut() {
            mood.add(REASON_OTHER, anger);
        }
        if let Some(health) = creature.health.as_mut() {
            if health.current < health.maximum {
                health.current += heal.min(health.maximum - health.current);
            }
        }
    }

    /// `CreatureController.rebel`: кровать убирается, существо переходит к
    /// героям с целью убить своего хранителя и начинает с `IDLE`.
    fn rebel(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let keeper = self.creatures[id.0].owner_id;
        self.remove_lair(id);
        let creature = &mut self.creatures[id.0];
        // `new Owner(GOOD, GOOD)`: обе части владельца.
        creature.owner_id = GOOD_PLAYER_ID as u8;
        creature.control_id = GOOD_PLAYER_ID as u8;
        creature.kill_player = Some(keeper);
        // `CreatureController.rebel`: событие видит только прежний хранитель.
        self.emit_game_event(GameEvent::new(GameEventType::CreatureRebelled).to_player(keeper));
        self.change_state(kwd, id, def, AiState::Idle, time, rng);
    }

    /// `KillPlayer.isTargetPresent`: хранитель ту цели участвует в уровне, не
    /// разбит и у него есть Сердце.
    fn kill_player_present(&self, keeper: u8) -> bool {
        i16::from(keeper) >= KEEPER1_ID
            && self
                .keeper(keeper)
                .is_some_and(|keeper| !keeper.is_destroyed() && keeper.dungeon_heart_location().is_some())
    }

    /// Тайл цели `KillPlayer`: ближайший к существу тайл комнаты Сердца
    /// (`KillPlayer.getTarget`); без комнаты — сам тайл Сердца.
    fn kill_player_target(&self, id: WorldCreatureId) -> Option<(u8, Point)> {
        let keeper = self.creatures[id.0].kill_player?;
        if !self.kill_player_present(keeper) {
            return None;
        }
        let (heart_x, heart_y) = self.keeper(keeper)?.dungeon_heart_location()?;
        let location = (u16::try_from(heart_x).ok()?, u16::try_from(heart_y).ok()?);
        let start = position_tile(self.creatures[id.0].pose.position)?;
        let target = self
            .rooms
            .iter()
            .find(|room| room.coordinates.contains(&location))
            .and_then(|room| {
                room.coordinates.iter().copied().min_by_key(|&tile| {
                    let dx = i64::from(tile.0) - i64::from(start.0);
                    let dz = i64::from(tile.1) - i64::from(start.1);
                    dx * dx + dz * dz
                })
            })
            .unwrap_or(location);
        Some((keeper, target))
    }

    /// `hasObjective && followObjective` для `KILL_PLAYER`:
    /// `TaskManager.assignObjectiveTask` создаёт задачу `KillPlayer`, только
    /// если к Сердцу цели есть путь (`wayFound`), иначе существо пробует
    /// снова при следующем поиске работы. Копание к цели отрядом в Rust не
    /// перенесено: путь ищется только по доступным тайлам.
    pub(super) fn follow_objective(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let Some((keeper, tile)) = self.kill_player_target(id) else { return false };
        if !self.task_reachable(kwd, id, tile) {
            return false;
        }
        self.set_mood_work(id, MoodWork::new(MoodTask::KillPlayer { keeper }, tile));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{AiState, REASON_OTHER};
    use ok_assets::kwd::creatures::CreatureAttributes;
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const WIDTH: u16 = 8;
    const HEIGHT: u16 = 6;

    fn fixture(starts: &[(u8, u16, u16)]) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: OWNER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    ok_assets::kwd::terrain::Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..ok_assets::kwd::terrain::Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            time_sleep: 10,
                            anger_in_hand: 40,
                            distance_can_see: 5.0,
                            distance_can_hear: 5.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(
                starts
                    .iter()
                    .map(|&(owner, x, z)| {
                        Thing::KeeperCreature(KeeperCreature {
                            player_id: owner,
                            base: CreatureThing {
                                creature_id: 1,
                                pos_x: i32::from(x),
                                pos_y: i32::from(z),
                                level: 1,
                                initial_health: 100,
                                flags: thing_creature_flag::WILL_FIGHT,
                                ..CreatureThing::default()
                            },
                            ..KeeperCreature::default()
                        })
                    })
                    .collect(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    fn definition(kwd: &KwdFile) -> &Creature {
        kwd.creatures.as_ref().expect("creatures").get(&1).expect("creature")
    }

    /// C3: `rebel` ставит цель `KILL_PLAYER` на своего хранителя, и существо
    /// получает задачу `KillPlayer` с путём к его Сердцу.
    #[test]
    fn rebel_assigns_kill_player_task_to_keeper() {
        let (kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        let id = WorldCreatureId(0);
        world
            .research
            .keeper_mut(OWNER)
            .expect("keeper")
            .set_dungeon_heart_location(Some((5, 4)));
        world.creatures[id.0].ai_state = Some(AiState::Work);
        let def = definition(&kwd);
        let mut rng = JavaRandom::new(0);

        world.rebel(&kwd, id, def, 1.0, &mut rng);

        // U34: `CREATURE_REBELLED` получает прежний хранитель.
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureRebelled);
        assert_eq!(events[0].player, Some(OWNER));

        assert_eq!(world.creatures[id.0].owner_id, GOOD_PLAYER_ID as u8);
        assert_eq!(world.creatures[id.0].kill_player, Some(OWNER));
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Work));
        let work = world.creatures[id.0].mood_work.expect("KillPlayer task");
        assert_eq!(work.task, MoodTask::KillPlayer { keeper: OWNER });
        assert_eq!(work.target(), [5.0, 4.0]);
    }

    /// `Sulk.sulkOutLoud`: обида в логове публикует `CREATURE_SULK`
    /// (id типа существа) на тайле задачи.
    #[test]
    fn sulk_emits_creature_sulk_event() {
        use crate::world::{GameEventEntity, GameEventType, ThingFlag};

        let (kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        let id = WorldCreatureId(0);
        world.take_game_events();

        world.sulk(&kwd, id, MoodWork::new(MoodTask::Sulk, (2, 2)), 0.0);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureSulk);
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Creature));
        assert_eq!(events[0].subject_id, 1);
        assert_eq!(events[0].entity, Some(GameEventEntity::Creature(id)));
        assert_eq!(events[0].tile, Some((2, 2)));
    }

    /// C3: без живого хранителя с Сердцем задачи нет.
    #[test]
    fn kill_player_objective_needs_living_keeper() {
        let (kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[id.0].kill_player = Some(OWNER);

        assert!(!world.follow_objective(&kwd, id));
        assert!(world.creatures[id.0].mood_work.is_none());

        world
            .research
            .keeper_mut(OWNER)
            .expect("keeper")
            .set_dungeon_heart_location(Some((5, 4)));
        assert!(world.follow_objective(&kwd, id));
    }

    /// C20: `isTimeToReEvaluate` — у героя 12 тактов, у остальных 5 секунд.
    #[test]
    fn idle_recheck_interval_is_twelve_ticks_for_heroes() {
        let (_kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        let def_id = WorldCreatureId(0);
        assert_eq!(world.idle_recheck_interval(def_id), 5.0);

        world.creatures[def_id.0].owner_id = GOOD_PLAYER_ID as u8;
        let interval = world.idle_recheck_interval(def_id);
        let ticks = interval * f32::from(world.logic_ticks_per_second());
        assert!((interval - 12.0 / 30.0).abs() < 1e-6, "interval {interval}");
        assert!((ticks - 12.0).abs() < 1e-4, "ticks {ticks}");
    }

    /// C22: в руке после 20 секунд гнев `angerInHand/4` прибавляется раз в
    /// игровую секунду; сброс из руки прекращает начисление.
    #[test]
    fn held_in_hand_anger_grows_once_per_second_after_twenty() {
        let (kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[id.0].hand_carried = true;
        let other = |world: &World| world.creatures[id.0].mood.expect("mood").get(REASON_OTHER);

        world.tick_mood(&kwd, 0.0, 0.5);
        assert_eq!(other(&world), 0);
        // ровно 20 секунд — ещё нет
        world.tick_mood(&kwd, 20.0, 0.5);
        assert_eq!(other(&world), 0);
        // больше 20, но секунда не сменилась
        world.tick_mood(&kwd, 20.5, 0.5);
        assert_eq!(other(&world), 0);
        // первая целая секунда после 20
        world.tick_mood(&kwd, 21.0, 0.5);
        assert_eq!(other(&world), 40 / 4);
        world.tick_mood(&kwd, 21.5, 0.5);
        assert_eq!(other(&world), 40 / 4);
        world.tick_mood(&kwd, 22.0, 0.5);
        assert_eq!(other(&world), 2 * (40 / 4));

        world.creatures[id.0].hand_carried = false;
        world.tick_mood(&kwd, 23.0, 0.5);
        assert_eq!(other(&world), 2 * (40 / 4));
    }

    /// `findMoodJob`: под поднятым знаменем Призыва к оружию работа
    /// настроения не даётся, без знамени — даётся.
    #[test]
    fn mood_job_held_by_call_to_arms_banner() {
        use crate::world::WorldBanner;
        use ok_assets::kwd::creatures::JobPreference;

        let (mut kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        let id = WorldCreatureId(0);
        let def = kwd.creatures.as_mut().expect("creatures").get_mut(&1).expect("def");
        def.unhappy_jobs = [
            JobPreference { job_type: job_type::EXPLORE, chance: 100, ..JobPreference::default() },
            JobPreference::default(),
        ];
        world.creatures[id.0].mood.as_mut().expect("mood").counters = [0, 0, 0, 0, 0, 30_000];
        // `EXPLORE` ищет ничейный достижимый тайл: карта фикстуры своя.
        for tile in &mut world.tiles {
            tile.owner_id = NEUTRAL_PLAYER_ID;
        }
        let def = definition(&kwd).clone();
        let mut rng = JavaRandom::new(0);

        world.banners.push(Some(WorldBanner {
            owner_id: OWNER,
            position: (2, 2),
            wave_time: 0.0,
            upkeep_time: 0.0,
            call_time: 0.0,
            calls: 0,
            remove_time: -1.0,
            mana_generation: 0,
        }));
        assert!(!world.find_mood_job(&kwd, id, &def, 10.0, &mut rng), "banner holds mood job");

        world.banners.clear();
        assert!(world.find_mood_job(&kwd, id, &def, 10.0, &mut rng), "no banner: mood job given");
        assert!(world.creatures[id.0].mood_work.is_some());
    }

    /// `TaskManager`: проба EXPLORE выбирает точку, но не назначает её;
    /// назначение использует следующие броски общего генератора задач.
    #[test]
    fn explore_probe_and_assignment_continue_the_room_and_wander_random_stream() {
        let (kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        let id = WorldCreatureId(0);
        let def = definition(&kwd);
        for tile in &mut world.tiles {
            tile.owner_id = NEUTRAL_PLAYER_ID;
        }
        // java.util.Random(67): кровать 1485, проба (6, 2), работа (0, 4).
        let mut rng = JavaRandom::new(67);
        world.set_utils_random_seed(1);
        assert_eq!(rng.next_int(2048), 1485);
        assert!(world.other_happy_job_available(&kwd, id, def, job_type::EXPLORE, 0.0, &mut rng));
        assert!(world.creatures[id.0].mood_work.is_none());
        assert!(world.assign_job(&kwd, id, def, job_type::EXPLORE, 0.0, &mut rng));
        let work = world.creatures[id.0].mood_work.expect("Explore task");
        assert_eq!(work.task, MoodTask::Explore);
        assert_eq!(work.tile, (0, 4));
        assert_eq!(rng.next_int(100), 93);
    }

    /// `Leave.isValid`: нельзя упасть в пустоту, если прежнего портала уже нет.
    #[test]
    fn leaving_creature_cancels_task_if_portal_instance_is_removed() {
        use ok_assets::kwd::catalog::{room_flag, Room};
        use ok_assets::kwd::terrain::Terrain;

        let (mut kwd, _) = fixture(&[(OWNER, 1, 1)]);
        let portal_terrain = 10_u8;
        let portal = Room {
            room_id: 12,
            terrain_id: portal_terrain,
            tile_construction: TileConstruction::ThreeByThree,
            flags: room_flag::PLACEABLE_ON_LAND,
            ..Room::default()
        };
        kwd.rooms = Some([(portal.room_id, portal.clone())].into());
        kwd.rooms_by_terrain_id = Some([(portal_terrain, portal)].into());
        kwd.terrain_tiles.as_mut().unwrap().insert(portal_terrain, Terrain {
            terrain_id: portal_terrain,
            flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
            destroyed_type_terrain_id: 1,
            ..Terrain::default()
        });
        let map = kwd.map.as_mut().unwrap();
        for z in 2..=4 {
            for x in 2..=4 {
                map.tiles[(z * u32::from(WIDTH) + x) as usize].terrain_id = portal_terrain;
            }
        }
        let mut world = World::new(&kwd, &[OWNER]).unwrap();
        let id = WorldCreatureId(0);
        let def = definition(&kwd);
        let mut rng = JavaRandom::new(0);
        assert!(world.assign_leave_task(&kwd, id, false));
        let work = world.creatures[id.0].mood_work.expect("Leave task");
        assert_eq!(work.tile, (3, 3));
        assert!(world.mood_work_valid(id, &work));
        world.creatures[id.0].ai_state = Some(AiState::Work);

        // Удаление меняет инстанс комнаты; старый task не оживает.
        world.destroy_room_tiles(&kwd, &[work.tile]);
        assert!(!world.mood_work_valid(id, &work));
        world.mood_work_update(&kwd, id, def, work, 1.0, &mut rng);
        assert!(world.creatures[id.0].mood_work.is_none());
        assert!(!world.creatures[id.0].falling);
    }

    /// `chooseOnWeight`: одна работа выбирается всегда; из двух
    /// равновероятных — одна из них (бросок тратится в обоих случаях).
    #[test]
    fn choose_job_on_weight_picks_available() {
        let (_kwd, mut world) = fixture(&[(OWNER, 2, 2)]);
        assert_eq!(world.choose_job_on_weight(&[100]), Some(0));
        let picked = world.choose_job_on_weight(&[50, 50]);
        assert!(matches!(picked, Some(0) | Some(1)));
        assert_eq!(world.choose_job_on_weight(&[]), None);
    }
}
