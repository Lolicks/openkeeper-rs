//! Логово и сон существа, которое не рабочий: компонент `CreatureSleep`,
//! `CreatureSleepSystem`, `LairController`/`RoomLairControl`, задачи
//! `ClaimLair` и `GoToSleep`, `TaskManager.assignClosestRoomTask` для логова,
//! `assignSleepTask`, `CreatureController.needsLair`/`hasLair`/`findLair`/
//! `isNeedForSleep`/`goToSleep`/`goToSleepAfterLairDrop`/`sleep`/
//! `isEnoughSleep`, `EntityController.removeLair` и состояние `SLEEPING`
//! (OpenKeeper, GPL-3.0-or-later).
//!
//! Усталое существо хранителя, которое не может лечь (не спит, не ест и не
//! идёт в логово или к еде), каждый такт получает урон
//! `CANNOT_SLEEP_MODIFY_CREATURE_HEALTH_PER_SECOND / ticksPerSec` (целое
//! деление, отрицательное значение — урон). Спящий в логове получает
//! `CreatureRecuperating`, по которому `HealthSystem` (`health.rs`) лечит его
//! раз в секунду; раненый просыпается только с полным здоровьем
//! (`isEnoughSleep`).
//!
//! Состояние `RECUPERATING` в Java недостижимо: в него никто не переходит,
//! лечение идёт в `SLEEPING`, поэтому оно не перенесено. Не перенесены и
//! событие `ROOM_WANTED` игроку, перенос кроватей при
//! перестройке или продаже комнаты (`detachAllItems`) и перепроверка логова
//! у стражника (`GUARD`).

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::research_work::AiState;
use super::{object_position_y, World, WorldCreatureId, WorldObject, WorldObjectId};
use crate::keeper::KEEPER1_ID;
use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{room_accessible, JavaRandom, NavigationAgent, PathFinder, Point};

/// Комната `Lair` в Rooms.kwd.
pub const LAIR_ROOM_ID: u8 = 2;

/// `CreatureController.goToSleep`: попытки не чаще раза в секунду.
const SLEEP_ATTEMPT_INTERVAL: f64 = 1.0;

/// Порт компонента `CreatureSleep`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreatureSleep {
    /// `lairObjectId`: кровать. Остаётся и после того, как кровать убрана,
    /// тогда `hasLair` ложно.
    pub lair: Option<WorldObjectId>,
    /// Последняя «защёлка» усталости или такт сна.
    pub last_sleep_time: f64,
    pub sleep_start_time: f64,
    /// Сколько тактов сна ещё нужно.
    pub sleep_need: i32,
    /// Время последней попытки пойти спать.
    pub last_sleep_attempt_time: f64,
}

impl CreatureSleep {
    /// `new CreatureSleep(null, gameTime, 0, 0)` при появлении существа.
    pub(super) fn new(last_sleep_time: f64) -> Self {
        Self {
            lair: None,
            last_sleep_time,
            sleep_start_time: 0.0,
            sleep_need: 0,
            last_sleep_attempt_time: f64::NEG_INFINITY,
        }
    }
}

/// Порт `RoomLairControl` комнаты-логова: по одной кровати на тайл.
#[derive(Debug, Clone, Default)]
pub struct Lair {
    /// `objectsByCoordinate`.
    beds: BTreeMap<Point, WorldObjectId>,
    /// `Storage.currentCapacity`.
    used_capacity: usize,
    /// `Storage.maxCapacity`: все тайлы комнаты на момент постройки.
    max_capacity: usize,
}

impl Lair {
    pub fn used_capacity(&self) -> usize {
        self.used_capacity
    }

    pub fn max_capacity(&self) -> usize {
        self.max_capacity
    }

    pub fn is_full_capacity(&self) -> bool {
        self.used_capacity >= self.max_capacity
    }

    pub fn beds(&self) -> impl Iterator<Item = (Point, WorldObjectId)> + '_ {
        self.beds.iter().map(|(&tile, &bed)| (tile, bed))
    }

    /// `reattachLairs`: кровать снимается со старого тайла и вешается на
    /// новый (уже проверено, что он свободен).
    pub(super) fn move_bed(&mut self, bed: WorldObjectId, to: Point) {
        if let Some(tile) = self.beds.iter().find_map(|(&tile, &b)| (b == bed).then_some(tile)) {
            self.beds.remove(&tile);
            self.used_capacity = self.used_capacity.saturating_sub(1);
        }
        if self.beds.insert(to, bed).is_none() {
            self.used_capacity += 1;
        }
    }
}

/// Перенесённые задачи логова и сна.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LairWork {
    /// `ClaimLair`: поставить кровать на тайл комнаты.
    Claim {
        room: u32,
        tile: Point,
        /// `TaskComponent.taskStarted`.
        started: bool,
        executed: bool,
    },
    /// `GoToSleep`: тайл кровати на момент создания задачи.
    Sleep { tile: Point, started: bool, executed: bool },
}

