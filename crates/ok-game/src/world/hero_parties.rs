//! Порт `CreaturesController.spawnHeroParty`
//! (`CreaturesController.java:730-762`), задач `SEND_TO_ACTION_POINT` /
//! `WAIT` (`TaskManager.java:1139-1188`, `CreatureState.java:92-99`), а
//! также `STEAL_GOLD` (`StealGold.java`) и `KILL_CREATURES`
//! (`KillCreatures.java`) из того же `assignObjectiveTask`.
//!
//! Остальные виды этой ветки Java отдельной задачи не получает
//! (`default` в `assignObjectiveTask`: «The other objectives don't give
//! the creature a task of its own»); `DESTROY_ROOMS`, `DESTROY_WALLS`,
//! `STEAL_SPELLS`, `STEAL_MAFUFACTURE_CRATES`, `JAIL_BREAK` и
//! `KILL_PLAYER` здесь исполнены минимально по смыслу вида задачи —
//! см. отклонения в документации каждого метода.
//!
//! Партия живёт на существах: `hero_party_id` и задача героя — поля
//! `WorldCreature` (см. `creatures.rs`), отдельных записей партии в мире
//! не заводится; `WorldHeroParty.created` только отражает факт спавна.

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::{objective, thing_creature_flag, HeroParty};
use ok_assets::kwd::KwdFile;

use super::creatures::good_creature_objective_target;
use super::library::LibraryItem;
use super::{AiState, CreatureOrder, World, WorldCreatureId, WorldObjectId, OBJECT_HEART_ID};
use crate::keeper::GOOD_PLAYER_ID;
use crate::movement::{distance_squared, position_tile};
use crate::navigation::{PathFinder, Point};

/// Прибытие в точку: тот же допуск, что `navigateToAssignedTask` без
/// рабочей позиции (`creatures.rs`: квадрат расстояния < 0.5).
const ARRIVAL_DISTANCE2: f32 = 0.5;

/// Центр тайла в плоскостных координатах существа.
fn tile_center(tile: Point) -> [f32; 2] {
    [f32::from(tile.0), f32::from(tile.1)]
}

impl World {
    /// Порт `CreaturesController.spawnHeroParty(partyId, NONE, position)`:
    /// спавн партии из вещи KWD в позициях её членов.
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
        let mut spawned = Vec::new();
        for (index, member) in party_thing.hero_party_members.iter().enumerate() {
            let position = position.unwrap_or([member.base.pos_x as f32, member.base.pos_y as f32]);
            let Some(id) = self.spawn_creature(
                kwd,
                member.base.creature_id,
                GOOD_PLAYER_ID as u8,
                position,
                member.base.level,
            ) else {
                continue;
            };
            let creature = &mut self.creatures[id.0];
            creature.hero_party_id = i32::from(party_thing.id);
            creature.hero_objective_kind = member.objective;
            creature.hero_objective_target = good_creature_objective_target(member);
            // `Party(partyController.getId())` в Java: здесь тот же id
            // вещи — отдельной нумерации контроллеров партии в порте нет.
            creature.party_id = Some(u32::from(party_thing.id));
            creature.is_leader = leader_index == Some(index);
            // `spawnCreature(GoodCreature)`: без `WILL_FIGHT` — `Peaceful`.
            creature.peaceful = member.base.flags & thing_creature_flag::WILL_FIGHT == 0;
            creature.return_to_hero_lair =
                member.base.flags & thing_creature_flag::RETURN_TO_HERO_LAIR != 0;
            spawned.push(id);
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

    /// Минимальный исполнитель геройских задач: `SEND_TO_ACTION_POINT`
    /// (часть 1a), `STEAL_GOLD` и `KILL_CREATURES` (часть 1b), а также
    /// `DESTROY_ROOMS`/`DESTROY_WALLS`/`STEAL_SPELLS`/
    /// `STEAL_MAFUFACTURE_CRATES`/`JAIL_BREAK`/`KILL_PLAYER`. `WAIT` и
    /// прочие задачи здесь не обрабатываются — для обычных существ с
    /// `NONE` метод выходит сразу.
    pub(super) fn hero_objective_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        match self.creatures[id.0].hero_objective_kind {
            objective::SEND_TO_ACTION_POINT => self.hero_send_to_action_point(kwd, id, time),
            objective::DESTROY_ROOMS => self.hero_destroy_rooms(kwd, id, time),
            objective::DESTROY_WALLS => self.hero_destroy_walls(kwd, id, time),
            objective::STEAL_GOLD => self.hero_steal_gold(kwd, id, time),
            objective::STEAL_SPELLS => self.hero_steal_spells(kwd, id, time),
            objective::STEAL_MAFUFACTURE_CRATES => self.hero_steal_manufacture_crates(kwd, id, time),
            objective::KILL_CREATURES => self.hero_kill_creatures(kwd, id),
            objective::KILL_PLAYER => self.hero_kill_player(kwd, id),
            objective::JAIL_BREAK => self.hero_jail_break(kwd, id, time),
            _ => {}
        }
    }

