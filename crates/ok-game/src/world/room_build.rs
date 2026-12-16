//! Порт `RoomActionQueue` и серверной части `GameWorldController.build`/
//! `sell`: заявки игрока раскладываются на волны диагоналей, каждая волна
//! строит или продаёт свои тайлы в том же такте логики.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::KwdFile;

use super::{AiState, World};
use crate::navigation::Point;

/// Заявка выбора тайлов: рамка и вид действия.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomSelection {
    pub start: (i32, i32),
    pub end: (i32, i32),
    pub kind: RoomSelectionKind,
}

/// Что делает заявка: строит комнату или продаёт.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomSelectionKind {
    Build { room_id: u8 },
    Sell,
}

impl RoomSelection {
    pub fn build(start: (i32, i32), end: (i32, i32), room_id: u8) -> Self {
        Self {
            start,
            end,
            kind: RoomSelectionKind::Build { room_id },
        }
    }

    pub fn sell(start: (i32, i32), end: (i32, i32)) -> Self {
        Self {
            start,
            end,
            kind: RoomSelectionKind::Sell,
        }
    }
}

/// Активная заявка с подготовленным замыканием волны.
struct ActiveSelection {
    selection: RoomSelection,
    width: i32,
    height: i32,
    wave: i32,
    /// Прямоугольник уже проверен (`prepare`) и помечен (для стройки).
    prepared: bool,
    /// Java `placement.plots()`: проверенные при подготовке тайлы стройки.
    /// Волна строит только тайлы из этого набора и повторно проверяет каждый
    /// на `isConstructionBlocked` («Queued tiles can have changed ownership,
    /// terrain or occupants»).
    plots: Vec<Point>,
    /// Java `placementAnnounced` из `Consumer`: `ROOM_TILES_LAID` приходит
    /// один раз на всю закладку, а не на каждую волну.
    placement_announced: bool,
    /// `changedTiles` Java: построенные волнами тайлы, по которым в конце
    /// рассылается `onRoomSelectionComplete` (сброс задач существ).
    changed: Vec<Point>,
}

/// Порт `RoomActionQueue`: входящие заявки и активные выборы.
///
/// В Java подготовка (`prepareRoomBuild`) возвращает `Consumer` или
/// `null`; здесь подготовка делается один раз на первой волне, а состояние
/// (выбранные тайлы для стройки) лежит в `World`.
#[derive(Default)]
pub(super) struct RoomActionQueue {
    incoming: Vec<RoomSelection>,
    active: Vec<ActiveSelection>,
}

impl RoomActionQueue {
    pub fn add(&mut self, selection: RoomSelection) {
        self.incoming.push(selection);
    }


    /// `RoomActionQueue.clear`: очередь сбрасывается при конце игры.
    #[allow(dead_code)] // Вызывается, когда игра закончится (ещё не подключено).
    pub fn clear(&mut self) {
        self.incoming.clear();
        self.active.clear();
    }

    fn take_incoming(&mut self) {
        // Java: сначала забрать все входящие, затем обходить активные.
        for selection in std::mem::take(&mut self.incoming) {
            self.active.push(ActiveSelection {
                width: (selection.start.0 - selection.end.0).abs(),
                height: (selection.start.1 - selection.end.1).abs(),
                selection,
                wave: 0,
                prepared: false,
                plots: Vec::new(),
                placement_announced: false,
                changed: Vec::new(),
            });
        }
    }

    /// `Selection.nextWave`: тайлы диагонали `wave` от `end` к `start`.
    fn next_wave(request: &mut ActiveSelection) -> Vec<(i32, i32)> {
        let mut tiles = Vec::new();
        let (start, end) = (request.selection.start, request.selection.end);
        let dx = start.0.cmp(&end.0) as i32;
        let dy = start.1.cmp(&end.1) as i32;
        let (width, height, wave) = (request.width, request.height, request.wave);
        let mut x_distance = 0.max(wave - height);
        while x_distance <= width.min(wave) {
            tiles.push((end.0 + dx * x_distance, end.1 + dy * (wave - x_distance)));
            x_distance += 1;
        }
        request.wave += 1;
        tiles
    }
}

