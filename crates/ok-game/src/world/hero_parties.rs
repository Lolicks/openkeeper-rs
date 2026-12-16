//! Порт `CreaturesController.spawnHeroParty`
//! (`CreaturesController.java:730-762`), задач `SEND_TO_ACTION_POINT` /
//! `WAIT` (`TaskManager.java:1139-1188`, `SendToActionPoint.java`,
//! `CreatureState.java:92-99`), а также `STEAL_GOLD` (`StealGold.java`),
//! `KILL_CREATURES` (`KillCreatures.java`) и `KILL_PLAYER`
//! (`KillPlayer.java`) из того же `assignObjectiveTask`.
//!
//! Остальные виды этой ветки Java отдельной задачи не получает
//! (`default` в `assignObjectiveTask`: «The other objectives don't give
//! the creature a task of its own»): `DESTROY_ROOMS`, `DESTROY_WALLS`,
//! `STEAL_SPELLS`, `STEAL_MAFUFACTURE_CRATES` и `JAIL_BREAK` здесь —
//! намеренные no-op оболочки (см. `hero_objective_update`).
//!
//! Партия живёт на существах: `hero_party_id` (id вещи партии, ключ
//! `PARTY_*`-условий) и задача героя — поля `WorldCreature`
//! (см. `creatures.rs`); экземпляр партии (`PartyController.getId()` в
//! Java, новый id на каждый `spawnHeroParty`) хранится в `party_id`.
//! Отдельных записей партии в мире не заводится; `WorldHeroParty`
//! (только чтение описания вещи) отражает лишь факт спавна (`created`).

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::{objective, thing_creature_flag, thing_creature_flag2, HeroParty};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::creatures::{good_creature_objective_target, SpawnKind};
use super::pay::misc_value;
use super::{
    AiState, CreatureCondition, CreatureOrder, World, WorldActionPoint, WorldCreature,
    WorldCreatureId, WorldObjectId, OBJECT_HEART_ID,
};
use crate::keeper::GOOD_PLAYER_ID;
use crate::movement::{distance_squared, position_tile};
use crate::navigation::{JavaRandom, PathFinder, Point, get_cost};

/// Прибытие в точку: тот же допуск, что `navigateToAssignedTask` без
/// рабочей позиции (`creatures.rs`: квадрат расстояния < 0.5).
const ARRIVAL_DISTANCE2: f32 = 0.5;

/// Конец пути (`isAtWalkEnd`, `CreatureController.java:1024-1033`):
/// квадрат расстояния до последней точки маршрута < 0.1² — допуск
/// прибытия steering. Гейт `WORK.update` в Java:
/// `(isStopped() || isAtWalkEnd()) && (isNear(цель) || isAt(рабочая
/// позиция))`, где `isStopped` — нет компонента `Navigation`.
const WALK_END_DISTANCE2: f32 = 0.1 * 0.1;

/// На конце пути или остановился (гейт `isAtAssignedTaskTarget`):
/// навигации нет, либо позиция в пределах допуска конца маршрута.
fn at_walk_end_or_stopped(creature: &WorldCreature, position: [f32; 2]) -> bool {
    creature.navigation().is_none()
        || creature
            .navigation()
            .and_then(|route| route.waypoints.last())
            .is_some_and(|end| distance_squared(position, *end) < WALK_END_DISTANCE2)
}

/// `executeTask` меняет цель, но не переназначает Navigation внутри WORK.update.
#[derive(Debug, Copy, Clone)]
pub(crate) enum WaypointStep {
    Mill { id: i32, tile: Point, position: [f32; 2] },
    Next { id: i32 },
}

/// Сторонние соседи, к которым `millAbout` ведёт существо на точке
/// (`SendToActionPoint.SIDE_NEIGHBOURS`): порядок берётся с случайного
/// старта, проходимые проверяются по кругу.
const SIDE_NEIGHBOURS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

/// Подзадача плана `KILL_PLAYER` (`KillPlayer.createSubTasks`).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum KillPlayerSubtask {
    /// `GoToTask`: маршрут к последней доступной точке пути либо
    /// на только что прокопанный тайл.
    GoTo(Point),
    /// `ObjectiveDigTileTask`: сплошной тайл преграды на пути.
    Dig(Point),
}

/// Результат скана `KillPlayer.createSubTasks` по одному Сердцу.
#[derive(Debug)]
enum KillPlayerPlan {
    /// Очередь пуста, путь до Сердца целиком доступен — герой идёт
    /// к Сердцу и бьёт его (установленное поведение порта, H3).
    FightHeart,
    /// Очередь подзадач до первой непроходимой преграды.
    Subtasks(Vec<KillPlayerSubtask>),
    /// Задачи нет (`getCurrentTask() == null`): пути нет вообще либо
    /// план оборвался на первой же преграде (шаг 1, `i != 1` не даёт
    /// даже `GoToTask`).
    NoTask,
}

/// Центр тайла в плоскостных координатах существа.
fn tile_center(tile: Point) -> [f32; 2] {
    [f32::from(tile.0), f32::from(tile.1)]
}

/// Квадрат евклидова расстояния между тайлами (`Point.distance` в Java —
/// тайловые координаты, не float-позиция существа; аудит L23).
fn tile_distance2(a: Point, b: Point) -> i64 {
    let dx = i64::from(a.0) - i64::from(b.0);
    let dy = i64::from(a.1) - i64::from(b.1);
    dx * dx + dy * dy
}

/// Sentinel фазы побега `STEAL_GOLD` в `hero_objective_target`: кража
/// совершена, игрок-цель больше не нужен (Java `StolenGold`-метка,
/// `StealGold.java:80-87,170`). Тайл выхода (`StolenGold.exit`) хранится
/// на существе (`stolen_gold_exit`) и фиксируется при назначении задачи
/// кражи — координаты вора, как `getExit` в конструкторе `StealGold`;
/// повторный побег ведёт в ту же точку (см. `hero_escape_gold`).
const STEAL_GOLD_ESCAPE_TARGET: i32 = -1;

/// Геройский портал — только в тестах модуля
/// (`creature_spawn.rs` держит свою копию для боевого кода).
#[cfg(test)]
const HERO_PORTAL_ROOM_ID: u8 = 25;
/// Комната Сердца Подземелья (`Room.DUNGEON_HEART` по id каталога).
const HEART_ROOM_ID: u8 = 5;

impl World {
    /// Порт `CreaturesController.spawnHeroParty(partyId, NONE, position)`:
    /// спавн партии из вещи KWD в позициях её членов.
    #[cfg(test)]
    pub(super) fn spawn_hero_party(
        &mut self,
        kwd: &KwdFile,
        party_thing: &HeroParty,
    ) -> Vec<WorldCreatureId> {
        self.spawn_hero_party_at(kwd, party_thing, None)
    }

    /// `spawnHeroParty` с явной позицией спавна (центр action point из
    /// `CREATE_HERO_PARTY`, `TriggerControl.java:279-286` +
    /// `WorldUtils.ActionPointToVector2f`): Java спавнит всех в ней.
    /// Без явной позиции каждый член спавнится в своей позиции из KWD.
    ///
    /// Видимость `pub(crate)`, а не `pub(super)`: `triggers_logic`
    /// подключается в корне крейта (`lib.rs`, `#[path]`), и `pub(super)`-
    /// метод из этого модуля ему недоступен, как и у `spawn_creature`.
    ///
    /// Скорость партии — самого медленного члена (`Mobile.maxSpeed`,
    /// `CreaturesController.java:744-752`); лидер — первый с флагом
    /// `LEADER` (`PartyController.addMemberInstance`).
    pub(crate) fn spawn_hero_party_at(
        &mut self,
        kwd: &KwdFile,
        party_thing: &HeroParty,
        position: Option<[f32; 2]>,
    ) -> Vec<WorldCreatureId> {
        let leader_index = party_thing
            .hero_party_members
            .iter()
            .position(|member| member.base.flags & thing_creature_flag::LEADER != 0);
        // M14: Java выделяет новый id экземпляра партии на каждый вызов
        // `spawnHeroParty` (`PartyController.create`, глобальный
        // `AtomicLong` от 1; повторный спавн того же id вещи — новый
        // контроллер, старый «больше не управляется»). Поля-счётчика в
        // `World`/`WorldHeroParty` нет (world.rs — только чтение), а
        // существа никогда не вынимаются из `creatures`, поэтому
        // следующий экземпляр — max существующих `party_id` + 1
        // (первый спавн — 1, как счётчик Java). `hero_party_id` при
        // этом остаётся id вещи: по нему `PARTY_*`-условия находят
        // партию (`getParty(partyId)` — текущий контроллер по id вещи).
        let party_instance_id = self
            .creatures
            .iter()
            .filter_map(|creature| creature.party_id)
            .max()
            .map_or(1, |max| max + 1);
        // Для `startDying` (L16): такты в секунду и полная длительность
        // умирания; считаются до цикла (метод берёт `self` целиком).
        let dying_ticks_per_second = f64::from(self.logic_ticks_per_second().max(1));
        let dying_duration = misc_value(kwd, MiscType::CreatureDyingStateDurationSeconds);
        let mut spawned = Vec::new();
        for (index, member) in party_thing.hero_party_members.iter().enumerate() {
            let position = position.unwrap_or([member.base.pos_x as f32, member.base.pos_y as f32]);
            // `spawnCreature(GoodCreature)` — `PLACE` (без `ACT_AS_DROPPED`
            // метку ставит пост-спавн ниже); входом через портал партия
            // не появляется.
            let Some(id) = self.spawn_creature(
                kwd,
                member.base.creature_id,
                GOOD_PLAYER_ID as u8,
                position,
                member.base.level,
                SpawnKind::Place,
            ) else {
                continue;
            };
            // L16: `spawnCreature(GoodCreature)` в Java строит существо
            // из полей вещи (`loadCreature` + `startDying`); внутренний
            // `spawn_creature` создаёт здорового без золота/триггера,
            // поэтому поля вещи переносятся пост-спавном здесь.
            let starts_dying = member.base.flags & thing_creature_flag::START_AS_DYING != 0;
            let now = self.game_time;
            let creature = &mut self.creatures[id.0];
            creature.hero_party_id = i32::from(party_thing.id);
            creature.hero_objective_kind = member.objective;
            creature.hero_objective_target = good_creature_objective_target(member);
            // `Party(partyController.getId())`: экземпляр этого спавна.
            creature.party_id = Some(party_instance_id);
            // `addMemberInstance` хранит член по вещи в `SequencedMap` —
            // порядок обхода членов = порядок вставки (`members`).
            creature.hero_party_member_index = index as u8;
            // `checkPartyLeader`: преемник — только член с флагом вещи
            // `FOLLOWER` (`PartyController.java:163`).
            creature.hero_follower = member.base.flags & thing_creature_flag::FOLLOWER != 0;
            creature.is_leader = leader_index == Some(index);
            // `spawnCreature(GoodCreature)`: без `WILL_FIGHT` — `Peaceful`.
            creature.peaceful = member.base.flags & thing_creature_flag::WILL_FIGHT == 0;
            creature.return_to_hero_lair =
                member.base.flags & thing_creature_flag::RETURN_TO_HERO_LAIR != 0;
            // `initialHealth`: процент от максимума уровня
            // (`maximum * pct / 100`, как загрузка в `creatures.rs`).
            if let Some(health) = &mut creature.health {
                health.current = health.maximum * member.base.initial_health / 100;
            }
            // `goldHeld`: процент от `maxGold` существа
            // (`(int) (percent * 0.01 * maxGold)` с округлением вниз).
            creature.gold = (i32::from(member.base.gold_held) * creature.max_gold / 100)
                .min(creature.max_gold);
            // `triggerId` вещи (0 — триггера нет).
            creature.trigger_id = (member.base.trigger_id != 0).then_some(member.base.trigger_id);
            // `DIES_INSTANTLY` из `flags2` вещи (к `21|28|29` из
            // `push_creature` — `|=` сохраняет и их).
            creature.dies_instantly |=
                member.flags2 & thing_creature_flag2::DIES_INSTANTLY != 0;
            // `ACT_AS_DROPPED` без `START_AS_DYING` — `SpawnType.DROP`
            // (`KeeperAiDropped`); `PLACE` метку не ставит.
            let spawned_dropped =
                !starts_dying && member.base.flags & thing_creature_flag::ACT_AS_DROPPED != 0;
            creature.ai_dropped_at = spawned_dropped.then_some(now);
            // `startDying` (`CreaturesController.java:280-304`): здоровье
            // становится оставшимися тактами умирания (`min(health,
            // max/6)`); `diesInstantly` или ноль — мёртвое тело без
            // здоровья/настроения/чутья, иначе `Unconscious`, у которого
            // остаток до смерти равен полному сроку минус уже
            // «потраченные» такты (`unconscious_since` сдвинут назад).
            if starts_dying {
                if let Some(health) = &mut creature.health {
                    health.current = health.current.min(health.maximum / 6);
                }
                let remaining = creature.health.map_or(0, |health| health.current);
                if creature.dies_instantly || remaining <= 0 {
                    creature.health = None;
                    creature.condition = CreatureCondition::Dead;
                    creature.dead_body_since = Some(now);
                    creature.mood = None;
                    creature.senses = None;
                    creature.unconscious_since = None;
                } else {
                    creature.condition = CreatureCondition::Unconscious;
                    creature.unconscious_since =
                        Some(now + f64::from(remaining) / dying_ticks_per_second - dying_duration);
                }
            }
            spawned.push(id);
            if spawned_dropped {
                // `SpawnType.DROP`: чужая Тюрьма/Пыточная по месту спавна
                // (`getCreatureStateByMapLocation`).
                self.apply_creature_drop_state(kwd, id);
            }
        }
        if let Some(slowest) = spawned
            .iter()
            .map(|id| self.creatures[id.0].base_speed)
            .reduce(f32::min)
        {
            for id in &spawned {
                self.creatures[id.0].base_speed = slowest;
            }
        }
        if let Some(party) = self
            .hero_parties
            .iter_mut()
            .find(|party| party.party_id == party_thing.id)
        {
            party.created = true;
        }
        spawned
    }