    /// `SEND_TO_ACTION_POINT`: герой идёт в центр action point по
    /// `hero_objective_target`, по прибытии задача становится `WAIT` и
    /// навигация снимается. `WAIT` ничего не делает, пока задачу не
    /// сменят извне.
    ///
    /// Отклонение от Java: `SendToActionPoint` после `waitDelay` ставит
    /// целью `nextWaypointId`; здесь путь по точкам и ожидание не
    /// моделируются — прибытие сразу завершает задачу `WAIT`.
    fn hero_send_to_action_point(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let creature = &self.creatures[id.0];
        let target = creature.hero_objective_target;
        if target == 0 {
            // Как `CreatureState`: дальше идти некуда, стоит на месте.
            return;
        }
        let Some(ap) = self
            .action_points
            .iter()
            .find(|ap| i32::from(ap.id) == target)
        else {
            // `TaskManager`: точки нет — задачи нет (Java пишет ошибку).
            return;
        };
        let center = [
            (ap.start_x + ap.end_x) as f32 / 2.0,
            (ap.start_y + ap.end_y) as f32 / 2.0,
        ];
        if distance_squared(creature.pose.position, center) < ARRIVAL_DISTANCE2 {
            let creature = &mut self.creatures[id.0];
            creature.stop_navigation();
            creature.hero_objective_kind = objective::WAIT;
            return;
        }
        if creature.navigation().is_some() {
            // Уже идёт к точке (или к двери на пути): маршрут не строим заново.
            return;
        }
        let order = self.navigate_creature_to_work(kwd, id, center, None, None, time);
        if order == CreatureOrder::AtWorkPosition {
            let creature = &mut self.creatures[id.0];
            creature.stop_navigation();
            creature.hero_objective_kind = objective::WAIT;
        }
    }