impl World {
    /// Принять готовую заявку (клиентская часть собирает её в `LevelSimulation`).
    pub fn queue_room_selection(&mut self, selection: RoomSelection) {
        self.room_actions.add(selection);
    }

    /// Порт `GameWorldController.build`: заявка на стройку комнаты.
    pub fn queue_room_build(&mut self, start: (i32, i32), end: (i32, i32), room_id: u8) {
        self.room_actions.add(RoomSelection::build(start, end, room_id));
    }

    /// Порт `GameWorldController.sell`: заявка на продажу рамки.
    pub fn queue_room_sell(&mut self, start: (i32, i32), end: (i32, i32)) {
        self.room_actions.add(RoomSelection::sell(start, end));
    }

    /// Порт `GameWorldController.processRoomActions` (каждый такт логики).
    pub(super) fn process_room_actions(&mut self, kwd: &KwdFile) {
        self.room_actions.take_incoming();
        let mut completed = Vec::new();
        let mut index = 0;
        while index < self.room_actions.active.len() {
            let mut request = self.room_actions.active.remove(index);
            let done = self.process_room_action_wave(kwd, &mut request);
            if done {
                completed.push(request);
            } else {
                self.room_actions.active.insert(index, request);
                index += 1;
            }
        }
        // `notifyOnRoomSelectionComplete` → `TaskManager.resetCreatures`
        // игрока, чья заявка завершилась (в порте заявки принимает только
        // локальный игрок). Пустой список изменённых тайлов не уведомляет.
        let player_id = self.local_player();
        for request in completed {
            if !request.changed.is_empty() {
                self.reset_creatures(player_id);
            }
        }
    }

    /// Одна волна заявки. `true` — выбор закончен.
    fn process_room_action_wave(&mut self, kwd: &KwdFile, request: &mut ActiveSelection) -> bool {
        if !request.prepared {
            let valid = match request.selection.kind {
                RoomSelectionKind::Build { room_id } => {
                    let placement = self.validate_room_placement(
                        kwd,
                        (request.selection.start.0 as f32, request.selection.start.1 as f32),
                        (request.selection.end.0 as f32, request.selection.end.1 as f32),
                        self.local_player(),
                        room_id,
                        self.keeper(self.local_player()).map_or(0, |keeper| keeper.gold()),
                    );
                    // Java `selected`: проверенные plots — волна строит только
                    // их и якорит `ROOM_TILES_LAID` в их углу.
                    request.plots = placement.plots.clone();
                    placement.is_valid()
                }
                RoomSelectionKind::Sell => {
                    // Java `sell`: только одиночный тайл сначала продаёт
                    // ловушку или дверь — они никогда не продаются вместе
                    // с комнатами (`startTile.equals(endTile)`).
                    let single = request.selection.start == request.selection.end;
                    if single && self.sell_trap_or_door(kwd, request.selection.start) {
                        return true;
                    }
                    true
                }
            };
            if !valid {
                return true;
            }
            request.prepared = true;
        }
        let wave = RoomActionQueue::next_wave(request);
        let changed = match request.selection.kind {
            RoomSelectionKind::Build { room_id } => {
                self.apply_build_wave(
                    kwd,
                    room_id,
                    &wave,
                    &request.plots,
                    &mut request.placement_announced,
                )
            }
            RoomSelectionKind::Sell => self.apply_sell_wave(kwd, &wave),
        };
        request.changed.extend(changed);
        request.wave > request.width + request.height
    }

    /// Игрок заявок: в одиночной игре первый хранитель уровня.
    fn local_player(&self) -> u8 {
        self.players.iter().copied().min().unwrap_or(0)
    }