    /// Минимальный исполнитель геройских задач — ровно ветки
    /// `assignObjectiveTask` Java (`TaskManager.java:1139-1188`):
    /// `SEND_TO_ACTION_POINT`, `STEAL_GOLD`, `KILL_CREATURES` и
    /// `KILL_PLAYER` (с подзадачами копания — `createSubTasks`,
    /// см. `hero_attack_player_heart`). Остальные виды (`DESTROY_ROOMS`,
    /// `DESTROY_WALLS`, `STEAL_SPELLS`, `STEAL_MAFUFACTURE_CRATES`,
    /// `JAIL_BREAK`, `WAIT`, `NONE`) отдельной задачи в Java не
    /// получают (`default`: «The other objectives don't give the
    /// creature a task of its own») — существо идёт обычным автоматом,
    /// здесь они намеренно no-op (аудит H8: прежние Rust-исполнители
    /// этих видов были изобретены портом и удалены).
    ///
    /// Метод вызывается из `tick_researcher` до автомата каждый такт
    /// (поэтому здесь — гейты жизненного цикла, аудит M9/H7):
    /// сначала преемственность лидера партии
    /// (`check_parties_for_leader_succession`), затем ведомые партии
    /// (`hero_party_id != 0 && !is_leader`) задачу не исполняют — ими
    /// ведёт состояние `FOLLOW` (другая ветка); затем завершающие
    /// действия и приказы навигации отдаются только в состояниях
    /// `Idle`/`Work` (или до первой записи состояния): в
    /// `Fight`/`Flee`/`BackOff`/`MeleeAttack`/`CastSpell` боевой
    /// автомат ведёт существо сам. Повторы на такт при недоступной
    /// цели остаются (Java пересоздаёт задачу при следующем поиске
    /// работы, а не каждый такт — это лучшая доступная здесь мера).
    pub(super) fn hero_objective_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        self.check_parties_for_leader_succession();
        let creature = &self.creatures[id.0];
        if creature.hero_party_id != 0 && !creature.is_leader {
            // Ведомый: независимого преследования цели нет (`FOLLOW`).
            return;
        }
        if !matches!(
            creature.recorded_state,
            None | Some(AiState::Idle) | Some(AiState::Work)
        ) {
            // M9: бой/бегство/отход/замах/каст ведёт боевой автомат;
            // приказы навигации и завершения здесь не отдаём.
            return;
        }
        match self.creatures[id.0].hero_objective_kind {
            objective::SEND_TO_ACTION_POINT => self.hero_send_to_action_point(kwd, id, time),
            objective::STEAL_GOLD => self.hero_steal_gold(kwd, id, time),
            objective::KILL_CREATURES => self.hero_kill_creatures(kwd, id, time),
            objective::KILL_PLAYER => self.hero_kill_player(kwd, id, time),
            objective::DESTROY_ROOMS => self.hero_destroy_rooms(),
            objective::DESTROY_WALLS => self.hero_destroy_walls(),
            objective::STEAL_SPELLS => self.hero_steal_spells(),
            objective::STEAL_MAFUFACTURE_CRATES => self.hero_steal_manufacture_crates(),
            objective::JAIL_BREAK => self.hero_jail_break(),
            _ => {}
        }
    }

    /// Преемственность лидера партии (`PartyController.checkPartyLeader`,
    /// `PartyController.java:152-168`): лидер недееспособен (или удалён из
    /// мира) — первый в порядке членов партии (`SequencedMap`, порядок
    /// вставки вещи) стоящий ведомый с флагом вещи `FOLLOWER` берёт его
    /// задачу (вид и цель) и флаг лидера; прежний лидер флаг теряет. Без
    /// такого ведомого партия остаётся без лидера, как в Java.
    ///
    /// Группа — экземпляр партии (`party_id`, M14), не id вещи; порядок
    /// членов и флаг `FOLLOWER` хранит существо с момента спавна
    /// (`hero_party_member_index`, `hero_follower`).
    pub(super) fn check_parties_for_leader_succession(&mut self) {
        // (экземпляр партии, лидер, его вид задачи, его цель)
        let mut fallen_leaders: Vec<(u32, WorldCreatureId, u8, i32)> = Vec::new();
        for (index, creature) in self.creatures.iter().enumerate() {
            if creature.is_leader && creature.is_incapacitated() {
                if let Some(party) = creature.party_id {
                    fallen_leaders.push((
                        party,
                        WorldCreatureId(index),
                        creature.hero_objective_kind,
                        creature.hero_objective_target,
                    ));
                }
            }
        }
        for (party, leader, kind, target) in fallen_leaders {
            // Первый в порядке членов партии стоящий ведомый с
            // `FOLLOWER` (`checkPartyLeader`: обход `members.entrySet()`).
            let Some(candidate) = self
                .creatures
                .iter()
                .enumerate()
                .filter(|(_, creature)| {
                    creature.party_id == Some(party)
                        && !creature.is_leader
                        && !creature.is_incapacitated()
                        && creature.hero_follower
                })
                .min_by_key(|(_, creature)| creature.hero_party_member_index)
                .map(|(index, _)| WorldCreatureId(index))
            else {
                continue;
            };
            // Swap duties: задача — кандидату, лидерство — кандидату.
            let candidate_creature = &mut self.creatures[candidate.0];
            candidate_creature.hero_objective_kind = kind;
            candidate_creature.hero_objective_target = target;
            candidate_creature.is_leader = true;
            self.creatures[leader.0].is_leader = false;
        }
    }

    /// `SEND_TO_ACTION_POINT` (`SendToActionPoint.java`): герой идёт в
    /// случайный достижимый тайл action point (`hero_action_point_destination`),
    /// по прибытии стоит `waitDelay` тактов (`waitDelay/ticksPerSecond`
    /// секунд), затем целью становится `nextWaypointId` — цепочка точек
    /// (`executeTask`: «Past the last waypoint (0) there is no action
    /// point left to go to»). Вид задачи остаётся
    /// `SEND_TO_ACTION_POINT` до конца цепочки; в фазе ожидания цель
    /// закодирована отрицательной (`-ap_id`), начало ожидания —
    /// `state_started_at` (Java держит это в самой задаче; отдельного
    /// поля существа в порте нет). `nextWaypointId == 0` — конец
    /// цепочки: задача завершается `WAIT`.
    ///
    /// Во время ожидания герой не стоит: `executeTask` при
    /// `executionDuration < waitDelay/tps` зовёт `millAbout` — шаг к
    /// случайному стороннему соседу текущего пятна (см.
    /// `hero_mill_about`); `executionDuration` в Java — время с первого
    /// исполнения задачи на рабочей позиции, здесь та же роль у
    /// `state_started_at` (штамп прибытия на рабочую позицию точки;
    /// автомат дополнительно пишет его при смене состояния, но герой
    /// в `Work` состояние не меняет). Пока герой идёт к mill-пятну,
    /// навигация есть и `executeTask` не зовётся — как в Java.
    fn hero_send_to_action_point(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let creature = &self.creatures[id.0];
        let target = creature.hero_objective_target;
        if target == 0 {
            // Дальше идти некуда (`assignObjectiveTask`: задачи нет).
            return;
        }
        let waiting = target < 0;
        let ap_id = if waiting { -target } else { target };
        let Some(ap) = self
            .action_points
            .iter()
            .find(|ap| i32::from(ap.id) == ap_id)
            .cloned()
        else {
            // `TaskManager`: точки нет — задачи нет (Java пишет ошибку).
            return;
        };
        let wait_seconds = f64::from(ap.wait_delay)
            / f64::from(self.logic_ticks_per_second().max(1));
        let pending = self.creatures[id.0].waypoint_step.take();
        let creature = &self.creatures[id.0];
        if let Some(WaypointStep::Next { id: old }) = pending {
            if old == target {
                // На следующем такте WORK видит невалидную задачу и заново
                // входит в состояние с новой точкой, даже если ещё тормозит.
                let next = i32::from(ap.next_waypoint_id);
                self.creatures[id.0].hero_objective_target = next;
                if next == 0 {
                    self.creatures[id.0].hero_objective_kind = objective::WAIT;
                } else if let Some(ap) = self.action_points.iter().find(|p| i32::from(p.id) == next) {
                    let destination = self.hero_action_point_destination(kwd, id, ap);
                    self.navigate_creature_to_work(kwd, id, tile_center(destination), None, None, time);
                }
                return;
            }
        }
        if waiting {
            if let Some(WaypointStep::Mill { id: old, tile, position }) = pending {
                if old == target {
                    // До остановки остаётся навигация к старой точке. Место
                    // уже выбрано — не перемешиваем соседей повторно.
                    if creature.navigation().is_some() {
                        self.creatures[id.0].waypoint_step = pending;
                    } else {
                        self.navigate_creature_to_work(kwd, id, tile_center(tile), Some(position), None, time);
                    }
                    return;
                }
            }
            if !at_walk_end_or_stopped(creature, creature.pose.position) {
                return;
            }
            if time - creature.state_started_at < wait_seconds {
                self.hero_mill_about(kwd, id, time);
                return;
            }
        } else {
            let destination = self.hero_action_point_destination(kwd, id, &ap);
            if !at_walk_end_or_stopped(creature, creature.pose.position) {
                return;
            }
            if distance_squared(creature.pose.position, tile_center(destination)) >= ARRIVAL_DISTANCE2 {
                if creature.navigation().is_none() {
                    self.navigate_creature_to_work(kwd, id, tile_center(destination), None, None, time);
                }
                return;
            }
            // TaskComponent.taskStarted включается при isAtWalkEnd, а не
            // после полного снятия Navigation в MovementSystem.
            if wait_seconds > 0.0 {
                self.hero_arrive_action_point(id, ap_id, ap.next_waypoint_id, wait_seconds, time);
                self.hero_mill_about(kwd, id, time);
                return;
            }
        }
        if self.creatures[id.0].navigation().is_some() {
            self.creatures[id.0].waypoint_step = Some(WaypointStep::Next { id: target });
        } else {
            self.hero_arrive_action_point(id, ap_id, ap.next_waypoint_id, 0.0, time);
        }
    }

    /// Прибытие в точку действия; при нулевом `waitDelay` цепочка
    /// продвигается в тот же такт (Java: `executionDuration <
    /// waitDelay/tps` ложно сразу), иначе фаза ожидания с отрицательной
    /// целью и штампом `state_started_at`. Навигация НЕ снимается: в
    /// Java `executeTask` её не трогает — steering доходит до конца
    /// пути сам и `MovementSystem` снимает компонент тогда.
    fn hero_arrive_action_point(
        &mut self,
        id: WorldCreatureId,
        ap_id: i32,
        next_waypoint_id: u8,
        wait_seconds: f64,
        time: f64,
    ) {
        let creature = &mut self.creatures[id.0];
        if wait_seconds <= 0.0 {
            creature.hero_objective_target = i32::from(next_waypoint_id);
            if next_waypoint_id == 0 {
                creature.hero_objective_kind = objective::WAIT;
            }
        } else {
            creature.hero_objective_target = -ap_id;
            creature.state_started_at = time;
        }
    }

    /// `millAbout` (`SendToActionPoint.java:140-153`): герой на рабочей
    /// позиции шагает к одному из четырёх сторонних соседей текущего
    /// пятна — кандидаты пробуются по кругу со случайного старта
    /// (`Utils.getRandom().nextInt(4)`), берётся первый существующий,
    /// не сплошной и достижимый от пятна; встаёт в одну из девяти
    /// точек тайла: смещения `(nextInt(3)-1)/3` по обеим осям от угла
    /// тайла. Случайность — `fast_math` мира (в Java общий
    /// `Utils.getRandom()`): порядок бросков сохранён — старт, затем
    /// два смещения принятого соседа. Если соседа нет — герой
    /// остаётся на месте (Java так же; следующий такт пробует снова).
    fn hero_mill_about(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let creature = &self.creatures[id.0];
        let Some(spot) = position_tile(creature.pose.position) else {
            return;
        };
        let start = self.fast_math.next_int(4) as usize;
        let neighbour = {
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            (0..SIDE_NEIGHBOURS.len()).find_map(|i| {
                let (dx, dy) = SIDE_NEIGHBOURS[(start + i) % SIDE_NEIGHBOURS.len()];
                let x = i32::from(spot.0) + dx;
                let y = i32::from(spot.1) + dy;
                let Ok(x) = u16::try_from(x) else {
                    return None;
                };
                let Ok(y) = u16::try_from(y) else {
                    return None;
                };
                let neighbour = (x, y);
                let solid = self
                    .tile(x, y)
                    .and_then(|tile| self.terrain(kwd, tile))
                    .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID));
                (self.tile(x, y).is_some() && !solid && pathfinder.is_reachable(spot, neighbour))
                    .then_some(neighbour)
            })
        };
        let Some(neighbour) = neighbour else {
            return;
        };
        let offset = |rng: &mut JavaRandom| (rng.next_int(3) as i32 - 1) as f32 / 3.0;
        let spot_position = [
            f32::from(neighbour.0) + offset(&mut self.fast_math),
            f32::from(neighbour.1) + offset(&mut self.fast_math),
        ];
        if self.creatures[id.0].navigation().is_some() {
            let target = self.creatures[id.0].hero_objective_target;
            self.creatures[id.0].waypoint_step = Some(WaypointStep::Mill {
                id: target, tile: neighbour, position: spot_position,
            });
        } else {
            self.navigate_creature_to_work(kwd, id, tile_center(neighbour), Some(spot_position), None, time);
        }
    }

    /// Место назначения `SendToActionPoint`: тайлы точки перемешаны,
    /// сплошные пропускаются (кроме тайла самого героя), берётся первый
    /// достижимый; если ни одного — центр области (`getDestination`).
    ///
    /// Отклонение: у вызова нет RNG (сигнатура `hero_objective_update`
    /// без него — вызывающий в `research_work.rs`), поэтому перемешивание
    /// детерминировано `JavaRandom` от (существо, точка) и стабильно
    /// между тактами; выбор первого достижимого совпадает с Java.
    fn hero_action_point_destination(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        ap: &WorldActionPoint,
    ) -> Point {
        let creature = &self.creatures[id.0];
        let start = position_tile(creature.pose.position);
        let mut tiles: Vec<Point> = Vec::new();
        for y in ap.start_y..=ap.end_y {
            for x in ap.start_x..=ap.end_x {
                if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                    tiles.push((x, y));
                }
            }
        }
        let mut rng = JavaRandom::new(id.0 as i64 * 31 + i64::from(ap.id));
        for i in (1..tiles.len()).rev() {
            let j = rng.next_int((i + 1) as u32) as usize;
            tiles.swap(i, j);
        }
        if let Some(start) = start {
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            for &tile in &tiles {
                let solid = self
                    .tile(tile.0, tile.1)
                    .and_then(|tile| self.terrain(kwd, tile))
                    .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID));
                if tile != start && solid {
                    continue;
                }
                if pathfinder.is_reachable(start, tile) {
                    return tile;
                }
            }
        }
        // Запасной вариант Java: центр области (даже сплошной).
        (
            u16::try_from((ap.start_x + ap.end_x) / 2).unwrap_or(0),
            u16::try_from((ap.start_y + ap.end_y) / 2).unwrap_or(0),
        )
    }

    /// `STEAL_GOLD` (`StealGold.java`, назначение — `TaskManager.java:1170-1172`):
    /// вор идёт к ближайшей достижимой куче золота Сокровищниц игрока-цели
    /// (`hero_objective_target`; золото Сердца не трогается), на месте
    /// забирает золото и бежит к выходу с меткой `StolenGold`
    /// (`StealGold.executeTask`: всё унесённое снимается с вора, и
    /// `TaskManager.removeEscapedThieves` удаляет его из уровня).
    ///
    /// Фаза побега кодируется sentinel'ом цели (`STEAL_GOLD_ESCAPE_TARGET`):
    /// после кражи цель-игрок больше не нужна, как в Java
    /// (`hasStolenGold || target == ...` в `isValid`).
    ///
    /// Точка выхода (`StolenGold.exit`) фиксируется при назначении задачи:
    /// без метки кражи это координаты вора на момент создания задачи
    /// (`getExit` в конструкторе `StealGold`); в момент кражи она пишется
    /// в метку (`StealGold.java:170`) и больше не меняется — повторный
    /// побег (в загруженной игре тоже) ведёт в ту же точку. Если красть
    /// нечего или цель — сам вор, задача не назначается, как
    /// `getCurrentTask() == null` в Java, и герой попробует снова позже.
    fn hero_steal_gold(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let (owner, target_raw, position) = {
            let creature = &self.creatures[id.0];
            (
                creature.owner_id,
                creature.hero_objective_target,
                creature.pose.position,
            )
        };
        if target_raw == STEAL_GOLD_ESCAPE_TARGET {
            // Уже с золотом: бежит к выходу (`StealGold.getExit`).
            self.hero_escape_gold(kwd, id, time);
            return;
        }
        let Ok(target) = u8::try_from(target_raw) else {
            return;
        };
        if target == owner {
            // `StealGold.createStealTask`: цель — сам вор, красть нечего.
            return;
        }

        // `StealGold.getGoldTiles`: тайлы с кучами золота Сокровищниц цели,
        // кроме Сердца Подземелья.
        let mut gold_tiles: Vec<Point> = Vec::new();
        for (room_index, treasury) in self.treasuries() {
            let Some(room) = self.rooms.get(room_index as usize) else {
                continue;
            };
            if room.owner_id != target || self.is_dungeon_heart_room(kwd, room_index) {
                continue;
            }
            gold_tiles.extend(
                treasury
                    .piles()
                    .filter(|&(_, amount)| amount > 0)
                    .map(|(tile, _)| tile),
            );
        }
        if gold_tiles.is_empty() {
            // `StealGold`: нет золота в досягаемости — задачи нет.
            return;
        }
        // L23: порядок — по тайловому расстоянию (`Point.distance`)
        // от тайла вора, не от float-позиции.
        let Some(hero_tile) = position_tile(position) else {
            return;
        };
        gold_tiles.sort_by_key(|&tile| tile_distance2(hero_tile, tile));

        // `StealGold.findGoldTile`: ближайшая куча, до которой есть путь.
        // Прибытие засчитывается только на выбранной куче (L23: без
        // «любой кучи в радиусе»).
        let chosen = {
            let creature = &self.creatures[id.0];
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            gold_tiles
                .iter()
                .copied()
                .find(|&tile| pathfinder.is_reachable(hero_tile, tile))
        };
        let Some(tile) = chosen else {
            return;
        };
        // Конструктор `StealGold` (`getExit`): без метки кражи выход —
        // тайл вора на момент назначения задачи; точка фиксируется на
        // всё время задачи и метки `StolenGold` после кражи
        // (`StealGold.java:170` пишет в метку `getTaskLocation()`).
        let creature = &mut self.creatures[id.0];
        if creature.stolen_gold_exit.is_none() {
            creature.stolen_gold_exit = Some(hero_tile);
        }
        if distance_squared(position, tile_center(tile)) < ARRIVAL_DISTANCE2 {
            self.hero_steal_gold_at(id, target, tile);
            return;
        }
        if self.creatures[id.0].navigation().is_some() {
            // Уже идёт к выбранной куче: маршрут не строим заново.
            return;
        }
        if self.hero_go_to_tile(kwd, id, tile, None, time) {
            self.hero_steal_gold_at(id, target, tile);
        }
    }

    /// Фаза побега вора с золотом: к фиксированной точке выхода
    /// (`StolenGold.exit`, `StealGold.getExit` — вор бежит «обратно туда,
    /// откуда пришёл»); по прибытии всё золото снимается с вора и он
    /// удаляется из уровня, как `StealGold.executeTask` +
    /// `removeEscapedThieves`. Золото обнуляется до удаления, иначе
    /// `remove_creature` выбросил бы его кучами.
    fn hero_escape_gold(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        // Точка выхода записана при назначении задачи кражи и не меняется:
        // повторный побег (и в загруженной игре — метка `StolenGold`
        // восстанавливается с тем же `exit`) ведёт в ту же точку.
        let Some(exit) = self.creatures[id.0].stolen_gold_exit else {
            // Инвариант: фаза побега наступает только после кражи, а кража
            // всегда фиксирует точку. Без точки вор ждёт следующей проверки.
            return;
        };
        let position = self.creatures[id.0].pose.position;
        let arrived = distance_squared(position, tile_center(exit)) < ARRIVAL_DISTANCE2
            || (self.creatures[id.0].navigation().is_none()
                && self.hero_go_to_tile(kwd, id, exit, None, time));
        if arrived {
            self.creatures[id.0].gold = 0;
            self.remove_creature(kwd, id);
        }
    }

    /// `StealGold.steal`: вор просит всё, что может унести
    /// (`maxGold - gold`), хранитель теряет всё взятое, а вор удерживает
    /// только половину (`taken / 2`) и получает метку побега (здесь —
    /// sentinel цели; вид задачи остаётся `STEAL_GOLD`).
    fn hero_steal_gold_at(&mut self, id: WorldCreatureId, target: u8, tile: Point) {
        let creature = &self.creatures[id.0];
        let wanted = (creature.max_gold - creature.gold).max(0);
        // `substract_gold_at` (`pub(super)`, `treasury.rs`): золото из
        // Сокровищницы игрока на тайле; возвращает, что взять не удалось.
        let taken = if wanted > 0 {
            (wanted - self.substract_gold_at(wanted, target, tile)).max(0)
        } else {
            0
        };
        let creature = &mut self.creatures[id.0];
        creature.gold += taken / 2;
        if creature.max_gold > 0 {
            creature.gold = creature.gold.min(creature.max_gold);
        }
        creature.stop_navigation();
        creature.hero_objective_target = STEAL_GOLD_ESCAPE_TARGET;
    }

    /// Сердце Подземелья на месте комнаты (`treasury.rs`: приватный
    /// `is_dungeon_heart` — та же проверка по виду комнаты из каталога).
    fn is_dungeon_heart_room(&self, kwd: &KwdFile, room_index: u32) -> bool {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return false;
        };
        kwd.rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .is_some_and(|def| def.tile_construction == TileConstruction::FiveByFiveRotated)
    }

    /// `KILL_CREATURES` (`KillCreatures.java`, назначение —
    /// `TaskManager.java:1165-1168`): герой преследует ближайшего
    /// достижимого живого существа игрока-цели (`hero_objective_target`;
    /// список Java собирает `TaskManager.getCreatures(targetPlayerId)`).
    /// Этот такт только выбирает цель — бой ведёт `fight_update` через
    /// `attack_target` + `AiState::Fight`; новая добыча выбирается, когда
    /// прежняя мертва/недееспособна/ушла.
    ///
    /// Когда добычи не осталось, задача проваливается в логику Сердца
    /// (`KillCreatures.create`: пустой список существ → `KillPlayer`,
    /// если Сердце есть) — не в вечный `WAIT`. Порядок кандидатов —
    /// по тайловому расстоянию (`Point.distance` от тайла героя, L23).
    fn hero_kill_creatures(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let (owner, target_raw, position, current) = {
            let creature = &self.creatures[id.0];
            (
                creature.owner_id,
                creature.hero_objective_target,
                creature.pose.position,
                creature.attack_target,
            )
        };
        let Some(target) = u8::try_from(target_raw).ok().filter(|&target| target != owner) else {
            // Игрока-цели нет: преследовать некого.
            let creature = &mut self.creatures[id.0];
            creature.attack_target = None;
            creature.stop_navigation();
            creature.hero_objective_kind = objective::WAIT;
            return;
        };

        // Цель ещё годна — не вмешиваемся: состояние боя (FIGHT/FLEE/
        // BACK_OFF/MELEE_ATTACK) ведёт боевой автомат.
        if current.is_some_and(|prey| self.is_kill_prey(id, prey, target)) {
            return;
        }

        let mut candidates: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter_map(|(index, _)| {
                let candidate = WorldCreatureId(index);
                (candidate != id && self.is_kill_prey(id, candidate, target)).then_some(candidate)
            })
            .collect();
        // L23: `findPrey` сортирует по `Point.distance` от координат
        // героя (тайлы), не по float-позициям.
        if let Some(hero_tile) = position_tile(position) {
            candidates.sort_by_key(|&candidate| {
                position_tile(self.creatures[candidate.0].pose.position)
                    .map_or(i64::MAX, |tile| tile_distance2(hero_tile, tile))
            });
        }

        // `KillCreatures.findPrey`: ближайшая добыча, до которой есть путь.
        let prey = position_tile(position).and_then(|hero_tile| {
            let creature = &self.creatures[id.0];
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            candidates.iter().copied().find(|&candidate| {
                position_tile(self.creatures[candidate.0].pose.position)
                    .is_some_and(|tile| pathfinder.is_reachable(hero_tile, tile))
            })
        });

        match prey {
            Some(prey) => {
                let creature = &mut self.creatures[id.0];
                creature.attack_target = Some(prey);
                creature.heart_attack_target = None;
                // Прямую установку поля, как в боевой паре `battles.rs`:
                // `change_state` здесь недоступен (нет def/rng).
                creature.ai_state = Some(AiState::Fight);
            }
            None => {
                // Добычи нет: `KillCreatures.create` ставит целью Сердце.
                self.hero_attack_player_heart(kwd, id, time);
            }
        }
    }

    /// Добыча `KILL_CREATURES`: живое существо игрока-цели —
    /// `!isRemoved && !isIncapacitated` (`KillCreatures.isAlive`, H5).
    /// Невидимость и бегство отсевом не являются (их пересматривает
    /// боевой автомат при встрече, как в Java).
    fn is_kill_prey(&self, id: WorldCreatureId, prey: WorldCreatureId, target: u8) -> bool {
        let Some(prey_creature) = self.creatures.get(prey.0) else {
            return false;
        };
        prey != id
            && prey_creature.owner_id == target
            && !prey_creature.removed
            && !prey_creature.is_incapacitated()
    }

    /// Игрок-цель задачи героя (`hero_objective_target`): свой id,
    /// `0` и не влезающее в `u8` значение целью не считаются.
    /// Возвращает пару (владелец героя, игрок-цель).
    fn hero_enemy_player(&self, id: WorldCreatureId) -> Option<(u8, u8)> {
        let creature = &self.creatures[id.0];
        let target = u8::try_from(creature.hero_objective_target)
            .ok()
            .filter(|&target| target != 0 && target != creature.owner_id)?;
        Some((creature.owner_id, target))
    }

    /// Маршрут к центру тайла; `true` — герой на месте (`AtWorkPosition`
    /// у `navigate_creature_to_work` без рабочей позиции).
    fn hero_go_to_tile(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        tile: Point,
        face: Option<Point>,
        time: f64,
    ) -> bool {
        self.navigate_creature_to_work(kwd, id, tile_center(tile), None, face, time)
            == CreatureOrder::AtWorkPosition
    }

    /// `DESTROY_ROOMS`: в Java отдельной задачи нет (`default` в
    /// `assignObjectiveTask`) — существо идёт обычным автоматом.
    /// Намеренный no-op (H8): прежний Rust-исполнитель (ход к комнате
    /// и `applyClaimTile` каждый такт) изобретён портом и удалён;
    /// Java — истина.
    fn hero_destroy_rooms(&mut self) {}

    /// `DESTROY_WALLS`: в Java отдельной задачи нет (`default`).
    /// Намеренный no-op (H8), см. `hero_destroy_rooms`. Копание стен
    /// существует только как подзадача `KillPlayer` на пути к Сердцу
    /// (`ObjectiveDigTileTask`, рабочие) — она в
    /// `hero_attack_player_heart`.
    fn hero_destroy_walls(&mut self) {}

    /// `STEAL_SPELLS`: в Java отдельной задачи нет (`default`).
    /// Намеренный no-op (H8), см. `hero_destroy_rooms`.
    fn hero_steal_spells(&mut self) {}

    /// `STEAL_MAFUFACTURE_CRATES` (в Java пишется именно так):
    /// отдельной задачи нет (`default`). Намеренный no-op (H8),
    /// см. `hero_destroy_rooms`.
    fn hero_steal_manufacture_crates(&mut self) {}

    /// `JAIL_BREAK`: в Java отдельной задачи нет (`default`).
    /// Намеренный no-op (H8), см. `hero_destroy_rooms`.
    fn hero_jail_break(&mut self) {}

    /// Живое Сердце игрока-цели как цель `KILL_PLAYER`:
    /// объект `OBJECT_HEART_ID` этого владельца со здоровьем.
    fn hero_heart_target(&self, target: u8, heart: WorldObjectId) -> bool {
        self.object(heart).is_some_and(|object| {
            object.object_id == OBJECT_HEART_ID
                && object.owner_id == target
                && object.health.is_some_and(|health| health.current > 0)
        })
    }

    /// `KILL_PLAYER` (`KillPlayer.java`, назначение —
    /// `TaskManager.java:1157-1163`): герой идёт на Сердце игрока-цели.
    /// Выбор цели и путь — `hero_attack_player_heart` (общий с запасным
    /// ходом `KILL_CREATURES`); бой ведёт `fight_update` через
    /// `heart_attack_target` + `AiState::Fight`.
    fn hero_kill_player(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        self.hero_attack_player_heart(kwd, id, time);
    }
    /// Цель «убить игрока»: Сердце игрока-цели и путь к нему.
    ///
    /// Назначение в Java гейтится только тем, что хранитель-цель есть,
    /// не разрушен и Сердце существует (`KillPlayer.isTargetPresent` /
    /// `isHeartToAttack`): мирности (`Peaceful`) и боевого стиля здесь
    /// гейтов нет (H3 — прежние Rust-гейты удалены; союзы и прочее
    /// пересматривает `getAttackTarget` боевого автомата).
    ///
    /// Кандидаты пути — тайлы комнаты Сердца (`KillPlayer.getTarget`:
    /// ближайший по `Point.distance` тайл комнаты сердца), не
    /// центр±1. Планирование — `createSubTasks` (F4): путь к
    /// ближайшему тайлу комнаты ищется туннелирующим агентом
    /// (`creature_agent`, `KillPlayer.getNavigable`), а доступность
    /// шагов пути проверяет сам герой (`isAccessible(…, creature)`):
    /// сплошные тайлы на пути становятся очередью подзадач
    /// `GoToTask`/`ObjectiveDigTileTask` (`kill_player_plan`), и герой
    /// прокапывает преграды по пути, как Java (`kill_player_execute`).
    /// Когда копать не может никто (не рабочий и в партии нет
    /// доступного рабочего — условие Java) или преграда не копается,
    /// план обрывается: герой идёт к последней доступной точке
    /// (`GoToTask`) и там останавливается. Пути нет вовсе — задачи нет
    /// (`wayFound == false`), герой ждёт следующей проверки работы.
    /// Вид задачи при неудаче сохраняется, а не завершается `WAIT`.
    fn hero_attack_player_heart(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let Some((owner, target)) = self.hero_enemy_player(id) else {
            return;
        };
        // `isTargetPresent`: хранитель есть и не разрушен.
        if !self.keeper(target).is_some_and(|keeper| !keeper.is_destroyed()) {
            let creature = &mut self.creatures[id.0];
            creature.attack_target = None;
            creature.heart_attack_target = None;
            return;
        }
        let (current, position) = {
            let creature = &self.creatures[id.0];
            (creature.heart_attack_target, creature.pose.position)
        };
        // Выбранное Сердце ещё живо — не вмешиваемся: состояние боя
        // ведёт боевой автомат.
        if current.is_some_and(|heart| self.hero_heart_target(target, heart)) {
            return;
        }

        let Some(hero_tile) = position_tile(position) else {
            return;
        };
        // Живые Сердца игрока-цели по тайловому расстоянию (L23).
        let mut hearts: Vec<(WorldObjectId, Point)> = Vec::new();
        for (heart, object) in self.objects() {
            if self.hero_heart_target(target, heart) {
                if let Some(tile) = position_tile([object.position[0], object.position[2]]) {
                    hearts.push((heart, tile));
                }
            }
        }
        if hearts.is_empty() {
            // Сердца нет (`getDungeonHeartLocation() == null`): задачи нет.
            let creature = &mut self.creatures[id.0];
            creature.attack_target = None;
            creature.heart_attack_target = None;
            return;
        }
        hearts.sort_by_key(|&(_, tile)| tile_distance2(hero_tile, tile));

        // План `KillPlayer.createSubTasks` по ближайшему Сердцу (в Java
        // одна задача — на Сердце хранителя-цели).
        for &(heart, heart_tile) in &hearts {
            let mut tiles = self.hero_heart_room_tiles(target, heart_tile);
            tiles.sort_by_key(|&tile| tile_distance2(hero_tile, tile));
            // `KillPlayer.getTarget`: ближайший тайл комнаты Сердца.
            let path = {
                let creature = &self.creatures[id.0];
                let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
                pathfinder.find_path(hero_tile, tiles[0])
            };
            let Some(path) = path else {
                // `wayFound == false`: пути нет даже по породе —
                // у этого Сердца задачи нет.
                continue;
            };
            match self.kill_player_plan(kwd, id, &path.points) {
                KillPlayerPlan::FightHeart => {
                    let creature = &mut self.creatures[id.0];
                    creature.attack_target = None;
                    creature.heart_attack_target = Some(heart);
                    // Прямую установку поля, как в `hero_kill_creatures`:
                    // `change_state` здесь недоступен (нет rng).
                    creature.ai_state = Some(AiState::Fight);
                }
                KillPlayerPlan::Subtasks(subtasks) => {
                    self.kill_player_execute(kwd, id, owner, &subtasks, time);
                }
                KillPlayerPlan::NoTask => {
                    let creature = &mut self.creatures[id.0];
                    creature.attack_target = None;
                    creature.heart_attack_target = None;
                }
            }
            return;
        }
        // Ни к одному Сердцу пути нет (`getCurrentTask() == null`):
        // задачи нет, герой ждёт следующей проверки работы.
        let creature = &mut self.creatures[id.0];
        creature.attack_target = None;
        creature.heart_attack_target = None;
    }

    /// Скан `KillPlayer.createSubTasks` по готовому пути (F4): сплошные
    /// тайлы пути, непроходимые для героя, становятся подзадачами.
    /// Доступность шага — `NavigationService.isAccessible(lastPoint,
    /// tile, creature)`: стоимость шага агентом самого героя (без
    /// туннеля), `None` — непроходим. Подзадачи копания — ровно порода
    /// на пути; план обрывается на первой некопаемой преграде («Hmm,
    /// this is it…»), герой идёт к последней доступной точке.
    fn kill_player_plan(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        path: &[Point],
    ) -> KillPlayerPlan {
        let creature = &self.creatures[id.0];
        let agent = self.creature_agent_no_tunnel(kwd, creature);
        let can_dig = self.kill_player_can_dig(creature);
        let mut subtasks: Vec<KillPlayerSubtask> = Vec::new();
        // `first` — первый шаг непроходимого участка: `GoToTask` к
        // последней доступной точке ставится один раз на участок;
        // `i != 1` — преграда не вплотную к герою, надо дойти до неё.
        let mut first = true;
        for (i, &tile) in path.iter().enumerate().skip(1) {
            let last_point = path[i - 1];
            let accessible = get_cost(self, kwd, &agent, Some(last_point), tile, true).is_some();
            if accessible {
                first = true;
                continue;
            }
            if i != 1 && first {
                subtasks.push(KillPlayerSubtask::GoTo(last_point));
                first = false;
            }
            let diggable = self
                .tile(tile.0, tile.1)
                .and_then(|tile| self.terrain(kwd, tile))
                .is_some_and(|terrain| {
                    terrain.has_flag(terrain_flag::SOLID)
                        && (terrain.has_flag(terrain_flag::DWARF_CAN_DIG_THROUGH)
                            || terrain.has_flag(terrain_flag::ATTACKABLE))
                });
            if !can_dig || !diggable {
                return if subtasks.is_empty() {
                    KillPlayerPlan::NoTask
                } else {
                    KillPlayerPlan::Subtasks(subtasks)
                };
            }
            subtasks.push(KillPlayerSubtask::Dig(tile));
            subtasks.push(KillPlayerSubtask::GoTo(tile));
        }
        if subtasks.is_empty() {
            KillPlayerPlan::FightHeart
        } else {
            KillPlayerPlan::Subtasks(subtasks)
        }
    }

    /// Исполнение плана `KILL_PLAYER` — первый невыполненный шаг
    /// очереди подзадач `createSubTasks`: `GoToTask` (маршрут к точке;
    /// идущий герой не переназначается) или `ObjectiveDigTileTask`
    /// (удар по сплошному тайлу; прокопанные пропускаются, как
    /// исполненные шаги очереди).
    fn kill_player_execute(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        owner: u8,
        subtasks: &[KillPlayerSubtask],
        time: f64,
    ) {
        let Some(hero_tile) = position_tile(self.creatures[id.0].pose.position) else {
            return;
        };
        for &subtask in subtasks {
            match subtask {
                KillPlayerSubtask::GoTo(tile) => {
                    if tile == hero_tile {
                        continue; // шаг выполнен — герой на точке
                    }
                    if self.creatures[id.0].navigation().is_some() {
                        return; // уже идёт к точке этого плана
                    }
                    self.hero_go_to_tile(kwd, id, tile, None, time);
                    return;
                }
                KillPlayerSubtask::Dig(tile) => {
                    let still_solid = self
                        .tile(tile.0, tile.1)
                        .and_then(|tile| self.terrain(kwd, tile))
                        .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID));
                    if !still_solid {
                        continue; // тайл прокопан — шаг выполнен
                    }
                    // Перед `Dig` очередь ставит `GoTo` на соседний тайл —
                    // герой у преграды; расхождение планов лечится
                    // пересборкой на следующем такте.
                    if hero_tile.0.abs_diff(tile.0) + hero_tile.1.abs_diff(tile.1) == 1 {
                        self.hero_hit_tile(kwd, id, owner, tile, time);
                    }
                    return;
                }
            }
        }
    }

    /// Гейт копания Java (`KillPlayer.createSubTasks`): рабочий копает
    /// сам, партия — когда в ней есть доступные рабочие
    /// (`PartyController.isWorkersAvailable`: живой, недееспособность
    /// не помеха).
    fn kill_player_can_dig(&self, creature: &WorldCreature) -> bool {
        creature.worker
            || (creature.hero_party_id != 0
                && self.creatures.iter().any(|member| {
                    member.hero_party_id == creature.hero_party_id
                        && member.worker
                        && !member.is_incapacitated()
                }))
            || (creature.party_id.is_some()
                && self.creatures.iter().any(|member| {
                    member.party_id == creature.party_id
                        && member.worker
                        && !member.is_incapacitated()
                }))
    }

    /// Удар по сплошному тайлу (`ObjectiveDigTileTask.executeTask`,
    /// копают только рабочие): `damage_tile` по гейту перезарядки
    /// ближнего боя; `true` — удар нанесён.
    ///
    /// Замах: хелпер `is_attack_recharged` приватна в `combat.rs`;
    /// гейт повторён на публичных полях `melee` (`started_at` +
    /// `recharge / 0.8`, константа `ATTACK_WORK_MODIFIER`), удар
    /// штампует `started_at`, чтобы боевой автомат видел перезарядку.
    /// Назначить `DigWork` отсюда нельзя: поля `DigWork` приватны
    /// модулю `dig_work`, а `assign_diggers` работает только с очередью
    /// отмеченных тайлов хранителей (`owner >= KEEPER1_ID`) — герои
    /// в неё не попадают.
    fn hero_hit_tile(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        owner: u8,
        tile: Point,
        time: f64,
    ) -> bool {
        const ATTACK_WORK_MODIFIER: f32 = 0.8;
        let recharged = {
            let melee = &self.creatures[id.0].melee;
            melee.started_at.is_none_or(|started| {
                started + f64::from(melee.recharge / ATTACK_WORK_MODIFIER) < time
            })
        };
        if !recharged {
            return false;
        }
        let _ = self.damage_tile(kwd, tile.0, tile.1, owner);
        self.creatures[id.0].melee.started_at = Some(time);
        true
    }

    /// Тайлы комнаты Сердца: комната тайла Сердца, иначе все комнаты
    /// `room_id == 5` игрока-цели (запасной скан комнат); если и их нет —
    /// сам тайл Сердца (в реальных уровнях комната есть всегда).
    fn hero_heart_room_tiles(&self, target: u8, heart_tile: Point) -> Vec<Point> {
        if let Some(room_index) = self
            .tile(heart_tile.0, heart_tile.1)
            .and_then(|tile| tile.room_id)
        {
            if let Some(room) = self.rooms.get(room_index as usize) {
                if room.owner_id == target && !room.destroyed {
                    return room.coordinates.clone();
                }
            }
        }
        let mut tiles: Vec<Point> = Vec::new();
        for room in &self.rooms {
            if room.room_id == HEART_ROOM_ID && room.owner_id == target && !room.destroyed {
                tiles.extend(room.coordinates.iter().copied());
            }
        }
        if tiles.is_empty() {
            tiles.push(heart_tile);
        }
        tiles
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Player, Room, TileConstruction};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{
        thing_creature_flag, ActionPoint, CreatureThing, GoodCreature, KeeperCreature, Thing,
    };
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::triggers::{
        action_type, comparison_type, target_type, Trigger, TriggerAction, TriggerCommon,
        TriggerGeneric,
    };
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
    use std::collections::HashMap;

    use crate::navigation::JavaRandom;
    use crate::researchable::ResearchableType;
    use crate::triggers_logic::TriggerSystem;
    use crate::world::CreatureCondition;

    const WIDTH: u16 = 10;
    const HEIGHT: u16 = 6;
    const PARTY_ID: u8 = 3;
    const PARTY_TRIGGER_ID: u16 = 8;
    const ACTION_POINT_ID: u8 = 7;
    /// Центр единственного тайла action point (6, 2) фикстуры.
    const AP_CENTER: [f32; 2] = [6.0, 2.0];

    fn member(
        creature_id: i16,
        x: i32,
        y: i32,
        flags: u8,
        kind: u8,
        ap_target: i32,
        player_target: u8,
    ) -> GoodCreature {
        GoodCreature {
            base: CreatureThing {
                creature_id,
                pos_x: x,
                pos_y: y,
                level: 1,
                initial_health: 100,
                flags,
                ..CreatureThing::default()
            },
            objective_target_action_point_id: ap_target,
            objective_target_player_id: player_target,
            objective: kind,
            ..GoodCreature::default()
        }
    }

    fn creature_def(id: i16, speed: f32) -> Creature {
        Creature {
            creature_id: id,
            attributes: CreatureAttributes {
                width: 0.75,
                hp: 100,
                speed,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        }
    }

    fn fixture() -> (KwdFile, World) {
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![
                // Быстрый лидер: задача — точка действия.
                member(
                    1,
                    1,
                    1,
                    thing_creature_flag::WILL_FIGHT | thing_creature_flag::LEADER,
                    objective::SEND_TO_ACTION_POINT,
                    i32::from(ACTION_POINT_ID),
                    0,
                ),
                // Медленный ведомый: задача — игрок 4.
                member(
                    2,
                    2,
                    1,
                    thing_creature_flag::WILL_FIGHT | thing_creature_flag::FOLLOWER,
                    objective::KILL_PLAYER,
                    0,
                    4,
                ),
            ],
            ..HeroParty::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: 3,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                [(1, creature_def(1, 2.0)), (2, creature_def(2, 0.6))]
                    .into_iter()
                    .collect(),
            ),
            things: Some(vec![
                Thing::ActionPoint(ActionPoint {
                    start_x: 6,
                    start_y: 2,
                    end_x: 6,
                    end_y: 2,
                    id: ACTION_POINT_ID,
                    ..ActionPoint::default()
                }),
                Thing::HeroParty(party),
            ]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3]).expect("world");
        (kwd, world)
    }

    fn party_thing(kwd: &KwdFile) -> &HeroParty {
        kwd.things
            .as_ref()
            .expect("things")
            .iter()
            .find_map(|thing| match thing {
                Thing::HeroParty(party) => Some(party),
                _ => None,
            })
            .expect("party thing")
    }

    /// `spawnHeroParty`: члены с позициями вещей, задачами и скоростью
    /// самого медленного; партия отмечена созданной.
    #[test]
    fn spawn_hero_party_sets_speed_objectives_and_created() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));

        assert_eq!(ids.len(), 2);
        let leader = world.creature(ids[0]).expect("leader");
        assert_eq!(leader.owner_id, GOOD_PLAYER_ID as u8);
        assert_eq!(leader.pose.position, [1.0, 1.0]);
        assert_eq!(
            leader.base_speed(),
            0.6,
            "скорость партии — самого медленного"
        );
        assert_eq!(
            (
                leader.hero_party_id(),
                leader.hero_objective_kind(),
                leader.hero_objective_target()
            ),
            (
                i32::from(PARTY_ID),
                objective::SEND_TO_ACTION_POINT,
                i32::from(ACTION_POINT_ID)
            )
        );
        // M14: экземпляр партии — новый id на спавн (первый — 1, как
        // `AtomicLong(1)` в Java), а `hero_party_id` — id вещи.
        assert_eq!(leader.party_id(), Some(1));
        assert!(leader.is_party_leader());

        let follower = world.creature(ids[1]).expect("follower");
        assert_eq!(follower.pose.position, [2.0, 1.0]);
        assert_eq!(follower.base_speed(), 0.6);
        assert_eq!(
            (
                follower.hero_party_id(),
                follower.hero_objective_kind(),
                follower.hero_objective_target()
            ),
            (i32::from(PARTY_ID), objective::KILL_PLAYER, 4)
        );
        assert!(!follower.is_party_leader());
        assert!(world.hero_parties()[0].created);
    }

    /// `SEND_TO_ACTION_POINT`: герой получает маршрут к точке, а по
    /// прибытии задача переходит в `WAIT` и герой стоит.
    #[test]
    fn send_to_action_point_navigates_then_waits() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("hero");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::SEND_TO_ACTION_POINT
        );
        assert_eq!(
            creature.navigation().expect("route").target,
            (6, 2),
            "маршрут ведёт к тайлу точки"
        );

        // Прибытие (в игре герой доходит сам; здесь — телепорт в точку
        // со снятой навигацией, как завершённый steering в игре).
        world.creatures[id.0].pose.position = AP_CENTER;
        world.creatures[id.0].stop_navigation();
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());

        // WAIT: стоит, даже если его унесли от точки.
        world.creatures[id.0].pose.position = [1.0, 1.0];
        world.hero_objective_update(&kwd, id, 0.2);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
        assert_eq!(creature.pose.position, [1.0, 1.0]);
    }

    /// Подключение в `tick_researcher`: тот же переход срабатывает от
    /// обычного такта существа, а не только от прямого вызова.
    #[test]
    fn tick_researcher_completes_send_to_action_point() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.creatures[id.0].pose.position = AP_CENTER;

        let mut rng = JavaRandom::new(0);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
    }

    const TREASURY_TERRAIN: u8 = 2;
    const TARGET_PLAYER: u8 = 3;
    /// Тайлы Сокровищницы игрока-цели в `steal_fixture`.
    const GOLD_TILES: [(u16, u16); 2] = [(6, 2), (7, 2)];

    /// `STEAL_GOLD`: герой-вор (цель — игрок 3), Сокровищница игрока 3
    /// на тайлах (6, 2)-(7, 2) («Treasury» `Normal`, как в `treasury.rs`).
    fn steal_fixture() -> (KwdFile, World) {
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![member(
                1,
                1,
                1,
                thing_creature_flag::WILL_FIGHT | thing_creature_flag::LEADER,
                objective::STEAL_GOLD,
                0,
                TARGET_PLAYER,
            )],
            ..HeroParty::default()
        };
        let room = Room {
            room_id: 1,
            name: "Treasury".into(),
            terrain_id: TREASURY_TERRAIN,
            tile_construction: TileConstruction::Normal,
            ..Room::default()
        };
        let tiles = (0..HEIGHT)
            .flat_map(|y| {
                (0..WIDTH).map(move |x| Tile {
                    terrain_id: if GOLD_TILES.contains(&(x, y)) {
                        TREASURY_TERRAIN
                    } else {
                        1
                    },
                    player_id: TARGET_PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            })
            .collect();
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles,
            }),
            terrain_tiles: Some(
                [
                    (
                        1,
                        Terrain {
                            terrain_id: 1,
                            flags: terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                    (
                        TREASURY_TERRAIN,
                        Terrain {
                            terrain_id: TREASURY_TERRAIN,
                            flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                ]
                .into(),
            ),
            creatures: Some([(1, creature_def(1, 2.0))].into_iter().collect()),
            rooms: Some([(room.room_id, room.clone())].into()),
            rooms_by_terrain_id: Some([(TREASURY_TERRAIN, room)].into()),
            players: Some(
                [(
                    TARGET_PLAYER,
                    Player {
                        player_id: TARGET_PLAYER,
                        ..Player::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::HeroParty(party)]),
            ..KwdFile::default()
        };
        let variable_id = MiscType::MaxGoldPerTreasuryTile.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value: 1000.0,
                ..Default::default()
            },
        );
        let world = World::new(&kwd, &[TARGET_PLAYER]).expect("world");
        (kwd, world)
    }

    /// `KILL_CREATURES`: герой (цель — игрок 3) и, если `with_enemies`,
    /// два его существа на (3, 1) и (5, 1) — выбирается ближайшее.
    fn kill_fixture(with_enemies: bool) -> (KwdFile, World) {
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![member(
                1,
                1,
                1,
                thing_creature_flag::WILL_FIGHT | thing_creature_flag::LEADER,
                objective::KILL_CREATURES,
                0,
                TARGET_PLAYER,
            )],
            ..HeroParty::default()
        };
        let enemy = |x: i32| {
            Thing::KeeperCreature(KeeperCreature {
                player_id: TARGET_PLAYER,
                base: CreatureThing {
                    creature_id: 2,
                    pos_x: x,
                    pos_y: 1,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })
        };
        let mut things = vec![Thing::HeroParty(party)];
        if with_enemies {
            things.push(enemy(3));
            things.push(enemy(5));
        }
        let kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: TARGET_PLAYER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                [(1, creature_def(1, 2.0)), (2, creature_def(2, 2.0))]
                    .into_iter()
                    .collect(),
            ),
            things: Some(things),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[TARGET_PLAYER]).expect("world");
        (kwd, world)
    }

    /// `STEAL_GOLD`: вор идёт к ближайшей куче Сокровищницы цели, на
    /// месте забирает половину от взятого (хранитель теряет всё) и
    /// переходит в фазу побега (sentinel цели, вид задачи тот же —
    /// `StealGold.steal` + метка `StolenGold`).
    #[test]
    fn steal_gold_navigates_then_takes_half_and_escapes() {
        let (kwd, mut world) = steal_fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.creatures[id.0].max_gold = 1000;
        let room = world.tile(6, 2).unwrap().room_id.expect("treasury");
        assert_eq!(world.add_gold(&kwd, TARGET_PLAYER, Some((6, 2)), 500), 0);
        assert_eq!(world.treasury(room).unwrap().used_capacity(), 500);
        assert_eq!(world.keeper(TARGET_PLAYER).unwrap().gold(), 500);

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("thief");
        assert_eq!(creature.hero_objective_kind(), objective::STEAL_GOLD);
        assert_eq!(
            creature.navigation().expect("route").target,
            (6, 2),
            "маршрут ведёт к ближайшей куче золота"
        );

        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("thief");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::STEAL_GOLD,
            "фазу побега вид задачи не меняет"
        );
        assert_eq!(
            creature.hero_objective_target(),
            STEAL_GOLD_ESCAPE_TARGET,
            "после кражи игрок-цель заменён sentinel'ом побега"
        );
        assert!(creature.navigation().is_none());
        assert_eq!(
            creature.gold, 250,
            "вор уносит половину из взятых 500, как `StealGold.steal`"
        );
        assert_eq!(world.treasury(room).unwrap().used_capacity(), 0);
        assert_eq!(world.keeper(TARGET_PLAYER).unwrap().gold(), 0);

        // Бегство: порталов в фикстуре нет — вор ждёт с золотом, повторно не крадёт.
        world.hero_objective_update(&kwd, id, 0.2);
        assert_eq!(world.creature(id).expect("thief").gold, 250);
        assert!(!world.creatures[id.0].removed);
    }

    /// `STEAL_GOLD` побег: точка выхода фиксируется при назначении задачи
    /// (`getExit` — координаты вора); там вор теряет всё золото и
    /// удаляется из уровня (`executeTask` + `removeEscapedThieves`),
    /// куча на месте не выпадает.
    #[test]
    fn steal_gold_escape_removes_thief_at_portal() {
        let (kwd, mut world) = steal_fixture();
        // Геройский портал на тайле (1, 1) — стартовом тайле вора.
        world.rooms.push(crate::world::RoomInstance {
            room_id: HERO_PORTAL_ROOM_ID,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(1, 1)],
            owner_id: crate::world::NEUTRAL_PLAYER_ID,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.creatures[id.0].max_gold = 1000;
        assert_eq!(world.add_gold(&kwd, TARGET_PLAYER, Some((6, 2)), 500), 0);

        // Назначение задачи: точка выхода — координаты вора (1, 1)
        // (`getExit` в конструкторе `StealGold`).
        world.hero_objective_update(&kwd, id, 0.0);

        // Кража на месте кучи.
        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);
        assert_eq!(world.creatures[id.0].gold, 250);
        assert_eq!(
            world.creatures[id.0].hero_objective_target,
            STEAL_GOLD_ESCAPE_TARGET
        );

        // Маршрут к зафиксированной точке выхода; по прибытии —
        // удаление без выпавшего золота.
        world.hero_objective_update(&kwd, id, 0.2);
        assert_eq!(
            world.creature(id).expect("thief").navigation().expect("route").target,
            (1, 1),
            "маршрут побега ведёт к геройскому порталу"
        );
        let objects_before = world.objects().count();
        world.creatures[id.0].pose.position = [1.0, 1.0];
        world.hero_objective_update(&kwd, id, 0.3);
        assert!(world.creatures[id.0].removed, "вор ушёл из уровня");
        assert_eq!(world.creatures[id.0].gold, 0, "золото унесено, не выброшено");
        assert_eq!(
            world.objects().count(),
            objects_before,
            "куч золота на месте удаления не выпало"
        );
    }

    /// `StealGold`: без золота в Сокровищницах цели задача не назначается
    /// (`getCurrentTask() == null`) — вид задачи сохраняется для повтора.
    #[test]
    fn steal_gold_without_gold_keeps_objective() {
        let (kwd, mut world) = steal_fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("thief");
        assert_eq!(creature.hero_objective_kind(), objective::STEAL_GOLD);
        assert!(creature.navigation().is_none());
        assert_eq!(creature.gold, 0);
    }

    /// `KILL_CREATURES`: герой выбирает ближайшее существо игрока-цели
    /// целью боя (`attack_target` + `Fight`), при смерти добычи —
    /// следующую; добычи (и Сердца) нет — вид задачи сохраняется,
    /// цели сняты (`KillCreatures.findPrey` + запасной ход к Сердцу).
    #[test]
    fn kill_creatures_acquires_nearest_then_reacquires_then_clears() {
        let (kwd, mut world) = kill_fixture(true);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        let mut enemies: Vec<_> = world
            .creatures()
            .filter(|(_, creature)| creature.owner_id == TARGET_PLAYER)
            .map(|(enemy, _)| enemy)
            .collect();
        enemies.sort_by_key(|enemy| world.creatures[enemy.0].pose.position[0] as i32);
        assert_eq!(enemies.len(), 2);
        let (near, far) = (enemies[0], enemies[1]);

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.attack_target(), Some(near));
        assert_eq!(creature.ai_state(), Some(AiState::Fight));
        assert_eq!(
            creature.hero_objective_kind(),
            objective::KILL_CREATURES,
            "бой ведёт боевой автомат, задача остаётся"
        );

        // Добыча недееспособна — выбирается следующая.
        world.creatures[near.0].health = None;
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.attack_target(), Some(far));
        assert_eq!(creature.ai_state(), Some(AiState::Fight));

        // Существ цели не осталось, Сердца в фикстуре нет — запасной
        // ход пуст: цели сняты, вид задачи сохраняется для повтора.
        world.creatures[far.0].health = None;
        world.hero_objective_update(&kwd, id, 0.2);
        let creature = world.creature(id).expect("hero");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::KILL_CREATURES,
            "без добычи и Сердца задача не завершается `WAIT`"
        );
        assert_eq!(creature.attack_target(), None);
        assert_eq!(creature.heart_attack_target(), None);
    }

    /// `KILL_CREATURES` без существ игрока-цели: сразу запасной ход
    /// к Сердцу; Сердца нет — просто без цели, вид задачи тот же.
    #[test]
    fn kill_creatures_without_enemies_keeps_objective() {
        let (kwd, mut world) = kill_fixture(false);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::KILL_CREATURES);
        assert_eq!(creature.attack_target(), None);
        assert_eq!(creature.heart_attack_target(), None);
    }

    /// `KILL_CREATURES` → Сердце (H5): добычи нет, живое Сердце
    /// игрока-цели в достижимой комнате — герой берёт его целью боя
    /// (`heart_attack_target` + `Fight`), вид задачи остаётся
    /// `KILL_CREATURES`.
    #[test]
    fn kill_creatures_without_prey_falls_back_to_enemy_heart() {
        let (kwd, mut world) = kill_fixture(false);
        world.rooms.push(crate::world::RoomInstance {
            room_id: HEART_ROOM_ID,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(5, 1), (6, 1), (6, 2)],
            owner_id: TARGET_PLAYER,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        let heart = world.push_object(crate::world::WorldObject {
            object_id: OBJECT_HEART_ID,
            owner_id: TARGET_PLAYER,
            position: [6.0, crate::world::FLOOR_HEIGHT, 1.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: Some(crate::movement::Health {
                current: 100,
                maximum: 100,
            }),
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });

        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.heart_attack_target(), Some(heart));
        assert_eq!(creature.attack_target(), None);
        assert_eq!(creature.ai_state(), Some(AiState::Fight));
        assert_eq!(
            creature.hero_objective_kind(),
            objective::KILL_CREATURES,
            "запасной ход вид задачи не меняет"
        );
    }

    /// Существо игрока-цели (вид 2) для фикстур ниже.
    fn enemy_thing(x: i32, y: i32) -> Thing {
        Thing::KeeperCreature(KeeperCreature {
            player_id: TARGET_PLAYER,
            base: CreatureThing {
                creature_id: 2,
                pos_x: x,
                pos_y: y,
                level: 1,
                initial_health: 100,
                flags: thing_creature_flag::WILL_FIGHT,
                ..CreatureThing::default()
            },
            ..KeeperCreature::default()
        })
    }

    /// Фикстура задач с комнатой игрока-цели: герой (цель — игрок 3)
    /// на (1, 1), комната вида `room_id` на тайлах `room_tiles`
    /// (террейн `room_terrain`, остальные тайлы карты — террейн 1),
    /// переменные уровня заданы до создания мира.
    #[allow(clippy::too_many_arguments)]
    fn room_objective_fixture(
        kind: u8,
        room_id: u8,
        room_name: &str,
        room_terrain: u8,
        room_tiles: &[(u16, u16)],
        room_objects: [u8; 8],
        variables: &[(MiscType, f32)],
        extra_things: Vec<Thing>,
    ) -> (KwdFile, World) {
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![member(
                1,
                1,
                1,
                thing_creature_flag::WILL_FIGHT | thing_creature_flag::LEADER,
                kind,
                0,
                TARGET_PLAYER,
            )],
            ..HeroParty::default()
        };
        let room = Room {
            room_id,
            name: room_name.into(),
            terrain_id: room_terrain,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::SPECIAL_TILES | room_flag::PLACEABLE_ON_LAND,
            objects: room_objects,
            ..Room::default()
        };
        let tiles = (0..HEIGHT)
            .flat_map(|y| {
                (0..WIDTH).map(move |x| Tile {
                    terrain_id: if room_tiles.contains(&(x, y)) {
                        room_terrain
                    } else {
                        1
                    },
                    player_id: TARGET_PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            })
            .collect();
        let mut things = vec![Thing::HeroParty(party)];
        things.extend(extra_things);
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles,
            }),
            terrain_tiles: Some(
                [
                    (
                        1,
                        Terrain {
                            terrain_id: 1,
                            flags: terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                    (
                        room_terrain,
                        Terrain {
                            terrain_id: room_terrain,
                            flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                            starting_health: 100,
                            max_health: 100,
                            ..Terrain::default()
                        },
                    ),
                ]
                .into(),
            ),
            creatures: Some(
                [(1, creature_def(1, 2.0)), (2, creature_def(2, 2.0))]
                    .into_iter()
                    .collect(),
            ),
            rooms: Some([(room.room_id, room.clone())].into()),
            rooms_by_terrain_id: Some([(room_terrain, room)].into()),
            players: Some(
                [(
                    TARGET_PLAYER,
                    Player {
                        player_id: TARGET_PLAYER,
                        ..Player::default()
                    },
                )]
                .into(),
            ),
            things: Some(things),
            ..KwdFile::default()
        };
        for &(variable, value) in variables {
            let variable_id = variable.value();
            kwd.vars.variables.insert(
                variable_id,
                MiscVariable {
                    variable_id,
                    value,
                    ..Default::default()
                },
            );
        }
        let world = World::new(&kwd, &[TARGET_PLAYER]).expect("world");
        (kwd, world)
    }

    /// `DESTROY_ROOMS`: отдельной задачи в Java нет (`default`) —
    /// no-op (H8): маршрута нет, комната цели не тронута, вид задачи
    /// сохраняется, существо идёт обычным автоматом.
    #[test]
    fn destroy_rooms_is_noop() {
        let (kwd, mut world) = room_objective_fixture(
            objective::DESTROY_ROOMS,
            1,
            "Lair",
            6,
            &[(6, 2), (7, 2)],
            [0; 8],
            &[(MiscType::ConvertRoomHealth, 3000.0)],
            vec![],
        );
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        let room_index = world.tile(6, 2).unwrap().room_id.expect("room");

        world.hero_objective_update(&kwd, id, 0.0);
        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::DESTROY_ROOMS);
        assert!(creature.navigation().is_none(), "маршрута нет: no-op");
        assert_eq!(
            world.rooms[room_index as usize].owner_id, TARGET_PLAYER,
            "комната цели не тронута"
        );
    }

    /// `DESTROY_WALLS`: отдельной задачи в Java нет — no-op (H8):
    /// стена рядом не тронута, маршрута нет.
    #[test]
    fn destroy_walls_is_noop() {
        let (mut kwd, mut world) = room_objective_fixture(
            objective::DESTROY_WALLS,
            1,
            "Lair",
            6,
            &[],
            [0; 8],
            &[(MiscType::DigEnemyWallHealth, 3000.0)],
            vec![],
        );
        // Стена на (5, 2): сплошной владеемый террейн 7, разрушается в пол (1).
        kwd.terrain_tiles
            .as_mut()
            .expect("terrain")
            .insert(
                7,
                Terrain {
                    terrain_id: 7,
                    flags: terrain_flag::SOLID
                        | terrain_flag::OWNABLE
                        | terrain_flag::ATTACKABLE
                        | terrain_flag::DWARF_CAN_DIG_THROUGH,
                    starting_health: 50,
                    max_health: 50,
                    destroyed_type_terrain_id: 1,
                    ..Terrain::default()
                },
            );
        {
            let wall = world.tile_mut(5, 2).expect("wall tile");
            wall.set_terrain_id(7);
            wall.set_health(50);
            wall.set_max_health(50);
            wall.owner_id = TARGET_PLAYER;
        }
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.creatures[id.0].pose.position = [4.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::DESTROY_WALLS);
        assert!(creature.navigation().is_none(), "маршрута нет: no-op");
        assert_eq!(
            world.tile(5, 2).expect("wall tile").terrain_id, 7,
            "стена не тронута"
        );
    }

    /// `STEAL_SPELLS`: отдельной задачи в Java нет — no-op (H8):
    /// книга остаётся на полке, маршрута нет.
    #[test]
    fn steal_spells_is_noop() {
        let library_tiles: [(u16, u16); 9] = [
            (5, 1), (6, 1), (7, 1), (5, 2), (6, 2), (7, 2), (5, 3), (6, 3), (7, 3),
        ];
        let (kwd, mut world) = room_objective_fixture(
            objective::STEAL_SPELLS,
            6,
            "Library",
            3,
            &library_tiles,
            [64, 0, 0, 0, 0, 0, 0, 0],
            &[],
            vec![],
        );
        let room_index = world.tile(6, 2).unwrap().room_id.expect("library");
        let book = world.push_object(crate::world::WorldObject {
            object_id: 4,
            owner_id: TARGET_PLAYER,
            position: [6.0, crate::world::FLOOR_HEIGHT, 2.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: Some(crate::world::library::LibraryItem::SpellBook {
                kind: ResearchableType::Spell,
                id: 1,
            }),
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });
        assert!(world.store_library_item(room_index, book, Some((6, 2))));

        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("thief");
        assert_eq!(creature.hero_objective_kind(), objective::STEAL_SPELLS);
        assert!(creature.navigation().is_none(), "маршрута нет: no-op");
        assert!(world.object(book).is_some(), "книга осталась на полке");
        assert_eq!(
            world.library(room_index).expect("library").used_capacity(),
            1,
            "полка в Библиотеке цели не тронута"
        );
    }

    /// `STEAL_MAFUFACTURE_CRATES`: отдельной задачи в Java нет —
    /// no-op (H8): ящик остаётся в Мастерской, маршрута нет.
    #[test]
    fn steal_manufacture_crates_is_noop() {
        let (kwd, mut world) = room_objective_fixture(
            objective::STEAL_MAFUFACTURE_CRATES,
            10,
            "Workshop",
            4,
            &[(6, 2), (7, 2)],
            [31, 0, 0, 0, 0, 0, 0, 0],
            &[],
            vec![],
        );
        let room_index = world.tile(6, 2).unwrap().room_id.expect("workshop");
        let krate = world.push_object(crate::world::WorldObject {
            object_id: 40,
            owner_id: crate::world::NEUTRAL_PLAYER_ID,
            position: [6.0, crate::world::FLOOR_HEIGHT, 2.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });
        world
            .workshops
            .entry(room_index)
            .or_default()
            .crates
            .push(crate::world::WorkshopCrate {
                object: krate,
                kind: ResearchableType::Trap,
                type_id: 1,
                hauled_by: None,
            });

        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("thief");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::STEAL_MAFUFACTURE_CRATES
        );
        assert!(creature.navigation().is_none(), "маршрута нет: no-op");
        assert!(world.object(krate).is_some(), "ящик остался в Мастерской");
        assert_eq!(
            world.workshops[&room_index].crates.len(),
            1,
            "ящик в Мастерской цели не тронут"
        );
    }

    /// `JAIL_BREAK`: отдельной задачи в Java нет — no-op (H8):
    /// пленник остаётся в Тюрьме, маршрута нет.
    #[test]
    fn jail_break_is_noop() {
        let prison_tiles: [(u16, u16); 9] = [
            (5, 1), (6, 1), (7, 1), (5, 2), (6, 2), (7, 2), (5, 3), (6, 3), (7, 3),
        ];
        let (kwd, mut world) = room_objective_fixture(
            objective::JAIL_BREAK,
            11,
            "Prison",
            5,
            &prison_tiles,
            [0; 8],
            &[],
            vec![enemy_thing(2, 1)],
        );
        let room_index = world.tile(6, 2).unwrap().room_id.expect("prison");
        let prisoner = world
            .creatures()
            .find(|(_, creature)| creature.owner_id == TARGET_PLAYER)
            .map(|(enemy, _)| enemy)
            .expect("prisoner creature");
        world.store_prisoner(&kwd, room_index, prisoner, (6, 2));
        assert!(world.creature(prisoner).expect("prisoner").is_imprisoned());
        assert_eq!(world.prison_prisoner_count(room_index), 1);

        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::JAIL_BREAK);
        assert!(creature.navigation().is_none(), "маршрута нет: no-op");
        let prisoner = world.creature(prisoner).expect("prisoner");
        assert!(
            prisoner.is_imprisoned(),
            "пленник не освобождён: отдельной задачи в Java нет"
        );
        assert_eq!(prisoner.owner_id, TARGET_PLAYER);
        assert_eq!(world.prison_prisoner_count(room_index), 1);
    }

    /// `KILL_PLAYER`: герой берёт Сердце игрока-цели целью боя
    /// (`heart_attack_target` + `Fight`, бой ведёт боевой автомат);
    /// Сердце погибло — цель снята, вид задачи сохраняется
    /// (`KillPlayer.isTargetPresent` ложно — задачи нет).
    /// Гейтов мирности/боевого стиля нет (H3): герой здесь мирный
    /// (`peaceful`), у вида боевой стиль 0 — Сердце всё равно берётся.
    #[test]
    fn kill_player_targets_enemy_heart_then_clears_when_destroyed() {
        let (kwd, mut world) = room_objective_fixture(
            objective::KILL_PLAYER,
            1,
            "Lair",
            6,
            &[],
            [0; 8],
            &[],
            vec![],
        );
        // Комната Сердца игрока-цели: тайлы-кандидаты пути (H3).
        world.rooms.push(crate::world::RoomInstance {
            room_id: HEART_ROOM_ID,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(5, 2), (6, 2), (7, 2), (6, 1), (6, 3)],
            owner_id: TARGET_PLAYER,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        let heart = world.push_object(crate::world::WorldObject {
            object_id: OBJECT_HEART_ID,
            owner_id: TARGET_PLAYER,
            position: [6.0, crate::world::FLOOR_HEIGHT, 2.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: Some(crate::movement::Health {
                current: 100,
                maximum: 100,
            }),
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });

        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        // H3: мирный герой без боевого стиля Сердце берёт всё равно.
        world.creatures[id.0].peaceful = true;
        world.creatures[id.0].fighter = true;

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.heart_attack_target(), Some(heart));
        assert_eq!(creature.attack_target(), None);
        assert_eq!(creature.ai_state(), Some(AiState::Fight));
        assert_eq!(
            creature.hero_objective_kind(),
            objective::KILL_PLAYER,
            "бой ведёт боевой автомат, задача остаётся"
        );

        // Сердце мертво — цель снята, задача не завершается `WAIT`.
        world.objects[heart.0]
            .as_mut()
            .expect("heart")
            .health = Some(crate::movement::Health {
                current: 0,
                maximum: 100,
            });
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.heart_attack_target(), None);
        assert_eq!(creature.attack_target(), None);
        assert_eq!(creature.hero_objective_kind(), objective::KILL_PLAYER);
    }

    fn common(
        id: u16,
        repeat_times: u8,
        id_next: u16,
        id_child: u16,
        data: &[(&str, u32)],
    ) -> TriggerCommon {
        TriggerCommon {
            id,
            id_next,
            id_child,
            repeat_times,
            data: data
                .iter()
                .map(|(key, value)| ((*key).to_owned(), *value))
                .collect::<HashMap<_, _>>(),
        }
    }

    /// `CREATE_HERO_PARTY` (`TriggerControl.java:279-286`): партия
    /// спавнится в центре action point.
    #[test]
    fn create_hero_party_trigger_action_spawns_party_at_action_point() {
        let (mut kwd, mut world) = fixture();
        kwd.triggers = Some(vec![
            Trigger::Generic(TriggerGeneric {
                common: common(1, 1, 0, 2, &[("value", 0)]),
                trigger_type: target_type::LEVEL_TIME,
                comparison: Some(comparison_type::EQUAL_TO),
            }),
            Trigger::Action(TriggerAction {
                common: common(
                    2,
                    255,
                    0,
                    0,
                    &[
                        ("partyId", u32::from(PARTY_ID)),
                        ("type", 0),
                        ("actionPointId", u32::from(ACTION_POINT_ID)),
                    ],
                ),
                action_type: action_type::CREATE_HERO_PARTY,
            }),
        ]);

        let mut system = crate::triggers_logic::TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }

        let members: Vec<_> = world
            .creatures()
            .filter(|(_, creature)| creature.hero_party_id() == i32::from(PARTY_ID))
            .collect();
        assert_eq!(members.len(), 2);
        assert!(members
            .iter()
            .all(|(_, creature)| creature.pose.position == AP_CENTER));
        assert!(world.hero_parties()[0].created);
    }

    fn party_condition_fixture(target: u32) -> (KwdFile, World, TriggerSystem) {
        let (mut kwd, world) = fixture();
        kwd.triggers = Some(vec![
            Trigger::Generic(TriggerGeneric {
                common: common(PARTY_TRIGGER_ID, 1, 0, 9, &[("value", 1)]),
                trigger_type: target,
                comparison: Some(comparison_type::GREATER_OR_EQUAL_TO),
            }),
            // Дерево партии — `TriggerControl`: DISPLAY_TEXT_STRING там
            // no-op, срабатывание проверяем действием FLAG (флаг 4 = 42).
            Trigger::Action(TriggerAction {
                common: common(
                    9,
                    255,
                    0,
                    0,
                    &[("flagId", 4), ("flag", 0x8), ("value", 42)],
                ),
                action_type: action_type::FLAG,
            }),
        ]);
        (kwd, world, TriggerSystem::new())
    }

    /// `PartyTriggerControl.java:53-64`: условие срабатывает, когда
    /// участник мёртв (`Health` нет), и не раньше.
    #[test]
    fn party_members_killed_condition_fires_when_member_dies() {
        let (kwd, mut world, mut system) =
            party_condition_fixture(target_type::PARTY_MEMBERS_KILLED);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(
            system.take_events().is_empty(),
            "живые участники не считаются"
        );

        world.creatures[ids[0].0].health = None;
        world.creatures[ids[0].0].condition = CreatureCondition::Dead;
        // Два такта: переход к условию, затем действие-ребёнок.
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(system.state().flag(4), 42);
        assert!(system.take_events().is_empty());
    }

    /// `PartyTriggerControl.java:70-81`: условие срабатывает, когда
    /// участник недееспособен (`Unconscious`).
    #[test]
    fn party_members_incapacitated_condition_fires_when_member_down() {
        let (kwd, mut world, mut system) =
            party_condition_fixture(target_type::PARTY_MEMBERS_INCAPACITATED);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(system.take_events().is_empty());

        world.creatures[ids[1].0].condition = CreatureCondition::Unconscious;
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(system.state().flag(4), 42);
        assert!(system.take_events().is_empty());
    }

    /// Цепочка `SEND_TO_ACTION_POINT` (H1): AP 7 (ожидание 30 тактов =
    /// 1 с при 30 tps) → AP 8 (`nextWaypointId`) → `WAIT`.
    fn two_ap_fixture() -> (KwdFile, World) {
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![member(
                1,
                1,
                1,
                thing_creature_flag::WILL_FIGHT | thing_creature_flag::LEADER,
                objective::SEND_TO_ACTION_POINT,
                i32::from(ACTION_POINT_ID),
                0,
            )],
            ..HeroParty::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: 3,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some([(1, creature_def(1, 2.0))].into_iter().collect()),
            things: Some(vec![
                Thing::ActionPoint(ActionPoint {
                    start_x: 6,
                    start_y: 2,
                    end_x: 6,
                    end_y: 2,
                    id: ACTION_POINT_ID,
                    wait_delay: 30,
                    next_waypoint_id: 8,
                    ..ActionPoint::default()
                }),
                Thing::ActionPoint(ActionPoint {
                    start_x: 8,
                    start_y: 2,
                    end_x: 8,
                    end_y: 2,
                    id: 8,
                    ..ActionPoint::default()
                }),
                Thing::HeroParty(party),
            ]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3]).expect("world");
        (kwd, world)
    }

    #[test]
    fn send_to_action_point_chains_with_wait() {
        let (kwd, mut world) = two_ap_fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        // Идёт к первой точке.
        world.hero_objective_update(&kwd, id, 0.0);
        assert_eq!(
            world.creature(id).expect("hero").navigation().expect("route").target,
            (6, 2)
        );

        // Прибыл (steering завершён — навигации нет): фаза ожидания
        // (цель отрицательна), вид прежний, и в тот же такт `millAbout`
        // уже ведёт героя к стороннему соседу точки.
        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.creatures[id.0].stop_navigation();
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::SEND_TO_ACTION_POINT);
        assert_eq!(creature.hero_objective_target(), -i32::from(ACTION_POINT_ID));
        let mill = creature.navigation().expect("mill route").target;
        assert!(
            [(6, 1), (7, 2), (6, 3), (5, 2)].contains(&mill),
            "mill-шаг к стороннему соседу точки, не {mill:?}"
        );

        // Дошёл до mill-пятна, срок ещё не истёк (0.5-0.1 < 1.0): снова
        // `millAbout` от нового пятна.
        world.creatures[id.0].pose.position = [f32::from(mill.0), f32::from(mill.1)];
        world.creatures[id.0].stop_navigation();
        world.hero_objective_update(&kwd, id, 0.5);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_target(), -i32::from(ACTION_POINT_ID));
        let mill2 = creature.navigation().expect("second mill route").target;
        assert_eq!(
            (i32::from(mill2.0) - i32::from(mill.0)).abs() + (i32::from(mill2.1) - i32::from(mill.1)).abs(),
            1,
            "второй mill-шаг — сторонний сосед первого mill-пятна"
        );

        // Стоит на втором mill-пятне: срок истёк — цель следующая точка.
        world.creatures[id.0].pose.position = [f32::from(mill2.0), f32::from(mill2.1)];
        world.creatures[id.0].stop_navigation();
        world.hero_objective_update(&kwd, id, 1.2);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_target(), 8);
        assert_eq!(creature.hero_objective_kind(), objective::SEND_TO_ACTION_POINT);

        // Идёт ко второй; по прибытии (waitDelay 0, next 0) — `WAIT`.
        world.hero_objective_update(&kwd, id, 1.3);
        assert_eq!(
            world.creature(id).expect("hero").navigation().expect("route").target,
            (8, 2)
        );
        world.creatures[id.0].pose.position = [8.0, 2.0];
        world.creatures[id.0].stop_navigation();
        world.hero_objective_update(&kwd, id, 1.4);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert_eq!(creature.hero_objective_target(), 0);
        assert!(creature.navigation().is_none());
    }

    /// H3: Сердце в комнате 5x5 — целью становится Сердце, когда
    /// достижим любой тайл его комнаты (кольцо), даже если центр
    /// (сам тайл Сердца) недостижим по проходимости комнаты.
    #[test]
    fn kill_player_reaches_heart_room_ring_tile() {
        let (kwd, mut world) = room_objective_fixture(
            objective::KILL_PLAYER,
            1,
            "Lair",
            6,
            &[],
            [0; 8],
            &[],
            vec![],
        );
        // Комната сердца 1..=5 x 1..=5 (центр — тайл Сердца (3,3)).
        let mut coordinates = Vec::new();
        for y in 1..=5u16 {
            for x in 1..=5u16 {
                coordinates.push((x, y));
            }
        }
        world.rooms.push(crate::world::RoomInstance {
            room_id: HEART_ROOM_ID,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates,
            owner_id: TARGET_PLAYER,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        let heart = world.push_object(crate::world::WorldObject {
            object_id: OBJECT_HEART_ID,
            owner_id: TARGET_PLAYER,
            position: [3.0, crate::world::FLOOR_HEIGHT, 3.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: Some(crate::movement::Health {
                current: 100,
                maximum: 100,
            }),
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });

        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        // Герой на (9, 5): ближайший тайл комнаты — кольцо (5, 5).
        world.creatures[id.0].pose.position = [9.0, 5.0];

        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("hero");
        assert_eq!(
            creature.heart_attack_target(),
            Some(heart),
            "Сердце берётся целью по достижимому тайлу его комнаты"
        );
        assert_eq!(creature.ai_state(), Some(AiState::Fight));
    }

    /// Копаемая порода и непроходимая скала для `KILL_PLAYER`.
    const DIG_ROCK: u8 = 3;
    const IMPASSABLE: u8 = 4;

    /// `KILL_PLAYER`: герой-лидер на (1, 2), цель — игрок 3. Колонна
    /// x=5..8 — порода; при `crossing` — копаемая на строке y=2
    /// (единственный проход к Сердцу), иначе непроходимая везде.
    /// `decoy` — копаемый карман (2, 2) у героя, никуда не ведущий.
    fn dig_fixture(crossing: bool, decoy: bool) -> (KwdFile, World) {
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![member(
                1,
                1,
                2,
                thing_creature_flag::WILL_FIGHT | thing_creature_flag::LEADER,
                objective::KILL_PLAYER,
                0,
                TARGET_PLAYER,
            )],
            ..HeroParty::default()
        };
        let mut tiles: Vec<Tile> = (0..HEIGHT)
            .flat_map(|y| {
                (0..WIDTH).map(move |x| Tile {
                    terrain_id: if (5..9).contains(&x) {
                        if y == 2 && crossing {
                            DIG_ROCK
                        } else {
                            IMPASSABLE
                        }
                    } else {
                        1
                    },
                    player_id: TARGET_PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            })
            .collect();
        if decoy {
            // Копаемый карман (2, 2) — сосед героя, никуда не ведущий.
            tiles[2 * usize::from(WIDTH) + 2].terrain_id = DIG_ROCK;
        }
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles,
            }),
            terrain_tiles: Some(
                [
                    (
                        1,
                        Terrain {
                            terrain_id: 1,
                            flags: terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                    (
                        DIG_ROCK,
                        Terrain {
                            terrain_id: DIG_ROCK,
                            flags: terrain_flag::SOLID | terrain_flag::DWARF_CAN_DIG_THROUGH,
                            starting_health: 100,
                            max_health: 100,
                            destroyed_type_terrain_id: 1,
                            ..Terrain::default()
                        },
                    ),
                    (
                        IMPASSABLE,
                        Terrain {
                            terrain_id: IMPASSABLE,
                            flags: terrain_flag::SOLID,
                            starting_health: 100,
                            max_health: 100,
                            ..Terrain::default()
                        },
                    ),
                ]
                .into(),
            ),
            creatures: Some([(1, creature_def(1, 2.0))].into_iter().collect()),
            players: Some(
                [(
                    TARGET_PLAYER,
                    Player {
                        player_id: TARGET_PLAYER,
                        ..Player::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::HeroParty(party)]),
            ..KwdFile::default()
        };
        let variable_id = MiscType::DigRockHealth.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value: -300_000.0,
                ..Default::default()
            },
        );
        let world = World::new(&kwd, &[TARGET_PLAYER]).expect("world");
        (kwd, world)
    }

    /// Сердце игрока-цели на (9, 2) с комнатой из одного тайла.
    fn push_dig_heart(world: &mut World) -> crate::world::WorldObjectId {
        world.rooms.push(crate::world::RoomInstance {
            room_id: HEART_ROOM_ID,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(9, 2)],
            owner_id: TARGET_PLAYER,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        world.push_object(crate::world::WorldObject {
            object_id: OBJECT_HEART_ID,
            owner_id: TARGET_PLAYER,
            position: [9.0, crate::world::FLOOR_HEIGHT, 2.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: Some(crate::movement::Health {
                current: 100,
                maximum: 100,
            }),
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        })
    }

    /// `KILL_PLAYER` (F4): герой прокапывает породу по пути, как
    /// `KillPlayer.createSubTasks` — первый шаг плана `GoToTask` к
    /// последней доступной точке, затем `ObjectiveDigTileTask` барьеров
    /// пути по одному; после прохода Сердце берётся целью боя.
    #[test]
    fn kill_player_digs_along_path_and_fights_heart() {
        let (kwd, mut world) = dig_fixture(true, false);
        let heart = push_dig_heart(&mut world);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.creatures[id.0].worker = true;

        // Первый шаг плана — маршрут к последней доступной точке (4, 2).
        world.hero_objective_update(&kwd, id, 0.0);
        assert_eq!(
            world.creature(id).expect("hero")
                .navigation()
                .expect("route")
                .target,
            (4, 2),
            "маршрут — к последней доступной точке перед породой"
        );
        assert_eq!(world.creature(id).expect("hero").heart_attack_target(), None);

        // Прокапывает барьеры пути по одному; на каждом такте — маршрут
        // к следующей точке или удар по ближайшему барьеру.
        let mut time = 0.1;
        for _ in 0..24 {
            let route = world.creature(id).expect("hero").navigation().map(|route| route.target);
            if let Some((x, y)) = route {
                world.creatures[id.0].pose.position = [f32::from(x), f32::from(y)];
                world.creatures[id.0].stop_navigation();
            }
            world.hero_objective_update(&kwd, id, time);
            time += 0.1;
            if world.creature(id).expect("hero").heart_attack_target().is_some() {
                break;
            }
        }

        let creature = world.creature(id).expect("hero");
        assert_eq!(
            creature.heart_attack_target(),
            Some(heart),
            "после прохода Сердце — цель боя"
        );
        assert_eq!(creature.ai_state(), Some(AiState::Fight));
        assert_eq!(
            creature.hero_objective_kind(),
            objective::KILL_PLAYER,
            "бой ведёт боевой автомат, задача остаётся"
        );
        for x in 5..9u16 {
            assert_eq!(
                world.tile(x, 2).expect("tile").terrain_id,
                1,
                "порода на ({x}, 2) прокопана"
            );
        }
        // Непроходимая скала мимо пути не копается.
        for y in [0u16, 1, 3, 4, 5] {
            assert_eq!(
                world.tile(6, y).expect("tile").terrain_id,
                IMPASSABLE,
                "скала мимо пути (6, {y}) не тронута"
            );
        }
    }

    /// `KILL_PLAYER` (F4): непроходимый хвост — пути к Сердцу нет даже
    /// по породе (`wayFound == false`, `getCurrentTask() == null`):
    /// задачи нет, герой не копает и не идёт, вид задачи сохраняется
    /// для повтора.
    #[test]
    fn kill_player_impassable_tail_gives_no_task() {
        let (kwd, mut world) = dig_fixture(false, true);
        let _heart = push_dig_heart(&mut world);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.creatures[id.0].worker = true;

        for step in 0..3 {
            world.hero_objective_update(&kwd, id, f64::from(step) * 0.1);
            let creature = world.creature(id).expect("hero");
            assert_eq!(
                creature.hero_objective_kind(),
                objective::KILL_PLAYER,
                "вид задачи сохранён для повтора"
            );
            assert!(
                creature.navigation().is_none(),
                "маршрута нет: пути к Сердцу нет вовсе"
            );
            assert_eq!(creature.heart_attack_target(), None);
            assert_eq!(
                world.tile(2, 2).expect("tile").terrain_id,
                DIG_ROCK,
                "копаемый карман у героя не бьётся без пути к Сердцу"
            );
        }
    }

    /// `STEAL_GOLD` (F4): точка выхода фиксируется при назначении задачи
    /// (`StolenGold.exit`, `StealGold.java:170`) — повторный побег ведёт
    /// в ту же точку, даже если ближайший портал другой.
    #[test]
    fn steal_gold_escape_repeats_the_same_exit() {
        let (kwd, mut world) = steal_fixture();
        // Геройский портал у самой кучи — ближайший; зафиксированная
        // точка выхода — стартовый тайл вора (1, 1).
        world.rooms.push(crate::world::RoomInstance {
            room_id: HERO_PORTAL_ROOM_ID,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(6, 1)],
            owner_id: crate::world::NEUTRAL_PLAYER_ID,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.creatures[id.0].max_gold = 1000;
        assert_eq!(world.add_gold(&kwd, TARGET_PLAYER, Some((6, 2)), 500), 0);

        // Назначение задачи: выход — координаты вора (1, 1).
        world.hero_objective_update(&kwd, id, 0.0);

        // Кража.
        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);
        assert_eq!(world.creatures[id.0].gold, 250);

        // Побег: маршрут к зафиксированной точке, не к ближайшему порталу.
        world.hero_objective_update(&kwd, id, 0.2);
        assert_eq!(
            world.creature(id).expect("thief")
                .navigation()
                .expect("route")
                .target,
            (1, 1),
            "выход — зафиксированная точка входа вора"
        );

        // Повторный побег из другой точки — в ту же зафиксированную точку.
        world.creatures[id.0].pose.position = [4.0, 2.0];
        world.creatures[id.0].stop_navigation();
        world.hero_objective_update(&kwd, id, 0.3);
        assert_eq!(
            world.creature(id).expect("thief")
                .navigation()
                .expect("route")
                .target,
            (1, 1),
            "повторный побег ведёт в ту же точку"
        );

        // По прибытии вор уходит с золотом.
        world.creatures[id.0].pose.position = [1.0, 1.0];
        world.hero_objective_update(&kwd, id, 0.4);
        assert!(world.creatures[id.0].removed, "вор ушёл из уровня");
        assert_eq!(world.creatures[id.0].gold, 0, "золото унесено");
    }

    /// H7: лидер недееспособен — первый стоящий ведомый получает его
    /// задачу и становится лидером; дальше ведёт уже он.
    #[test]
    fn leader_succession_promotes_follower_with_objective() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let (leader, follower) = (ids[0], ids[1]);

        world.creatures[leader.0].health = None;
        world.hero_objective_update(&kwd, follower, 0.0);

        let promoted = world.creature(follower).expect("follower");
        assert!(promoted.is_party_leader(), "ведомый стал лидером");
        assert_eq!(
            promoted.hero_objective_kind(),
            objective::SEND_TO_ACTION_POINT,
            "задача скопирована с прежнего лидера"
        );
        assert_eq!(promoted.hero_objective_target(), i32::from(ACTION_POINT_ID));
        assert!(
            promoted.navigation().is_some(),
            "новый лидер сразу ведёт задачу (`SEND_TO_ACTION_POINT`)"
        );
        assert!(
            !world.creature(leader).expect("leader").is_party_leader(),
            "прежний лидер флаг потерял"
        );
    }

    /// H7: ведомый партии задачу сам не исполняет (ведёт `FOLLOW`).
    #[test]
    fn follower_does_not_execute_objective() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let follower = ids[1];

        world.hero_objective_update(&kwd, follower, 0.0);

        let creature = world.creature(follower).expect("follower");
        assert_eq!(creature.hero_objective_kind(), objective::KILL_PLAYER);
        assert_eq!(creature.heart_attack_target(), None);
        assert_eq!(creature.attack_target(), None);
        assert!(creature.navigation().is_none());
        assert_eq!(creature.ai_state(), None, "приказов нет: ведёт FOLLOW");
    }

    /// M9: в зафиксированном состоянии боя завершающие действия
    /// задачи не выполняются (прибытие не засчитывается).
    #[test]
    fn objective_update_gated_by_recorded_combat_state() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.creatures[id.0].pose.position = AP_CENTER;
        world.creatures[id.0].recorded_state = Some(AiState::Fight);
        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("hero");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::SEND_TO_ACTION_POINT,
            "в состоянии Fight завершение не засчитывается"
        );
    }

    /// M14: повторный спавн той же вещи — новый экземпляр партии,
    /// `hero_party_id` (id вещи) неизменен.
    #[test]
    fn respawn_allocates_new_party_instance() {
        let (kwd, mut world) = fixture();
        let first = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let second = world.spawn_hero_party(&kwd, party_thing(&kwd));

        let first_instance = world.creature(first[0]).expect("first").party_id();
        let second_instance = world.creature(second[0]).expect("second").party_id();
        assert_eq!(first_instance, Some(1));
        assert_eq!(second_instance, Some(2), "новый экземпляр на каждый спавн");
        assert_eq!(
            world.creature(second[0]).expect("second").hero_party_id(),
            i32::from(PARTY_ID),
            "id вещи партии не меняется"
        );
    }

    /// L16: поля вещи при спавне партии — здоровье %, золото %,
    /// триггер, `DIES_INSTANTLY`, `ACT_AS_DROPPED`.
    #[test]
    fn spawn_applies_member_thing_fields() {
        let (mut kwd, mut world) = fixture();
        // maxGold вида 1 — база процента золота.
        kwd.creatures
            .as_mut()
            .expect("creatures")
            .get_mut(&1)
            .expect("def")
            .attributes
            .max_gold_held = 1000;
        let mut m = member(
            1,
            3,
            3,
            thing_creature_flag::WILL_FIGHT
                | thing_creature_flag::LEADER
                | thing_creature_flag::ACT_AS_DROPPED,
            objective::WAIT,
            0,
            0,
        );
        m.base.initial_health = 50;
        // `goldHeld` — процент от `maxGold` (`Thing.java:250`).
        m.base.gold_held = 50;
        m.base.trigger_id = 42;
        m.flags2 |= thing_creature_flag2::DIES_INSTANTLY;
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![m],
            ..HeroParty::default()
        };

        let ids = world.spawn_hero_party(&kwd, &party);
        assert_eq!(ids.len(), 1);
        let creature = world.creature(ids[0]).expect("hero");
        let health = creature.health.expect("health");
        assert_eq!(health.current, health.maximum / 2, "50% здоровья вещи");
        assert_eq!(creature.gold, 500, "50% от maxGold 1000");
        assert_eq!(creature.trigger_id, Some(42));
        assert!(creature.dies_instantly, "DIES_INSTANTLY из flags2 вещи");
        assert_eq!(
            creature.ai_dropped_at,
            Some(world.game_time),
            "ACT_AS_DROPPED — `SpawnType.DROP`"
        );
        assert_eq!(creature.condition, CreatureCondition::Mobile);
    }

    /// L16: `START_AS_DYING` — существо без сознания, здоровье — такты
    /// умирания, остаток таймера равен полному сроку.
    #[test]
    fn spawn_start_as_dying_lies_unconscious() {
        let (mut kwd, mut world) = fixture();
        kwd.vars.variables.insert(
            MiscType::CreatureDyingStateDurationSeconds.value(),
            MiscVariable {
                variable_id: MiscType::CreatureDyingStateDurationSeconds.value(),
                value: 10.0,
                ..Default::default()
            },
        );
        let mut m = member(
            1,
            3,
            3,
            thing_creature_flag::WILL_FIGHT
                | thing_creature_flag::LEADER
                | thing_creature_flag::START_AS_DYING,
            objective::WAIT,
            0,
            0,
        );
        m.base.initial_health = 100;
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![m],
            ..HeroParty::default()
        };
        world.game_time = 5.0;

        let ids = world.spawn_hero_party(&kwd, &party);
        let creature = world.creature(ids[0]).expect("hero");
        let health = creature.health.expect("health");
        assert_eq!(
            health.current,
            health.maximum / 6,
            "здоровье — остаток тактов умирания"
        );
        assert_eq!(creature.condition, CreatureCondition::Unconscious);
        // Остаток = срок 10 с: since = now + remaining/tps - duration.
        let since = creature.unconscious_since.expect("since");
        let remaining_seconds = f64::from(health.current) / 30.0;
        assert!(
            (since + 10.0 - remaining_seconds - 5.0).abs() < 1e-9,
            "таймер откалиброван от момента спавна: since={since}"
        );
        assert_eq!(creature.ai_dropped_at, None, "PLACE, не DROP");
    }
}