impl LairWork {
    /// `getTaskLocation`.
    pub fn tile(&self) -> Point {
        match *self {
            LairWork::Claim { tile, .. } | LairWork::Sleep { tile, .. } => tile,
        }
    }

    pub fn started(&self) -> bool {
        match *self {
            LairWork::Claim { started, .. } | LairWork::Sleep { started, .. } => started,
        }
    }

    fn start(&mut self) {
        match self {
            LairWork::Claim { started, .. } | LairWork::Sleep { started, .. } => *started = true,
        }
    }

    fn executed(&self) -> bool {
        match *self {
            LairWork::Claim { executed, .. } | LairWork::Sleep { executed, .. } => executed,
        }
    }
}

fn center((x, z): Point) -> PlanePoint {
    [f32::from(x), f32::from(z)]
}

fn distance(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

impl World {
    /// Логово комнаты с данным номером.
    pub fn lair(&self, room_index: u32) -> Option<&Lair> {
        self.lairs.get(&room_index)
    }

    /// `RoomLairControl.detachAllItems`: кровати логова отделяются, но не
    /// удаляются; вместимость освобождается. Реестр логова остаётся (Java
    /// чистит только `objectsByCoordinate`), поэтому после вызова
    /// `reattach_lairs` кладёт кровати обратно или удаляет их.
    pub(super) fn detach_lair_items(&mut self, room_index: u32) -> Vec<WorldObjectId> {
        let Some(lair) = self.lairs.get_mut(&room_index) else {
            return Vec::new();
        };
        let beds: Vec<WorldObjectId> = lair.beds.values().copied().collect();
        lair.beds.clear();
        lair.used_capacity = 0;
        beds
    }

    /// Регистрация хранилища свежепостроенного Логова.
    pub(super) fn register_lair_room(&mut self, room_index: u32) {
        if let Some(room) = self.rooms.get(room_index as usize) {
            let max_capacity = room.coordinates.len();
            self.lairs
                .insert(room_index, Lair { max_capacity, ..Lair::default() });
        }
    }

    /// `LairController.construct`: хранилище кроватей на все тайлы комнаты.
    pub(super) fn init_lairs(&mut self) {
        for (index, room) in self.rooms.iter().enumerate() {
            if room.room_id == LAIR_ROOM_ID {
                let max_capacity = room.coordinates.len();
                self.lairs.insert(index as u32, Lair { max_capacity, ..Lair::default() });
            }
        }
    }

    /// `CreatureSleepSystem.processTick`. Состояние берётся из `CreatureAi`
    /// на конец прошлого такта существа (у расставленного существа — `IDLE`).
    pub(super) fn tick_sleep(&mut self, kwd: &KwdFile, time: f64) {
        let tps = i32::from(self.logic_ticks_per_second());
        // (int) значение / ticksPerSecond: сперва отбрасывается дробь, потом делится
        let cannot_sleep_per_tick =
            misc_value(kwd, MiscType::CannotSleepModifyCreatureHealthPerSecond) as i32 / tps;
        for creature in &mut self.creatures {
            // Без сознания и мёртвые не устают. Пауза — только на настоящем
            // падении (`CreatureFall` с высотой): приземлившееся существо
            // в `fall_recovery` такт сна не пропускает.
            // CreatureSleepSystem sees CreatureAi from the prior actor update.
            // A new rescue can still have Unconscious, but it consumes debt
            // if the target's AI already recorded SLEEPING after delivery.
            let rescued_sleep = creature.is_rescued_into_bed() && creature.recorded_state == Some(AiState::Sleeping);
            if (creature.condition != super::CreatureCondition::Mobile && !rescued_sleep) || creature.fall.is_some() {
                continue;
            }
            let Some(sleep) = creature.sleep.as_mut() else { continue };
            let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id)) else {
                continue;
            };
            let state = creature.recorded_state.unwrap_or(AiState::Idle);
            // `CreatureSleepSystem`: обустройство логова и Казино с начатой
            // задачей (`CLAIM_LAIR`/`GAMBLE` в `WORK`) усталость не копят;
            // часы бодрости идут дальше, поэтому защёлка срабатывает сразу
            // после выхода из задачи.
            if state == AiState::Work
                && (matches!(creature.lair_work, Some(LairWork::Claim { started: true, .. }))
                    || creature.gamble_work.is_some_and(|work| work.started))
            {
                continue;
            }
            // updateSleep
            let time_sleep = def.attributes.time_sleep as i32;
            if time_sleep <= 0 {
                continue;
            }
            match state {
                AiState::Sleeping => {
                    sleep.last_sleep_time = time;
                    sleep.sleep_need = (sleep.sleep_need - 1).max(0);
                }
                // `updateSleep`: защёлка не срабатывает в `EATING` и у
                // пленника/пытаемого (состояний `IMPRISONED`/`TORTURED`
                // в Rust нет — флаги; `UNCONSCIOUS`/`DEAD` отсечены выше).
                AiState::Eating => {}
                _
                    if creature.imprisoned
                        || creature.tortured
                        || creature.tortured_info.is_some() =>
                {
                }
                _ if time - sleep.last_sleep_time >= f64::from(def.attributes.time_awake) => {
                    sleep.last_sleep_time = time;
                    sleep.sleep_need = time_sleep * tps;
                }
                _ => {}
            }
            let sleep_need = sleep.sleep_need;
            // Уставшее существо хранителя не в постели и не на пути к ней
            // (или к еде) каждый такт теряет (или получает) здоровье
            // `isUpAndAbout`: ложно только у спящего/едока и пленника/
            // пытаемого; `STUNNED`, `FOLLOW`, `COMBAT_PIT` — по умолчанию.
            let up_and_about = if creature.imprisoned
                || creature.tortured
                || creature.tortured_info.is_some()
            {
                false
            } else {
                match state {
                    AiState::Sleeping | AiState::Eating => false,
                    AiState::Work => creature.lair_work.is_none() && creature.eat_work.is_none(),
                    AiState::Idle
                    | AiState::Fight
                    | AiState::Flee
                    | AiState::BackOff
                    | AiState::MeleeAttack
                    | AiState::TellingOff
                    | AiState::Chicken
                    | AiState::Celebrating
                    | AiState::Dancing
                    | AiState::HeroRecuperating
                    | AiState::EnteringDungeon
                    | AiState::Follow
                    | AiState::CombatPit
                    | AiState::CastSpell
                    | AiState::Stunned
                    | AiState::CallToArms => true,
                }
            };
            if cannot_sleep_per_tick != 0
                && sleep_need > 0
                && up_and_about
                && i16::from(creature.owner_id) >= KEEPER1_ID
            {
                creature.add_damage(-cannot_sleep_per_tick);
            }
        }
    }

    /// `CreatureController.needsLair`.
    pub(super) fn needs_lair(&self, def: &Creature, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        i16::from(creature.owner_id) >= KEEPER1_ID && def.lair_object_id != 0 && creature.sleep.is_some()
    }

    /// `CreatureController.hasLair`: кровать назначена и ещё существует.
    pub(super) fn has_lair(&self, id: WorldCreatureId) -> bool {
        self.lair_location(id).is_some()
    }

    /// `CreatureController.getLairLocation`.
    pub(super) fn lair_location(&self, id: WorldCreatureId) -> Option<Point> {
        let bed = self.object(self.creatures[id.0].sleep?.lair?)?;
        position_tile([bed.position[0], bed.position[2]])
    }

    /// `CreatureController.isNeedForSleep`.
    pub(super) fn is_need_for_sleep(&self, def: &Creature, id: WorldCreatureId) -> bool {
        self.needs_lair(def, id)
            && def.attributes.time_sleep > 0
            && self.creatures[id.0].sleep.is_some_and(|sleep| sleep.sleep_need > 0)
    }

    /// `CreatureController.isEnoughSleep`.
    fn is_enough_sleep(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        creature.sleep.is_some_and(|sleep| sleep.sleep_need == 0)
            && creature.health.is_none_or(|health| health.current == health.maximum)
    }

    /// `CreatureController.goToSleep`: не чаще раза в секунду, затем `assignSleepTask`.
    pub(super) fn go_to_sleep(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> bool {
        let Some(sleep) = self.creatures[id.0].sleep.as_mut() else { return false };
        if time - sleep.last_sleep_attempt_time < SLEEP_ATTEMPT_INTERVAL {
            return false;
        }
        sleep.last_sleep_attempt_time = time;
        self.assign_sleep_task(kwd, id)
    }

    /// `AbstractTask.isReachable`: к тайлу задачи есть переход хотя бы с
    /// одного соседнего (или с него самого), и до него есть путь.
    pub(super) fn task_reachable(&self, kwd: &KwdFile, id: WorldCreatureId, target: Point) -> bool {
        let creature = &self.creatures[id.0];
        let Some(start) = position_tile(creature.pose.position) else { return false };
        let agent = self.creature_agent(kwd, creature);
        let on_map = |point: &Point| self.tile(point.0, point.1).is_some();
        if !super::dig_work::around(target).filter(on_map).any(|from| agent.cost(self, kwd, from, target).is_some()) {
            return false;
        }
        PathFinder::new(self, kwd, agent).is_reachable(start, target)
    }

    /// `TaskManager.assignSleepTask`: `GoToSleep` к тайлу кровати.
    fn assign_sleep_task(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        // InstalledResearchProbe Java-прогона исследования не даёт этой задачи
        if self.research_only {
            return false;
        }
        let Some(tile) = self.lair_location(id) else { return false };
        if !self.task_reachable(kwd, id, tile) {
            return false;
        }
        // setAssignedTask снимает прежнюю задачу
        let creature = &mut self.creatures[id.0];
        creature.research_work = None;
        creature.train_work = None;
        creature.manufacture_work = None;
        creature.haul_work = None;
        creature.gamble_work = None;
        creature.collect_work = None;
        creature.torture_work = None;
        creature.pray_work = None;
        creature.guard_work = None;
        creature.training_task = false;
        creature.training_started = false;
        creature.eat_work = None;
        creature.pay_work = None;
        creature.mood_work = None;
        creature.lair_work = Some(LairWork::Sleep { tile, started: false, executed: false });
        true
    }

    /// Места под кровать (`getAvailableCoordinates`): доступные тайлы комнаты
    /// без кровати; у заполненного логова мест нет.
    pub(super) fn lair_spots(&self, kwd: &KwdFile, room: u32) -> Vec<Point> {
        let lair = &self.lairs[&room];
        if lair.is_full_capacity() {
            return Vec::new();
        }
        self.rooms[room as usize]
            .coordinates
            .iter()
            .copied()
            .filter(|&tile| room_accessible(self, kwd, None, tile, room) && !lair.beds.contains_key(&tile))
            .collect()
    }

    /// `roomTasks`: тайлы назначенных задач `ClaimLair` комнаты.
    fn claim_points(&self, room: u32) -> Vec<Point> {
        self.creatures
            .iter()
            .filter_map(|c| match c.lair_work {
                Some(LairWork::Claim { room: r, tile, .. }) if r == room => Some(tile),
                _ => None,
            })
            .collect()
    }

    /// `CreatureController.findLair` → `TaskManager.assignClosestRoomTask(LAIR)`.
    pub(super) fn find_lair(&mut self, kwd: &KwdFile, id: WorldCreatureId, rng: &mut JavaRandom) -> bool {
        if self.research_only {
            return false;
        }
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        let Some(start) = position_tile(creature.pose.position) else { return false };
        // `assignClosestRoomTask(LAIR)`: комнат нет — просьба LAIR.
        let has_lair_room = self
            .rooms
            .iter()
            .any(|room| room.room_id == LAIR_ROOM_ID && room.owner_id == owner);
        if !has_lair_room {
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_LAIR);
        }
        // Как TreeMap в TaskManager: более поздняя комната на той же дистанции заменяет предыдущую.
        let mut rooms = BTreeMap::new();
        for &index in self.lairs.keys() {
            let room = &self.rooms[index as usize];
            if room.owner_id != owner || room.destroyed || self.lair_spots(kwd, index).is_empty() {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&tile| distance(start, tile)).min() {
                rooms.insert(nearest, index);
            }
        }
        for index in rooms.into_values() {
            let lair = &self.lairs[&index];
            let mut spots = self.lair_spots(kwd, index);
            let points = self.claim_points(index);
            if !points.is_empty() {
                let free: Vec<_> = spots.iter().copied().filter(|tile| !points.contains(tile)).collect();
                if !free.is_empty() || points.len() + lair.used_capacity >= lair.max_capacity {
                    spots = free;
                }
            }
            let target = match spots.as_slice() {
                [] => continue,
                [only] => *only,
                _ => spots[rng.next_int(spots.len() as u32) as usize],
            };
            let creature = &self.creatures[id.0];
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            if pathfinder.is_reachable(start, target) {
                let creature = &mut self.creatures[id.0];
                creature.research_work = None;
                creature.train_work = None;
                creature.manufacture_work = None;
                creature.haul_work = None;
                creature.gamble_work = None;
                creature.collect_work = None;
                creature.torture_work = None;
                creature.pray_work = None;
                creature.guard_work = None;
                creature.training_task = false;
                creature.training_started = false;
                creature.eat_work = None;
                creature.pay_work = None;
        creature.mood_work = None;
                creature.lair_work = Some(LairWork::Claim { room: index, tile: target, started: false, executed: false });
                return true;
            }
        }
        false
    }

    /// `AbstractRoomTask.isValid` для `ClaimLair` и `GoToSleep.isValid`.
    fn lair_work_valid(&self, id: WorldCreatureId, work: LairWork) -> bool {
        if work.executed() {
            return false;
        }
        match work {
            LairWork::Claim { room, .. } => {
                let state = &self.rooms[room as usize];
                state.owner_id == self.creatures[id.0].owner_id
                    && !state.destroyed
                    && self.lairs.get(&room).is_some_and(|lair| !lair.is_full_capacity())
            }
            LairWork::Sleep { .. } => self.has_lair(id),
        }
    }

    /// `navigateToAssignedTask` для `ClaimLair` и `GoToSleep`: цель — центр тайла.
    pub(super) fn navigate_to_lair_work(&mut self, kwd: &KwdFile, id: WorldCreatureId, work: LairWork, time: f64) {
        let target = center(work.tile());
        self.navigate_creature_to_work(kwd, id, target, None, None, time);
    }

    /// `WORK.update` с задачей логова или сна: они не прерываются нуждами.
    pub(super) fn lair_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        work: LairWork,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if !self.lair_work_valid(id, work) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        let target = center(work.tile());
        if creature.is_at_work_target(target, target) {
            // executeAssignedTask: отметка начала, повторная проверка, затем executeTask
            let mut work = work;
            work.start();
            self.creatures[id.0].lair_work = Some(work);
            if self.lair_work_valid(id, work) {
                match work {
                    LairWork::Claim { room, tile, .. } => self.claim_lair(kwd, id, def, room, tile, time, rng),
                    LairWork::Sleep { .. } => {
                        // GoToSleep.executeTask: сон, затем отметка одноразовой задачи,
                        // которая к этому времени уже снята выходом из WORK
                        self.sleep(kwd, id, def, time, rng);
                    }
                }
            }
        } else if creature.navigation().is_none() {
            self.navigate_to_lair_work(kwd, id, work, time);
        }
    }

    /// `ClaimLair.executeTask`. Без объекта кровати существо, как в DK II,
    /// так и «обустраивается»: задача не отмечается исполненной.
    #[allow(clippy::too_many_arguments)]
    fn claim_lair(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        room: u32,
        tile: Point,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if def.lair_object_id == 0 {
            return;
        }
        if let Some(bed) = self.add_bed(kwd, id, def, room, tile, rng) {
            if let Some(sleep) = self.creatures[id.0].sleep.as_mut() {
                sleep.lair = Some(bed);
            }
            let sleeps_below = self.level_variable(MiscType::CreatureSleepsWhenBelowPercentHealth.value());
            let percentage = self.creatures[id.0]
                .health
                .map_or(0, |health| (health.current as f32 * 100.0 / health.maximum as f32) as i32);
            if percentage < sleeps_below {
                self.go_to_sleep_after_lair_drop(kwd, id, def, time, rng);
            }
        }
        // executed ставится на самой задаче ClaimLair; если её уже сменил
        // GoToSleep, снятая задача никому не видна
        if let Some(LairWork::Claim { executed, .. }) = self.creatures[id.0].lair_work.as_mut() {
            *executed = true;
        }
    }

    /// `RoomLairControl.addItem`: кровать на тайле, если её ещё нет, с
    /// случайным поворотом из общего генератора.
    pub(super) fn add_bed(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        room: u32,
        tile: Point,
        rng: &mut JavaRandom,
    ) -> Option<WorldObjectId> {
        if let Some(&bed) = self.lairs.get(&room)?.beds.get(&tile) {
            return Some(bed);
        }
        if def.lair_object_id == 0 {
            return None;
        }
        // DK II даёт каждой новой кровати случайный поворот (0x48AD50)
        let rotation = rng.next_int(2048) as f32 * (std::f32::consts::TAU / 2048.0);
        let bed = self.push_object(WorldObject {
            object_id: def.lair_object_id,
            owner_id: self.creatures[id.0].owner_id,
            position: [f32::from(tile.0), object_position_y(def.lair_object_id), f32::from(tile.1)],
            rotation,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: super::object_health(kwd, def.lair_object_id),
            damage: 0,
            regeneration: super::object_regeneration(kwd, def.lair_object_id),
            regeneration_time: None,
            decay: None,
        });
        let lair = self.lairs.get_mut(&room)?;
        lair.beds.insert(tile, bed);
        lair.used_capacity += 1;
        Some(bed)
    }

    /// `CreatureController.goToSleepAfterLairDrop`: раненое существо сразу
    /// ложится в только что поставленную кровать, если стоит в её логове.
    fn go_to_sleep_after_lair_drop(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) -> bool {
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return false;
        }
        if !self.needs_lair(def, id) || def.attributes.time_sleep == 0 || !self.has_lair(id) {
            return false;
        }
        let creature = &self.creatures[id.0];
        let Some(bed) = creature.sleep.and_then(|sleep| sleep.lair) else { return false };
        let Some(room) = position_tile(creature.pose.position)
            .and_then(|(x, z)| self.tile(x, z))
            .and_then(|tile| tile.room_id)
        else {
            return false;
        };
        let state = &self.rooms[room as usize];
        let stored_here = self.lairs.get(&room).is_some_and(|lair| lair.beds.values().any(|&b| b == bed));
        if state.destroyed || state.owner_id != creature.owner_id || !stored_here {
            return false;
        }
        self.assign_sleep_task(kwd, id)
    }

    /// `CreatureController.sleep`: существо ложится точно на кровать и
    /// смотрит туда же, куда она. `Navigation` не снимается, и руление
    /// продолжает вести спящего по старому пути, как в оригинале. Ошибка
    /// оригинала: агент `MovementSystem` держит свою позицию и на следующем
    /// шаге перетирает телепорт, спящий съезжает с кровати (см. `Steering`).
    pub(super) fn sleep(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let bed_id = self.creatures[id.0].sleep.and_then(|sleep| sleep.lair);
        let bed = bed_id
            .and_then(|bed| self.object(bed))
            .map(|bed| (bed.position, bed.rotation));
        let creature = &mut self.creatures[id.0];
        // Лечение и гнев в логове считаются от целой секунды, в которую существо легло
        let recovery_time = time.floor();
        creature.recuperating = Some(super::CreatureRecuperating {
            start_time: time,
            health_check_time: recovery_time,
            mood_check_time: recovery_time,
        });
        if let Some(sleep) = creature.sleep.as_mut() {
            sleep.last_sleep_time = time;
            sleep.sleep_start_time = time;
        }
        if let Some(([x, _, z], rotation)) = bed {
            creature.pose.position = [x, z];
            creature.pose.rotation = rotation;
        }
        // Анимация сна содержит кровать: `setLairVisible(false)`.
        if let Some(bed) = bed_id {
            self.set_object_visible(bed, false);
        }
        self.change_state(kwd, id, def, AiState::Sleeping, time, rng);
    }

    /// `SLEEPING.update`: проснуться без кровати или выспавшись.
    /// `isAttacked` в оригинале всегда ложно.
    pub(super) fn sleeping_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        if !self.has_lair(id) || self.is_enough_sleep(id) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
    }

    /// `EntityController.removeLair`: кровать убирается из логова и из мира,
    /// ссылка на неё у существа остаётся.
    pub(super) fn remove_lair(&mut self, id: WorldCreatureId) {
        let Some(bed) = self.creatures[id.0].sleep.and_then(|sleep| sleep.lair) else { return };
        for lair in self.lairs.values_mut() {
            if let Some(tile) = lair.beds.iter().find_map(|(&tile, &b)| (b == bed).then_some(tile)) {
                lair.beds.remove(&tile);
                lair.used_capacity -= 1;
                self.objects[bed.0] = None;
                self.hidden_objects.remove(&bed);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::CreatureCondition;
    use ok_assets::kwd::catalog::{room_flag, GameObject, Room, TileConstruction};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const WIDTH: u16 = 9;
    const HEIGHT: u16 = 6;
    const LAIR_TERRAIN: u8 = 16;
    const BED: u8 = 100;
    const CASINO_TERRAIN: u8 = 15;

    /// Карта 9×6: скала по краю, Логово на (2..=4, 2..=3), Казино на
    /// (5..=7, 1..=4), существо хранителя в центре логова. Кровать ставится
    /// тестом через `add_bed`, как это делает `ClaimLair`.
    fn fixture() -> (KwdFile, World) {
        let lair = Room {
            room_id: LAIR_ROOM_ID,
            terrain_id: LAIR_TERRAIN,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            ..Room::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|z| {
                        (0..WIDTH).map(move |x| {
                            let edge = x == 0 || z == 0 || x == WIDTH - 1 || z == HEIGHT - 1;
                            let in_lair = (2..=4).contains(&x) && (2..=3).contains(&z);
                            let in_casino = (5..=7).contains(&x) && (1..=4).contains(&z);
                            Tile {
                                terrain_id: if edge {
                                    3
                                } else if in_lair {
                                    LAIR_TERRAIN
                                } else if in_casino {
                                    CASINO_TERRAIN
                                } else {
                                    1
                                },
                                player_id: OWNER,
                                bridge: BridgeTerrainType::None,
                                unknown: 0,
                            }
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (3, terrain_flag::SOLID),
                    (LAIR_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (CASINO_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
                .into(),
            ),
            rooms: Some([(LAIR_ROOM_ID, lair.clone())].into()),
            rooms_by_terrain_id: Some(
                [
                    (LAIR_TERRAIN, lair),
                    (
                        CASINO_TERRAIN,
                        Room {
                            room_id: 15,
                            terrain_id: CASINO_TERRAIN,
                            tile_construction: TileConstruction::Normal,
                            flags: room_flag::SPECIAL_TILES,
                            objects: [32, 0, 0, 0, 0, 0, 0, 0],
                            ..Room::default()
                        },
                    ),
                ]
                .into(),
            ),
            objects: Some(
                [(BED, 0.0, 0)]
                    .map(|(object_id, width, flags)| {
                        (object_id, GameObject { object_id, width, flags, ..GameObject::default() })
                    })
                    .into(),
            ),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        lair_object_id: BED,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            time_sleep: 10,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 3,
                    pos_y: 2,
                    level: 1,
                    initial_health: 100,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    /// C1: смерть освобождает кровать (`DeathSystem` → `removePossession` →
    /// `removeLair`): `used_capacity` падает, тайл логова снова свободен.
    #[test]
    fn death_frees_lair_bed_and_capacity() {
        let (kwd, mut world) = fixture();
        let id = WorldCreatureId(0);
        let room = world.tile(3, 2).and_then(|tile| tile.room_id).expect("lair room");
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).cloned().expect("definition");
        let mut rng = JavaRandom::new(0);
        let bed = world.add_bed(&kwd, id, &def, room, (3, 2), &mut rng).expect("bed");
        world.creatures[id.0].sleep.as_mut().expect("sleep").lair = Some(bed);
        assert_eq!(world.lair(room).expect("lair").used_capacity(), 1);

        world.process_death(&kwd, id);

        let lair = world.lair(room).expect("lair");
        assert_eq!(lair.used_capacity(), 0);
        assert_eq!(lair.beds().count(), 0);
        assert!(world.object(bed).is_none());
        assert_eq!(world.creatures[id.0].condition, CreatureCondition::Dead);
    }

    /// Пауза усталости в Казино (`CreatureSleepSystem`): с начатой задачей
    /// `GAMBLE` в `WORK` такт сна полностью пропускается — ни защёлка
    /// усталости, ни урон за невозможность спать; без задачи защёлка есть.
    #[test]
    fn started_gamble_pauses_sleep_fatigue() {
        let (kwd, mut world) = fixture();
        let id = WorldCreatureId(0);
        world.creatures[id.0].gold = 1000;
        // Начатая задача GAMBLE в WORK (назначение ставит `go_gambling`;
        // здесь важна только начатая задача для паузы усталости).
        world.creatures[id.0].gamble_work = Some(super::super::casino::GambleWork {
            room_index: 0,
            furniture_tile: (6, 2),
            position: [6.0, 2.0],
            face: (6, 2),
            elapsed: 0.0,
            seconds_gambled: 0,
            last_time: 0.0,
            started: true,
        });
        world.creatures[id.0].recorded_state = Some(AiState::Work);
        let sleep = world.creatures[id.0].sleep.as_mut().expect("sleep");
        sleep.last_sleep_time = 0.0;
        sleep.sleep_need = 0;

        world.tick_sleep(&kwd, 100.0);

        let sleep = world.creatures[id.0].sleep.expect("sleep");
        assert_eq!(sleep.sleep_need, 0);
        assert_eq!(sleep.last_sleep_time, 0.0);

        world.creatures[id.0].gamble_work = None;
        world.tick_sleep(&kwd, 100.0);
        let sleep = world.creatures[id.0].sleep.expect("sleep");
        assert_eq!(sleep.sleep_need, 10 * 30);
        assert_eq!(sleep.last_sleep_time, 100.0);
    }

    /// Java CarryCreatureToLairTask and HealthSystem split bed delivery from
    /// the transition out of Unconscious. Exercise the delivering actor's real
    /// tick, the target actor on either side of it, and the real Health pass.
    #[test]
    fn rescue_to_lair_clears_unconscious_in_health_pass() {
        use crate::world::dig_work::{HaulPhase, HaulWork};
        use ok_assets::kwd::variables::MiscVariable;

        let mut wrong_timestamps = Vec::new();
        let mut cases = Vec::new();
        for hz in [8_u16, 30] {
            for has_bed in [false, true] {
                for delivery_first in [false, true] {
                    cases.push((hz, has_bed, delivery_first, false));
                }
            }
        }
        // One paired positive control: without poison the next whole
        // recovery second heals 10; with 4 poison it heals 6.
        cases.push((8, true, true, true));
        for (hz, has_bed, delivery_first, poisoned) in cases {
            let (mut kwd, _) = fixture();
            let things = kwd.things.as_mut().unwrap();
            things.push(things[0].clone());
            kwd.level.as_mut().unwrap().ticks_per_sec = hz;
            for (kind, value) in [
                (MiscType::CreatureDyingStateDurationSeconds, 5.0),
                (MiscType::ModifyHealthOfCreatureInLairPerSecond, 10.0),
            ] {
                let key = kind.value();
                kwd.vars.variables.insert(key, MiscVariable {
                    variable_id: key, value, ..Default::default()
                });
            }
            let mut world = World::new(&kwd, &[OWNER]).unwrap();
            let worker = WorldCreatureId(0);
            let target = WorldCreatureId(1);
            let mut rng = JavaRandom::new(41);
            let location = (3, 2);
            let room = world.tile(3, 2).unwrap().room_id.unwrap();
            if has_bed {
                let def = kwd.creatures.as_ref().unwrap().get(&1).unwrap();
                let bed = world.add_bed(&kwd, target, def, room, location, &mut rng).unwrap();
                world.creatures[target.0].sleep.as_mut().unwrap().lair = Some(bed);
            }

            let dt = 1.0 / f32::from(hz);
            for _ in 0..2 * hz {
                world.advance_logic_time(dt);
            }
            // C10 checks which actor tick publishes SLEEPING. Give
            // both engines the same stepped clock to keep this
            // assertion separate from the C4 nominal-clock issue.
            let entered_at = world.game_time();
            let old_stamp = 0.5;
            let subject = &mut world.creatures[target.0];
            subject.condition = CreatureCondition::Unconscious;
            // Bed branch: a countdown already due must not kill a
            // delivered creature on the first Health pass.
            subject.unconscious_since = Some(if has_bed { -4.0 } else { 0.0 });
            subject.health.as_mut().unwrap().current = 0;
            subject.hauled_by = Some(worker);
            subject.ai_state = None;
            subject.recorded_state = None;
            subject.state_started_at = old_stamp;
            subject.sleep.as_mut().unwrap().sleep_need = 3;
            world.creatures[worker.0].worker = true;
            world.creatures[worker.0].haul_work = Some(HaulWork::Rescue {
                target, spot: Some(location), phase: HaulPhase::Deliver,
            });

            if !delivery_first {
                world.tick_researcher(&kwd, target, entered_at, dt, &mut rng);
            }
            let _ = world.tick_digger(&kwd, worker, entered_at, dt, &mut rng);
            if delivery_first {
                world.tick_researcher(&kwd, target, entered_at, dt, &mut rng);
            }
            world.tick_hauling();
            let subject = &world.creatures[target.0];
            assert!(subject.hauled_by.is_none());
            assert!(world.creatures[worker.0].haul_work.is_none());
            if !has_bed {
                let expected_hp = if hz == 8 { 24 } else { 89 };
                assert_eq!(subject.condition, CreatureCondition::Mobile);
                assert!(subject.unconscious_since.is_none());
                assert!(subject.recuperating.is_none());
                assert_eq!(subject.health.unwrap().current, expected_hp);
                for _ in 0..2 {
                    world.tick_health(&kwd, 2.0, dt);
                }
                assert_eq!(world.creatures[target.0].health.unwrap().current, expected_hp);
                continue;
            }

            assert_eq!(subject.condition, CreatureCondition::Unconscious, "before Health");
            assert_eq!(subject.unconscious_since, Some(-4.0));
            assert_eq!(subject.ai_state, Some(AiState::Sleeping));
            assert!(subject.recuperating.is_some());
            assert_eq!(subject.recorded_state, delivery_first.then_some(AiState::Sleeping));
            let expected_stamp = if delivery_first { entered_at } else { old_stamp };
            let phase0 = subject.state_started_at();
            if phase0 != expected_stamp {
                wrong_timestamps.push(format!("{hz}Hz delivery_first={delivery_first} before Health: {phase0} != {expected_stamp}"));
            }

            // Sleep runs before Health: it counts rest only if the
            // target actor already published its new SLEEPING state.
            world.tick_sleep(&kwd, 2.0);
            let need = if delivery_first { 2 } else { 3 };
            assert_eq!(world.creatures[target.0].sleep().unwrap().sleep_need, need);
            if poisoned {
                world.creatures[target.0].poisoned = Some(crate::world::creatures::Poisoned {
                    ticks_left: 2, damage: 4,
                });
            }
            world.tick_health(&kwd, 2.0, dt);
            let subject = &world.creatures[target.0];
            if poisoned {
                assert_eq!(subject.condition, CreatureCondition::Mobile,
                    "poison before releasing Unconscious must consume one charge without damage");
                assert_eq!(subject.poisoned.map(|poison| poison.ticks_left), Some(1));
            }
            assert_eq!(subject.condition, CreatureCondition::Mobile, "after Health");
            assert!(subject.unconscious_since.is_none());
            assert!(subject.recuperating.is_some());
            assert_eq!(subject.health.unwrap().current, 0, "no floor wake-up or early healing");

            // Both actors have now had a normal tick after Health.
            world.advance_logic_time(dt);
            let next_tick = world.game_time();
            world.tick_researcher(&kwd, target, next_tick, dt, &mut rng);
            let phase1 = world.creatures[target.0].state_started_at();
            let expected_stamp = if delivery_first { entered_at } else { next_tick };
            if phase1 != expected_stamp {
                wrong_timestamps.push(format!("{hz}Hz delivery_first={delivery_first} after Health/AI: {phase1} != {expected_stamp}"));
            }
            eprintln!("{hz}Hz delivery_first={delivery_first} AI stamp before={:016x} after={:016x}",
                phase0.to_bits(), phase1.to_bits());
            world.tick_health(&kwd, 3.0, dt);
            world.tick_health(&kwd, 3.0, dt);
            let subject = &world.creatures[target.0];
            assert_eq!(subject.condition, CreatureCondition::Mobile);
            assert_eq!(subject.ai_state, Some(AiState::Sleeping));
            assert_eq!(subject.health.unwrap().current, if poisoned { 6 } else { 10 },
                "one recovery and, if still poisoned, one damage charge at the boundary");
            if poisoned {
                assert!(subject.poisoned.is_none());
            }
        }
        assert!(wrong_timestamps.is_empty(), "publication after bed rescue:\n{}", wrong_timestamps.join("\n"));
    }
}