    /// `TaskManager.resetCreatures(playerId)` по завершении выбора комнаты:
    /// существа игрока сбрасывают задачи в `IDLE`, если они стоят в `IDLE`
    /// (не рабочий или без пути) или это не рабочий в `WORK`, идущий к
    /// комнате задачи (`isWalkingToJobRoom`). Существа в бою, еде, сне и
    /// прочих состояниях не трогаются.
    ///
    /// `stopCreature` в Java снимает только `Navigation`. В порте
    /// безработный рабочий получает новую задачу из очереди только по
    /// `worker_lost_task` (так `IDLE` замечает снятую задачу), а `exit_state`
    /// для `WORK` очищает задачи; поэтому флаг ставится, если у существа
    /// была задача.
    pub(super) fn reset_creatures(&mut self, player_id: u8) {
        let time = self.game_time;
        for index in 0..self.creatures.len() {
            let creature = &self.creatures[index];
            if creature.owner_id != player_id || creature.removed {
                continue;
            }
            let in_idle = creature.ai_state.is_none_or(|state| state == AiState::Idle);
            let reset = if in_idle {
                !creature.worker || creature.navigation().is_none()
            } else {
                !creature.worker
                    && creature.ai_state == Some(AiState::Work)
                    && Self::walks_to_job_room(self, index)
            };
            if reset {
                // `changeState(IDLE)`: `exit` прежнего состояния (у WORK
                // снимает задачи), `enter` нового в порте отложен до такта
                // безработных; флаг заставляет его искать работу.
                let had_work = self.creatures[index].ai_state == Some(AiState::Work);
                self.creatures[index].stop_navigation();
                self.creatures[index].exit_state();
                if had_work {
                    self.creatures[index].worker_lost_task = true;
                }
                self.creatures[index].ai_state = Some(AiState::Idle);
                self.creatures[index].state_started_at = time;
            }
        }
    }

    /// `TaskManager.isWalkingToJobRoom`: задача не `CLAIM_LAIR`, цель не
    /// достигнута, и существо ещё не в комнате цели (внутри комнаты ходьба
    /// часть работы). Цель задачи (`TaskComponent.targetLocation`):
    /// логово, еда, жалованье, тренировка и т.п. — тайл их задачи.
    fn walks_to_job_room(&self, index: usize) -> bool {
        let creature = &self.creatures[index];
        if matches!(creature.lair_work, Some(super::LairWork::Claim { .. })) {
            return false;
        }
        let target = creature.lair_work.map(|work| work.tile()).or_else(|| {
            creature.pay_work.map(|work| work.tile)
        });
        let Some(target) = target else {
            return false;
        };
        if creature.is_at_work_target(
            [f32::from(target.0), f32::from(target.1)],
            [f32::from(target.0), f32::from(target.1)],
        ) {
            return false;
        }
        let Some(creature_tile) = crate::movement::position_tile(creature.pose.position) else {
            return false;
        };
        let room_of = |tile: Point| self.tile(tile.0, tile.1).and_then(|tile| tile.room_id);
        let target_room = room_of(target);
        target_room.is_none() || target_room != room_of(creature_tile)
    }