    /// `STEAL_GOLD` (`StealGold.java`, назначение — `TaskManager.java:1170-1172`):
    /// вор идёт к ближайшей достижимой куче золота Сокровищниц игрока-цели
    /// (`hero_objective_target`; золото Сердца не трогается), на месте
    /// забирает золото, и задача завершается.
    ///
    /// Отклонения от Java: после кражи вор там же останавливается в
    /// `WAIT`, а не бежит к точке входа с меткой `StolenGold` для удаления
    /// из уровня (`StealGold.executeTask` + `TaskManager.removeEscapedThieves`):
    /// точки входа в порте не хранится, а поля существа здесь не добавить.
    /// Если красть нечего или цель — сам вор, задача не назначается, как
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
        let center = |tile: Point| [f32::from(tile.0), f32::from(tile.1)];
        gold_tiles.sort_by(|&a, &b| {
            distance_squared(position, center(a))
                .partial_cmp(&distance_squared(position, center(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        if let Some(&tile) = gold_tiles
            .iter()
            .find(|&&tile| distance_squared(position, center(tile)) < ARRIVAL_DISTANCE2)
        {
            self.hero_steal_gold_at(id, target, tile);
            return;
        }
        if self.creatures[id.0].navigation().is_some() {
            // Уже идёт к выбранной куче: маршрут не строим заново.
            return;
        }
        let Some(hero_tile) = position_tile(position) else {
            return;
        };
        // `StealGold.findGoldTile`: ближайшая куча, до которой есть путь.
        let creature = &self.creatures[id.0];
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let Some(&tile) = gold_tiles
            .iter()
            .find(|&&tile| pathfinder.is_reachable(hero_tile, tile))
        else {
            return;
        };
        drop(pathfinder);
        if self.navigate_creature_to_work(kwd, id, center(tile), None, None, time)
            == CreatureOrder::AtWorkPosition
        {
            self.hero_steal_gold_at(id, target, tile);
        }
    }

    /// `StealGold.steal`: вор просит всё, что может унести
    /// (`maxGold - gold`), хранитель теряет всё взятое, а вор удерживает
    /// только половину (`taken / 2`). Затем задача завершается (`WAIT`,
    /// см. отклонение в `hero_steal_gold`).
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
        creature.hero_objective_kind = objective::WAIT;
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
    /// Отклонения от Java: когда существ игрока-цели не осталось,
    /// `KillCreatures.create` ставит целью Сердце (`KillPlayer`); здесь
    /// задача завершается `WAIT` (объём части 1a/1b), Сердце как цель
    /// подхватит обычный боевой автомат, если увидит. Невидимых и
    /// убегающих врагов не выбираем, как отсев в `getAttackTarget`.
    fn hero_kill_creatures(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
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
        candidates.sort_by(|&a, &b| {
            distance_squared(position, self.creatures[a.0].pose.position)
                .partial_cmp(&distance_squared(position, self.creatures[b.0].pose.position))
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // `KillCreatures.findPrey`: ближайшая добыча, до которой есть путь.
        let prey = position_tile(position).and_then(|hero_tile| {
            let creature = &self.creatures[id.0];
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            candidates.iter().copied().find(|&candidate| {
                position_tile(self.creatures[candidate.0].pose.position)
                    .is_some_and(|tile| pathfinder.is_reachable(hero_tile, tile))
            })
        });

        let creature = &mut self.creatures[id.0];
        match prey {
            Some(prey) => {
                creature.attack_target = Some(prey);
                creature.heart_attack_target = None;
                // Прямую установку поля, как в боевой паре `battles.rs`:
                // `change_state` здесь недоступен (нет def/rng).
                creature.ai_state = Some(AiState::Fight);
            }
            None => {
                // Добычи не осталось: задача завершена.
                creature.attack_target = None;
                creature.stop_navigation();
                creature.hero_objective_kind = objective::WAIT;
            }
        }
    }

    /// Добыча `KILL_CREATURES`: живое (не недееспособное) существо
    /// игрока-цели (`KillCreatures.isValid`/`isAlive`); невидимых и
    /// убегающих боевой автомат всё равно сбросит (`getAttackTarget`).
    fn is_kill_prey(&self, id: WorldCreatureId, prey: WorldCreatureId, target: u8) -> bool {
        let Some(prey_creature) = self.creatures.get(prey.0) else {
            return false;
        };
        prey != id
            && prey_creature.owner_id == target
            && !prey_creature.is_incapacitated()
            && prey_creature.invisible.is_none()
            && prey_creature.recorded_state != Some(AiState::Flee)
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

    /// Задача героя завершена: навигация снята, вид задачи — `WAIT`.
    fn hero_complete_objective(&mut self, id: WorldCreatureId) {
        let creature = &mut self.creatures[id.0];
        creature.stop_navigation();
        creature.hero_objective_kind = objective::WAIT;
    }

    /// Первый из тайлов-целей, до которого от героя есть путь
    /// (`StealGold.findGoldTile`/`KillCreatures.findPrey`: ближайшая
    /// достижимая цель).
    fn hero_first_reachable_tile(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        tiles: &[Point],
    ) -> Option<Point> {
        let creature = &self.creatures[id.0];
        let hero_tile = position_tile(creature.pose.position)?;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        tiles
            .iter()
            .copied()
            .find(|&tile| pathfinder.is_reachable(hero_tile, tile))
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

    /// Выбор цели среди уже отсортированных по расстоянию тайлов:
    /// герой на тайле цели (или маршрут к ней только что завершился) —
    /// индекс цели; герой уже идёт по маршруту — `None`, маршрут не
    /// строится заново, как в `hero_steal_gold`.
    fn hero_candidate_index(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        tiles: &[Point],
        time: f64,
    ) -> Option<usize> {
        let position = self.creatures[id.0].pose.position;
        if let Some(index) = tiles
            .iter()
            .position(|&tile| distance_squared(position, tile_center(tile)) < ARRIVAL_DISTANCE2)
        {
            return Some(index);
        }
        if self.creatures[id.0].navigation().is_some() {
            return None;
        }
        let tile = self.hero_first_reachable_tile(kwd, id, tiles)?;
        if self.hero_go_to_tile(kwd, id, tile, None, time) {
            return tiles.iter().position(|&candidate| candidate == tile);
        }
        None
    }

    /// `DESTROY_ROOMS`: герой идёт к ближайшему достижимому тайлу
    /// ближайшей комнаты игрока-цели и бьёт по нему каждый такт
    /// (`applyClaimTile` с существом — тот же путь урона по комнате,
    /// что у `ClaimTileTask`: `damageRoom` делит урон по всем тайлам
    /// комнаты, тайл на нуле здоровья захватывает комнату).
    ///
    /// Отклонения от Java: отдельной задачи `DESTROY_ROOMS` в
    /// `assignObjectiveTask` нет (существо шло обычным автоматом);
    /// комната Сердца Подземелья исключена — Сердце как объект ведёт
    /// боевой автомат (`KILL_PLAYER`), а не захват тайлов. Когда
    /// комнат игрока-цели не осталось, задача завершается `WAIT`,
    /// как исчерпанная добыча у `KILL_CREATURES`; недостижимые
    /// комнаты задачу не снимают — герой попробует снова позже.
    /// Время замаха не моделируется: одно применение `applyClaimTile`
    /// за такт задачи (порция — за тик, как скорость работы в
    /// `TileWork.perSwing`).
    fn hero_destroy_rooms(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let Some((owner, target)) = self.hero_enemy_player(id) else {
            self.hero_complete_objective(id);
            return;
        };
        let position = self.creatures[id.0].pose.position;
        let mut tiles: Vec<Point> = Vec::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.owner_id != target
                || room.destroyed
                || self.is_dungeon_heart_room(kwd, index as u32)
            {
                continue;
            }
            tiles.extend(room.coordinates.iter().copied());
        }
        if tiles.is_empty() {
            self.hero_complete_objective(id);
            return;
        }
        tiles.sort_by(|&a, &b| {
            distance_squared(position, tile_center(a))
                .partial_cmp(&distance_squared(position, tile_center(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if let Some(index) = self.hero_candidate_index(kwd, id, &tiles, time) {
            let tile = tiles[index];
            self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
        }
    }

    /// `DESTROY_WALLS`: герой находит ближайшую достижимую стену
    /// (сплошной владеемый тайл с `DWARF_CAN_DIG_THROUGH` или
    /// `ATTACKABLE` — условие `ObjectiveDigTileTask.isTileToDig`),
    /// встаёт на соседний открытый тайл лицом к ней и бьёт по ней
    /// каждый такт (`damageTile`); разрушенная стена выбирает
    /// следующую, задача завершается `WAIT`, когда стен не осталось.
    ///
    /// Отклонения от Java: отдельной задачи `DESTROY_WALLS` в
    /// `assignObjectiveTask` нет, а `ObjectiveDigTileTask` там
    /// работает только на пути `KillPlayer` к Сердцу и только для
    /// рабочих; здесь герой бьёт стены сам, без цели-игрока —
    /// стены любого чужого владельца, с игроком-целью — его стены.
    /// Копания сквозь скалу на пути к стене нет, как нет и времени
    /// замаха (одно применение `damageTile` за такт задачи).
    /// Недостижимые стены задачу не снимают.
    fn hero_destroy_walls(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let (owner, target_raw, position) = {
            let creature = &self.creatures[id.0];
            (
                creature.owner_id,
                creature.hero_objective_target,
                creature.pose.position,
            )
        };
        let target = u8::try_from(target_raw)
            .ok()
            .filter(|&target| target != 0 && target != owner);

        // Пары (стена, место, откуда по ней бить): открытый сосед.
        let mut candidates: Vec<(Point, Point)> = Vec::new();
        for y in 0..self.height {
            for x in 0..self.width {
                let Some(tile) = self.tile(x, y) else {
                    continue;
                };
                if tile.owner_id == owner || target.is_some_and(|target| tile.owner_id != target)
                {
                    continue;
                }
                let Some(terrain) = self.terrain(kwd, tile) else {
                    continue;
                };
                if !terrain.has_flag(terrain_flag::SOLID)
                    || !terrain.has_flag(terrain_flag::OWNABLE)
                    || !(terrain.has_flag(terrain_flag::DWARF_CAN_DIG_THROUGH)
                        || terrain.has_flag(terrain_flag::ATTACKABLE))
                {
                    continue;
                }
                for (dx, dy) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
                    let (Ok(side_x), Ok(side_y)) = (
                        u16::try_from(i32::from(x) + dx),
                        u16::try_from(i32::from(y) + dy),
                    ) else {
                        continue;
                    };
                    let Some(side) = self.tile(side_x, side_y) else {
                        continue;
                    };
                    if self
                        .terrain(kwd, side)
                        .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID))
                    {
                        continue;
                    }
                    candidates.push(((x, y), (side_x, side_y)));
                }
            }
        }
        if candidates.is_empty() {
            self.hero_complete_objective(id);
            return;
        }
        candidates.sort_by(|&(_, a), &(_, b)| {
            distance_squared(position, tile_center(a))
                .partial_cmp(&distance_squared(position, tile_center(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        if let Some(&(wall, _)) = candidates.iter().find(|&&(_, side)| {
            distance_squared(position, tile_center(side)) < ARRIVAL_DISTANCE2
        }) {
            let _ = self.damage_tile(kwd, wall.0, wall.1, owner);
            return;
        }
        if self.creatures[id.0].navigation().is_some() {
            return;
        }
        let sides: Vec<Point> = candidates.iter().map(|&(_, side)| side).collect();
        let Some(side) = self.hero_first_reachable_tile(kwd, id, &sides) else {
            return;
        };
        let Some(&(wall, _)) = candidates.iter().find(|&&(_, candidate)| candidate == side)
        else {
            return;
        };
        if self.hero_go_to_tile(kwd, id, side, Some(wall), time) {
            let _ = self.damage_tile(kwd, wall.0, wall.1, owner);
        }
    }

    /// `STEAL_SPELLS`: герой идёт к ближайшей достижимой книге
    /// заклинаний (`SpellBook` на полках Библиотек игрока-цели),
    /// на месте снимает её с полки и уносит с собой, задача
    /// завершается.
    ///
    /// Отклонения от Java: отдельной задачи в
    /// `assignObjectiveTask` нет, а носителя украденного в порте
    /// нет — как у `STEAL_GOLD` (часть 1b), герой останавливается
    /// в `WAIT` на месте кражи, книга из мира убирается.
    /// Если книг нет или цель — сам вор, задача не назначается,
    /// как `getCurrentTask() == null` у `StealGold`, и герой
    /// попробует снова позже.
    fn hero_steal_spells(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let Some((_, target)) = self.hero_enemy_player(id) else {
            return;
        };
        let position = self.creatures[id.0].pose.position;
        // (комната, книга, тайл книги)
        let mut candidates: Vec<(u32, WorldObjectId, Point)> = Vec::new();
        for (&room_index, storage) in &self.libraries {
            let Some(room) = self.rooms.get(room_index as usize) else {
                continue;
            };
            if room.owner_id != target || room.destroyed {
                continue;
            }
            for object_id in storage.stored_objects() {
                let Some(object) = self.object(object_id) else {
                    continue;
                };
                if !matches!(object.library_item, Some(LibraryItem::SpellBook { .. })) {
                    continue;
                }
                let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                    continue;
                };
                candidates.push((room_index, object_id, tile));
            }
        }
        if candidates.is_empty() {
            return;
        }
        candidates.sort_by(|&(_, _, a), &(_, _, b)| {
            distance_squared(position, tile_center(a))
                .partial_cmp(&distance_squared(position, tile_center(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let tiles: Vec<Point> = candidates.iter().map(|&(_, _, tile)| tile).collect();
        if let Some(index) = self.hero_candidate_index(kwd, id, &tiles, time) {
            let (room_index, object_id, _) = candidates[index];
            let _ = self.release_library_item(room_index, object_id);
            if object_id.0 < self.objects.len() {
                self.objects[object_id.0] = None;
            }
            self.hero_complete_objective(id);
        }
    }

    /// `STEAL_MAFUFACTURE_CRATES` (в Java пишется именно так):
    /// герой идёт к ближайшему достижимому ящику, лежащему в
    /// Мастерской игрока-цели (не поднятому рабочим), на месте
    /// забирает его, задача завершается.
    ///
    /// Отклонения те же, что у `STEAL_SPELLS`: отдельной задачи в
    /// Java нет, носителя в порте нет — герой останавливается в
    /// `WAIT`, ящик из мастерской и мира убирается. Нет ящиков —
    /// задача не назначается и попробует снова позже.
    fn hero_steal_manufacture_crates(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let Some((_, target)) = self.hero_enemy_player(id) else {
            return;
        };
        let position = self.creatures[id.0].pose.position;
        // (комната, слот ящика, объект, тайл объекта)
        let mut candidates: Vec<(u32, usize, WorldObjectId, Point)> = Vec::new();
        for (&room_index, storage) in &self.workshops {
            let Some(room) = self.rooms.get(room_index as usize) else {
                continue;
            };
            if room.owner_id != target || room.destroyed {
                continue;
            }
            for (slot, krate) in storage.crates.iter().enumerate() {
                if krate.hauled_by.is_some() {
                    continue;
                }
                let Some(object) = self.object(krate.object) else {
                    continue;
                };
                let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                    continue;
                };
                candidates.push((room_index, slot, krate.object, tile));
            }
        }
        if candidates.is_empty() {
            return;
        }
        candidates.sort_by(|&(_, _, _, a), &(_, _, _, b)| {
            distance_squared(position, tile_center(a))
                .partial_cmp(&distance_squared(position, tile_center(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let tiles: Vec<Point> = candidates.iter().map(|&(_, _, _, tile)| tile).collect();
        if let Some(index) = self.hero_candidate_index(kwd, id, &tiles, time) {
            let (room_index, slot, object_id, _) = candidates[index];
            if let Some(storage) = self.workshops.get_mut(&room_index) {
                if slot < storage.crates.len() {
                    storage.crates.remove(slot);
                }
            }
            if object_id.0 < self.objects.len() {
                self.objects[object_id.0] = None;
            }
            self.hero_complete_objective(id);
        }
    }

    /// `JAIL_BREAK`: герой идёт к ближайшему достижимому пленнику
    /// в Тюрьмах игрока-цели и на месте освобождает всех пленников
    /// этой тюрьмы (`releasePrisoners`), задача завершается.
    ///
    /// Отклонения от Java: отдельной задачи в
    /// `assignObjectiveTask` нет; освобождённые пленники остаются
    /// на месте (своего владельца и состояния `IDLE` им возвращает
    /// сам `release_prisoners`), герой останавливается в `WAIT`.
    /// Нет пленников — задача не назначается и попробует снова
    /// позже, как у `StealGold` без золота.
    fn hero_jail_break(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let Some((_, target)) = self.hero_enemy_player(id) else {
            return;
        };
        let position = self.creatures[id.0].pose.position;
        // (комната тюрьмы, тайл пленника)
        let mut candidates: Vec<(u32, Point)> = Vec::new();
        for (&room_index, storage) in &self.prisons {
            let Some(room) = self.rooms.get(room_index as usize) else {
                continue;
            };
            if room.owner_id != target || room.destroyed || !Self::is_prison_room(kwd, room) {
                continue;
            }
            candidates.extend(
                storage
                    .prisoners
                    .iter()
                    .map(|&(_, tile)| (room_index, tile)),
            );
        }
        if candidates.is_empty() {
            return;
        }
        candidates.sort_by(|&(_, a), &(_, b)| {
            distance_squared(position, tile_center(a))
                .partial_cmp(&distance_squared(position, tile_center(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let tiles: Vec<Point> = candidates.iter().map(|&(_, tile)| tile).collect();
        if let Some(index) = self.hero_candidate_index(kwd, id, &tiles, time) {
            let room_index = candidates[index].0;
            self.release_prisoners(room_index);
            self.hero_complete_objective(id);
        }
    }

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
    /// `TaskManager.java:1157-1163`): герой идёт на Сердце
    /// игрока-цели. Этот метод выбирает цель — бой ведёт
    /// `fight_update` через `heart_attack_target` + `AiState::Fight`
    /// (поле и автомат Сердца уже есть, `combat.rs`); цель годна,
    /// пока Сердце живо, а боевой автомат её не сменил.
    ///
    /// Отклонения от Java: спланированного по пути к Сердцу набора
    /// подзадач с копанием стен (`KillPlayer.createSubTasks` +
    /// `ObjectiveDigTileTask`) здесь нет — Сердце выбирается,
    /// когда от героя достижим его тайл или соседний (иначе, как
    /// `wayFound == false` и `getCurrentTask() == null` в Java,
    /// задачи нет и герой попробует снова позже; вид задачи при
    /// этом сохраняется, а не завершается `WAIT`). Мирных героев
    /// и существ без боевого стиля Сердце не берётся, как в
    /// `isHeartToAttack`; союзы и прочие условия годности
    /// свежевыбранного Сердца пересматривает `getAttackTarget`.
    fn hero_kill_player(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let Some((_, target)) = self.hero_enemy_player(id) else {
            return;
        };
        let (creature_id, peaceful, current, position) = {
            let creature = &self.creatures[id.0];
            (
                creature.creature_id,
                creature.peaceful,
                creature.heart_attack_target,
                creature.pose.position,
            )
        };
        if peaceful {
            return;
        }
        if kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature_id))
            .is_some_and(|def| def.fight_style == 0)
        {
            return;
        }

        // Выбранное Сердце ещё живо — не вмешиваемся: состояние боя
        // ведёт боевой автомат.
        if current.is_some_and(|heart| self.hero_heart_target(target, heart)) {
            return;
        }

        // Сердца игрока-цели по расстоянию до его тайла.
        let mut hearts: Vec<(WorldObjectId, Point)> = Vec::new();
        for (heart, object) in self.objects() {
            if self.hero_heart_target(target, heart) {
                if let Some(tile) = position_tile([object.position[0], object.position[2]]) {
                    hearts.push((heart, tile));
                }
            }
        }
        hearts.sort_by(|&(_, a), &(_, b)| {
            distance_squared(position, tile_center(a))
                .partial_cmp(&distance_squared(position, tile_center(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // Ближайшее Сердце, к тайлу которого (или к соседу) есть путь.
        let mut found = None;
        if let Some(hero_tile) = position_tile(position) {
            let creature = &self.creatures[id.0];
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            for &(heart, tile) in &hearts {
                let reachable = (-1..=1).any(|dy| {
                    (-1..=1).any(|dx| {
                        let (Ok(x), Ok(y)) = (
                            u16::try_from(i32::from(tile.0) + dx),
                            u16::try_from(i32::from(tile.1) + dy),
                        ) else {
                            return false;
                        };
                        pathfinder.is_reachable(hero_tile, (x, y))
                    })
                });
                if reachable {
                    found = Some(heart);
                    break;
                }
            }
        }

        let creature = &mut self.creatures[id.0];
        match found {
            Some(heart) => {
                creature.attack_target = None;
                creature.heart_attack_target = Some(heart);
                // Прямую установку поля, как в `hero_kill_creatures`:
                // `change_state` здесь недоступен (нет rng).
                creature.ai_state = Some(AiState::Fight);
            }
            None => {
                // Сердца нет или до него нет пути: задачи нет,
                // вид `KILL_PLAYER` сохраняется для повтора.
                creature.attack_target = None;
                creature.heart_attack_target = None;
            }
        }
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
    use crate::triggers_logic::{TriggerEvent, TriggerSystem};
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
        assert_eq!(leader.party_id(), Some(u32::from(PARTY_ID)));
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

        // Прибытие (в игре герой доходит сам; здесь — телепорт в точку).
        world.creatures[id.0].pose.position = AP_CENTER;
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
    /// месте забирает половину от взятого (хранитель теряет всё), задача
    /// завершается `WAIT` (`StealGold.steal` + завершение части 1a).
    #[test]
    fn steal_gold_navigates_then_takes_half_and_waits() {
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
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
        assert_eq!(
            creature.gold, 250,
            "вор уносит половину из взятых 500, как `StealGold.steal`"
        );
        assert_eq!(world.treasury(room).unwrap().used_capacity(), 0);
        assert_eq!(world.keeper(TARGET_PLAYER).unwrap().gold(), 0);

        // WAIT: повторно не крадёт.
        world.hero_objective_update(&kwd, id, 0.2);
        assert_eq!(world.creature(id).expect("thief").gold, 250);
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
    /// следующую, без добычи — `WAIT` (`KillCreatures.findPrey`).
    #[test]
    fn kill_creatures_acquires_nearest_then_reacquires_then_waits() {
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

        // Существ цели не осталось — задача завершена, без падений.
        world.creatures[far.0].health = None;
        world.hero_objective_update(&kwd, id, 0.2);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert_eq!(creature.attack_target(), None);
    }

    /// `KILL_CREATURES` без существ игрока-цели: сразу `WAIT`.
    #[test]
    fn kill_creatures_without_enemies_waits() {
        let (kwd, mut world) = kill_fixture(false);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.hero_objective_update(&kwd, id, 0.0);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert_eq!(creature.attack_target(), None);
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

    /// `DESTROY_ROOMS`: герой идёт к комнате игрока-цели, на месте
    /// бьёт по её тайлам (`applyClaimTile`), комната переходит к
    /// нему; другой комнаты цели нет — задача завершается `WAIT`.
    #[test]
    fn destroy_rooms_damages_enemy_room_then_waits() {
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
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::DESTROY_ROOMS);
        assert_eq!(
            creature.navigation().expect("route").target,
            (6, 2),
            "маршрут ведёт к ближайшему тайлу комнаты цели"
        );

        // На тайле комнаты: каждый такт — порция урона по комнате.
        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);
        assert_eq!(
            world.rooms[room_index as usize].owner_id, TARGET_PLAYER,
            "первая порция комнату ещё не захватывает"
        );
        for step in 0..10 {
            if world.creature(id).expect("hero").hero_objective_kind() == objective::WAIT {
                break;
            }
            world.hero_objective_update(&kwd, id, 0.2 + f64::from(step) * 0.1);
        }
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert_ne!(
            world.rooms[room_index as usize].owner_id, TARGET_PLAYER,
            "комната захвачена уроном героя (owner — сторона героя)"
        );
    }

    /// `DESTROY_WALLS`: герой идёт к стене игрока-цели, встаёт
    /// рядом и разрушает её (`damageTile`); стен не осталось —
    /// задача завершается `WAIT`.
    #[test]
    fn destroy_walls_breaks_enemy_wall_then_waits() {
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

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::DESTROY_WALLS);
        assert_eq!(
            creature.navigation().expect("route").target,
            (4, 2),
            "маршрут ведёт на открытый тайл рядом со стеной"
        );

        // Рядом со стеной герой бьёт по ней, пока террейн не сменится полом.
        world.creatures[id.0].pose.position = [4.0, 2.0];
        for step in 0..10 {
            if world.creature(id).expect("hero").hero_objective_kind() == objective::WAIT {
                break;
            }
            world.hero_objective_update(&kwd, id, 0.1 + f64::from(step) * 0.1);
        }
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert_eq!(
            world.tile(5, 2).expect("wall tile").terrain_id, 1,
            "стена разрушена в пол"
        );
    }

    /// `STEAL_SPELLS`: герой идёт к книге заклинаний Библиотеки
    /// игрока-цели, на месте снимает её с полки и уносит
    /// (объект из мира исчезает), задача завершается `WAIT`.
    #[test]
    fn steal_spells_takes_book_from_enemy_library_then_waits() {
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
            library_item: Some(LibraryItem::SpellBook {
                kind: ResearchableType::Spell,
                id: 1,
            }),
            loose_gold: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });
        assert!(world.store_library_item(room_index, book, Some((6, 2))));

        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("thief");
        assert_eq!(creature.hero_objective_kind(), objective::STEAL_SPELLS);
        assert_eq!(
            creature.navigation().expect("route").target,
            (6, 2),
            "маршрут ведёт к полке с книгой в Библиотеке цели"
        );

        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("thief");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
        assert!(world.object(book).is_none(), "книгу унесли");
        assert_eq!(
            world.library(room_index).expect("library").used_capacity(),
            0,
            "полка в Библиотеке цели пуста"
        );
    }

    /// `STEAL_MAFUFACTURE_CRATES`: герой идёт к ящику в Мастерской
    /// игрока-цели, на месте забирает его (ящик и его объект
    /// исчезают), задача завершается `WAIT`.
    #[test]
    fn steal_manufacture_crates_takes_crate_from_enemy_workshop_then_waits() {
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

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("thief");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::STEAL_MAFUFACTURE_CRATES
        );
        assert_eq!(
            creature.navigation().expect("route").target,
            (6, 2),
            "маршрут ведёт к ящику в Мастерской цели"
        );

        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("thief");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
        assert!(world.object(krate).is_none(), "ящик унесли");
        assert!(
            world.workshops[&room_index].crates.is_empty(),
            "в Мастерской цели ящиков не осталось"
        );
    }

    /// `JAIL_BREAK`: герой идёт к пленнику Тюрьмы игрока-цели, на
    /// месте освобождает всех пленников (`release_prisoners`),
    /// задача завершается `WAIT`.
    #[test]
    fn jail_break_frees_prisoners_then_waits() {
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

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::JAIL_BREAK);
        assert_eq!(
            creature.navigation().expect("route").target,
            (6, 2),
            "маршрут ведёт к тайлу пленника в Тюрьме цели"
        );

        world.creatures[id.0].pose.position = [6.0, 2.0];
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
        let prisoner = world.creature(prisoner).expect("prisoner");
        assert!(
            !prisoner.is_imprisoned(),
            "пленник освобождён (`releasePrisoners`)"
        );
        assert_eq!(prisoner.owner_id, TARGET_PLAYER);
        assert_eq!(world.prison_prisoner_count(room_index), 0);
    }

    /// `KILL_PLAYER`: герой берёт Сердце игрока-цели целью боя
    /// (`heart_attack_target` + `Fight`, бой ведёт боевой автомат);
    /// Сердце погибло — цель снята, вид задачи сохраняется
    /// (`KillPlayer.isTargetPresent` ложно — задачи нет).
    #[test]
    fn kill_player_targets_enemy_heart_then_clears_when_destroyed() {
        let (mut kwd, mut world) = room_objective_fixture(
            objective::KILL_PLAYER,
            1,
            "Lair",
            6,
            &[],
            [0; 8],
            &[],
            vec![],
        );
        // Герой — боец: боевой стиль в определении вида 1.
        kwd.creatures
            .as_mut()
            .expect("creatures")
            .get_mut(&1)
            .expect("creature def")
            .fight_style = 1;
        let heart = world.push_object(crate::world::WorldObject {
            object_id: OBJECT_HEART_ID,
            owner_id: TARGET_PLAYER,
            position: [6.0, crate::world::FLOOR_HEIGHT, 2.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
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
            Trigger::Action(TriggerAction {
                common: common(9, 255, 0, 0, &[("textId", 42)]),
                action_type: action_type::DISPLAY_TEXT_STRING,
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
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::DisplayTextString {
                text_id: 42,
                trigger_id: 9,
            }]
        );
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
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::DisplayTextString {
                text_id: 42,
                trigger_id: 9,
            }]
        );
    }
}