    /// Порт тела `Consumer.accept` из `prepareRoomBuild`: строит тайлы
    /// волны, которые всё ещё подходят, и оплачивает каждый. Возвращает
    /// построенные тайлы (`changedTiles` в Java).
    fn apply_build_wave(
        &mut self,
        kwd: &KwdFile,
        room_id: u8,
        wave: &[(i32, i32)],
        plots: &[(u16, u16)],
        placement_announced: &mut bool,
    ) -> Vec<Point> {
        let player_id = self.local_player();
        let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)).cloned() else {
            return Vec::new();
        };
        let mut built = Vec::new();
        for &(x, y) in wave {
            let (Ok(tx), Ok(ty)) = (u16::try_from(x), u16::try_from(y)) else {
                continue;
            };
            // Java: `!selected.containsKey(tile) || isConstructionBlocked(tile)
            // || !isBuildable(...) || !payForRoom(...)` — каждый тайл волны
            // повторно проходит проверку блокировки («Queued tiles can have
            // changed ownership, terrain or occupants»).
            if !plots.contains(&(tx, ty))
                || self.is_construction_blocked((tx, ty))
                || !self.is_buildable(kwd, tx, ty, player_id, room_id)
            {
                continue;
            }
            if !self.pay_for_room(&room, 1, player_id) {
                continue;
            }
            let was_room = self.tile(tx, ty).and_then(|tile| tile.room_id).is_some();
            self.build_room_tile(kwd, tx, ty, &room, player_id);
            if !was_room {
                built.push((tx, ty));
            }
        }
        if built.is_empty() {
            return built;
        }
        // `notifyBuildEvents`: одно `ROOM_TILES_LAID` на всю закладку
        // (`placementAnnounced`) в её верхнем левом тайле — `(minX, minY)`
        // всех plots, не первый построенный тайл; и `ROOM_TILE_BUILT` на
        // каждый построенный тайл.
        self.notify_room_build_events(room_id, plots, &built, !*placement_announced);
        *placement_announced = true;
        built
    }

    /// Один тайл стройки: смена владельца и террейна, затем регистрация
    /// инстанса (загрузка комнаты, если тайл уже в комнате).
    fn build_room_tile(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        room: &ok_assets::kwd::catalog::Room,
        player_id: u8,
    ) {
        if let Some(tile) = self.tile_mut(x, y) {
            // `buildRoomTiles`: владелец и террейн комнаты.
            tile.owner_id = player_id;
        }
        self.change_terrain(kwd, x, y, room.terrain_id);
        // `mapController.updateRooms`: loadRoom на построенных тайлах;
        // новый инстанс сразу получает мебель и хранилища (`construct`) и
        // регистрацию золота (`addGoldCapacityToPlayer` уже внутри).
        self.load_room(kwd, x, y, None);
        if let Some(room_index) = self.tile(x, y).and_then(|tile| tile.room_id) {
            self.construct_single_room_furniture(kwd, room_index);
            self.register_built_room(kwd, room_index);
            // `MapController.notifyTileChange` -> `onTileOwnerChanged` и
            // `PlayerRoomControl.onBuild` -> `onRoomBuilt`.
            self.on_tile_owner_changed(&[(x, y)]);
            self.on_room_built_fog(player_id, room_index);
        }
        self.mark_dirty(kwd, x, y);
    }

    /// Порт `GameWorldController.sell` для одиночного тайла (Java
    /// GameWorldController.java:609-616): сначала своя ловушка (`sellTrap`),
    /// затем своя дверь (`sellDoor`); `true` — тайл продан как ловушка или
    /// дверь, комнаты на нём нет. `getMapData().getTile(tile) == null` даёт
    /// ложь — тайл вне карты не продаётся.
    fn sell_trap_or_door(&mut self, kwd: &KwdFile, tile: (i32, i32)) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(tile.0), u16::try_from(tile.1)) else {
            return false;
        };
        if !self.tile(x, y).is_some() {
            return false;
        }
        let player_id = self.local_player();
        self.sell_trap(kwd, (x, y), player_id) || self.sell_door(kwd, (x, y), player_id)
    }

    /// Продажа тайлов волны: порт `sellRoomTiles` — каждый sellable-тайл
    /// меняется по одному (`sell_tiles`), уцелевшие комнатные тайлы
    /// пересобираются в новые инстансы.
    fn apply_sell_wave(&mut self, kwd: &KwdFile, wave: &[(i32, i32)]) -> Vec<Point> {
        let player_id = self.local_player();
        self.sell_tiles(kwd, wave, player_id)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::world::{GameEventType, ThingFlag};

    use ok_assets::kwd::catalog::{room_flag, Player, Room, TileConstruction};
    use ok_assets::kwd::catalog2::{door_flag, Door, Trap};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{Thing, TrapThing};
    use ok_assets::kwd::variables::MiscType;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;

    const ROCK: u8 = 1;
    const FLOOR: u8 = 2;
    const TREASURY: u8 = 4;
    const NEUTRAL: u8 = 2;
    const PLAYER: u8 = 3;

    /// Мир 6×5: пол хранителя внутри скалы; `with_treasury` кладёт тайл
    /// казны на (2, 2) (комната собирается при загрузке мира, как в
    /// treasury-тестах — заявка стройки требует полных проверок исследования).
    fn sell_world(with_treasury: bool, with: impl FnOnce(&mut KwdFile)) -> (KwdFile, World) {
        let mut tiles = Vec::new();
        for y in 0..5 {
            for x in 0..6 {
                let (terrain_id, player_id) = if x == 0 || y == 0 || x == 5 || y == 4 {
                    (ROCK, NEUTRAL)
                } else if with_treasury && x == 2 && y == 2 {
                    (TREASURY, PLAYER)
                } else {
                    (FLOOR, PLAYER)
                };
                tiles.push(Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }
        let room = Room {
            room_id: 1,
            name: "Treasury".into(),
            terrain_id: TREASURY,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            cost: 100,
            ..Room::default()
        };
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 6,
                height: 5,
                tiles,
            }),
            terrain_tiles: Some(BTreeMap::from([
                (
                    ROCK,
                    Terrain {
                        terrain_id: ROCK,
                        flags: terrain_flag::SOLID,
                        ..Terrain::default()
                    },
                ),
                (
                    FLOOR,
                    Terrain {
                        terrain_id: FLOOR,
                        flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                        // Проданная земля становится скалой.
                        destroyed_type_terrain_id: ROCK,
                        ..Terrain::default()
                    },
                ),
                (
                    TREASURY,
                    Terrain {
                        terrain_id: TREASURY,
                        flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                        destroyed_type_terrain_id: ROCK,
                        ..Terrain::default()
                    },
                ),
            ])),
            rooms: Some(BTreeMap::from([(1, room.clone())])),
            rooms_by_terrain_id: Some(BTreeMap::from([(TREASURY, room)])),
            players: Some(BTreeMap::from([(
                PLAYER,
                Player {
                    player_id: PLAYER,
                    ..Player::default()
                },
            )])),
            ..KwdFile::default()
        };
        for (kind, value) in [
            (MiscType::RoomSellValuePercentageOfCost, 50.0),
            (MiscType::TrapSellValuePercentageOfCost, 50.0),
        ] {
            let variable_id = kind.value();
            kwd.vars.variables.insert(
                variable_id,
                ok_assets::kwd::variables::MiscVariable {
                    variable_id,
                    value,
                    ..Default::default()
                },
            );
        }
        with(&mut kwd);
        let world = World::new(&kwd, &[PLAYER]).expect("world");
        (kwd, world)
    }

    #[test]
    fn waves_sweep_diagonals_from_end() {
        // start (0, 0), end (2, 1): width 2, height 1.
        let mut request = ActiveSelection {
            selection: RoomSelection::sell((0, 0), (2, 1)),
            width: 2,
            height: 1,
            wave: 0,
            prepared: false,
            plots: Vec::new(),
            placement_announced: false,
            changed: Vec::new(),
        };
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(2, 1)]);
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(2, 0), (1, 1)]);
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(1, 0), (0, 1)]);
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(0, 0)]);
        // Заканчивается после wave > width + height.
        assert!(request.wave > request.width + request.height);
    }

    #[test]
    fn single_tile_is_one_wave() {
        let mut request = ActiveSelection {
            selection: RoomSelection::sell((3, 3), (3, 3)),
            width: 0,
            height: 0,
            wave: 0,
            prepared: false,
            plots: Vec::new(),
            placement_announced: false,
            changed: Vec::new(),
        };
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(3, 3)]);
        assert!(request.wave > request.width + request.height);
    }

    /// OD-1 B: одиночная продажа сначала продаёт ловушку — `sellTrap`,
    /// до комнаты; выручка по `TrapSellRules`, тайл не меняется.
    #[test]
    fn single_tile_sell_prefers_trap_over_room() {
        let (kwd, world) = sell_world(false, |kwd| {
            kwd.traps = Some(BTreeMap::from([(
                1,
                Trap {
                    gold_cost: 200,
                    ..Trap::default()
                },
            )]));
            kwd.things = Some(vec![Thing::Trap(TrapThing {
                pos_x: 2,
                pos_y: 2,
                trap_id: 1,
                player_id: PLAYER,
                number_of_shots: 0,
                ..TrapThing::default()
            })]);
        });
        let mut world = world;

        world.queue_room_sell((2, 2), (2, 2));
        world.process_room_actions(&kwd);

        assert!(world.traps()[0].removed, "ловушка продана");
        assert_eq!(world.tile(2, 2).unwrap().terrain_id, FLOOR);
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 100);
    }

    /// OD-1 B: на тайле без ловушки одиночная продажа снимает дверь —
    /// `sellDoor` с целочисленной выручкой.
    #[test]
    fn single_tile_sell_removes_door() {
        let (kwd, mut world) = sell_world(false, |kwd| {
            kwd.doors = Some(BTreeMap::from([(
                1,
                Door {
                    door_id: 1,
                    gold_cost: 300,
                    flags: door_flag::IS_BARRICADE,
                    ..Door::default()
                },
            )]));
        });
        let id = world
            .add_door_blueprint(&kwd, (2, 2), 1, PLAYER)
            .expect("door");
        assert!(world.build_door(id));

        world.queue_room_sell((2, 2), (2, 2));
        world.process_room_actions(&kwd);

        assert!(world.door(id).is_none(), "дверь продана");
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 150);
    }

    /// OD-1 B: одиночная продажа тайла комнаты без ловушки и двери продаёт
    /// тайл комнаты (`sellRoomTiles`).
    #[test]
    fn single_tile_sell_sells_room_tile() {
        // Комната из одного тайла собирается загрузкой мира.
        let (kwd, mut world) = sell_world(true, |_| {});
        assert_eq!(world.tile(2, 2).unwrap().terrain_id, TREASURY);
        assert!(world.tile(2, 2).unwrap().room_id.is_some(), "казна собрана");
        world.take_game_events();

        world.queue_room_sell((2, 2), (2, 2));
        world.process_room_actions(&kwd);

        let tile = world.tile(2, 2).unwrap();
        assert_eq!(tile.terrain_id, ROCK);
        assert_eq!(tile.owner_id, NEUTRAL);
        assert_eq!(tile.room_id, None);
    }

    /// Мир для стройки: как `sell_world(true)`, но пол сделан строимым
    /// (без флага ROOM, `isBuildableLand`) и казне задана вместимость.
    fn build_test_world(with: impl FnOnce(&mut KwdFile)) -> (KwdFile, World) {
        sell_world(true, |kwd| {
            kwd.terrain_tiles
                .as_mut()
                .unwrap()
                .get_mut(&FLOOR)
                .unwrap()
                .flags = terrain_flag::OWNABLE;
            let variable_id = MiscType::MaxGoldPerTreasuryTile.value();
            kwd.vars.variables.insert(
                variable_id,
                ok_assets::kwd::variables::MiscVariable {
                    variable_id,
                    value: 1000.0,
                    ..Default::default()
                },
            );
            with(kwd);
        })
    }

    /// OD-1 F1 (аудит п.3): тайл волны стройки повторно проходит
    /// `isConstructionBlocked` — дверь, поставленная после валидации, но до
    /// волны своего тайла, не перекрывается комнатой
    /// (`GameWorldController.java:399-406`).
    #[test]
    fn build_wave_skips_tile_blocked_after_validation() {
        let (kwd, mut world) = build_test_world(|kwd| {
            kwd.doors = Some(BTreeMap::from([(
                1,
                Door {
                    door_id: 1,
                    gold_cost: 300,
                    health: 100,
                    flags: door_flag::IS_BARRICADE,
                    ..Door::default()
                },
            )]));
        });
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);

        // Закладка 1×4 на (1..4, 1): волна 0 валидирует рамку и строит
        // угол от конца — (4, 1).
        world.queue_room_build((1, 1), (4, 1), 1);
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(4, 1).unwrap().terrain_id, TREASURY);

        // Дверь появляется после валидации, но до волны тайла (2, 1).
        let door = world
            .add_door_blueprint(&kwd, (2, 1), 1, PLAYER)
            .expect("door");
        assert!(world.build_door(door));

        // Волны: (3, 1) строится, (2, 1) пропущен как заблокированный,
        // (1, 1) строится.
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(3, 1).unwrap().terrain_id, TREASURY);
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(2, 1).unwrap().terrain_id, FLOOR);
        assert_eq!(world.tile(2, 1).unwrap().room_id, None);
        assert!(world.door(door).is_some());
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(1, 1).unwrap().terrain_id, TREASURY);
    }

    /// OD-1 F1 (аудит п.4): `ROOM_TILES_LAID` приходит один раз на закладку
    /// в её верхнем левом тайле — `(minX, minY)` всех plots, а не в первом
    /// построенном тайле волны (`notifyBuildEvents`).
    #[test]
    fn room_tiles_laid_anchors_at_placement_top_left() {
        let (kwd, mut world) = build_test_world(|_| {});
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        world.take_game_events();

        // Первая волна строит (4, 1), якорь — угол всей закладки (1, 1).
        world.queue_room_build((1, 1), (4, 1), 1);
        world.process_room_actions(&kwd);

        let events = world.take_game_events();
        let laid: Vec<_> = events
            .iter()
            .filter(|event| event.event_type == GameEventType::RoomTilesLaid)
            .collect();
        assert_eq!(laid.len(), 1);
        assert_eq!(laid[0].tile, Some((1, 1)));
        assert_eq!(laid[0].subject_kind, Some(ThingFlag::Room));
        assert_eq!(laid[0].subject_id, i32::from(1));

        // Последующие волны не повторяют объявление.
        for _ in 0..3 {
            world.process_room_actions(&kwd);
        }
        let events = world.take_game_events();
        assert!(!events
            .iter()
            .any(|event| event.event_type == GameEventType::RoomTilesLaid));
    }

    /// OD-1 A: волна продажи меняет только свои тайлы — рамка из двух
    /// тайлов продаёт их за два такта (волна на такт).
    #[test]
    fn rect_sell_skips_doors() {
        let (kwd, mut world) = sell_world(true, |kwd| {
            kwd.doors = Some(BTreeMap::from([(
                1,
                Door {
                    door_id: 1,
                    gold_cost: 300,
                    flags: door_flag::IS_BARRICADE,
                    ..Door::default()
                },
            )]));
        });
        let id = world
            .add_door_blueprint(&kwd, (3, 2), 1, PLAYER)
            .expect("door");
        assert!(world.build_door(id));
        assert!(world.tile(2, 2).unwrap().room_id.is_some(), "казна собрана");
        world.take_game_events();

        world.queue_room_sell((2, 2), (3, 2));
        // Волна на такт: (3, 2) — дверь, (2, 2) — тайл комнаты.
        world.process_room_actions(&kwd);
        world.process_room_actions(&kwd);

        assert_eq!(world.tile(2, 2).unwrap().terrain_id, ROCK, "тайл комнаты продан");
        assert!(world.door(id).is_some(), "дверь рамкой не продаётся");
        assert_eq!(world.tile(3, 2).unwrap().terrain_id, FLOOR);
    }
}
