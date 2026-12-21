//! Порт `RoomActionQueue` и серверной части `GameWorldController.build`/
//! `sell`: заявки игрока раскладываются на волны диагоналей, каждая волна
//! строит или продаёт свои тайлы в том же такте логики.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::{BridgeTerrainType, KwdFile};

use super::{AiState, World};
use crate::navigation::Point;

/// Заявка выбора тайлов: рамка и вид действия.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomSelection {
    pub start: (i32, i32),
    pub end: (i32, i32),
    pub kind: RoomSelectionKind,
    pub player_id: u8,
}

/// Что делает заявка: строит комнату или продаёт.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomSelectionKind {
    Build { room_id: u8 },
    Sell,
}

impl RoomSelection {
    pub fn build(start: (i32, i32), end: (i32, i32), room_id: u8, player_id: u8) -> Self {
        Self {
            start,
            end,
            player_id,
            kind: RoomSelectionKind::Build { room_id },
        }
    }

    pub fn sell(start: (i32, i32), end: (i32, i32), player_id: u8) -> Self {
        Self {
            start,
            end,
            player_id,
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
    /// Bridges are validated as a whole. Recheck the original liquid,
    /// not whether the earlier diagonal waves have reached the shore.
    bridge_origins: Option<BTreeMap<Point, u8>>,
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
                bridge_origins: None,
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
    pub fn queue_room_build(&mut self, start: (i32, i32), end: (i32, i32), room_id: u8, player_id: u8) {
        self.room_actions.add(RoomSelection::build(start, end, room_id, player_id));
    }

    /// Порт `GameWorldController.sell`: заявка на продажу рамки.
    pub fn queue_room_sell(&mut self, start: (i32, i32), end: (i32, i32), player_id: u8) {
        self.room_actions.add(RoomSelection::sell(start, end, player_id));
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
        // игрока, чья заявка завершилась. Пустой список не уведомляет.
        for request in completed {
            if !request.changed.is_empty() {
                self.reset_creatures(request.selection.player_id);
            }
        }
    }

    /// Одна волна заявки. `true` — выбор закончен.
    fn process_room_action_wave(&mut self, kwd: &KwdFile, request: &mut ActiveSelection) -> bool {
        let player_id = request.selection.player_id;
        if !request.prepared {
            if !self.players.contains(&player_id) {
                return true;
            }
            let valid = match request.selection.kind {
                RoomSelectionKind::Build { room_id } => {
                    let placement = self.validate_room_placement(
                        kwd,
                        (request.selection.start.0 as f32, request.selection.start.1 as f32),
                        (request.selection.end.0 as f32, request.selection.end.1 as f32),
                        player_id,
                        room_id,
                        self.keeper(player_id).map_or(0, |keeper| keeper.gold()),
                    );
                    // Java `selected`: проверенные plots — волна строит только
                    // их и якорит `ROOM_TILES_LAID` в их углу.
                    let bridge = kwd.rooms.as_ref()
                        .and_then(|rooms| rooms.get(&room_id))
                        .is_some_and(|room| room.has_flag(room_flag::PLACEABLE_ON_LAVA)
                            || room.has_flag(room_flag::PLACEABLE_ON_WATER));
                    if bridge && placement.is_valid() {
                        request.bridge_origins = Some(placement.plots.iter().filter_map(|&(x, y)| {
                            self.tile(x, y).map(|tile| ((x, y), tile.terrain_id))
                        }).collect());
                    }
                    let valid = placement.is_valid();
                    request.plots = placement.plots;
                    valid
                }
                RoomSelectionKind::Sell => {
                    // Java `sell`: только одиночный тайл сначала продаёт
                    // ловушку или дверь — они никогда не продаются вместе
                    // с комнатами (`startTile.equals(endTile)`).
                    let single = request.selection.start == request.selection.end;
                    if single && self.sell_trap_or_door(kwd, request.selection.start, player_id) {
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
                self.apply_build_wave(kwd, room_id, &wave, request)
            }
            RoomSelectionKind::Sell => self.sell_tiles(kwd, &wave, player_id),
        };
        request.changed.extend(changed);
        request.wave > request.width + request.height
    }

    /// `TaskManager.resetCreatures(playerId)` по завершении выбора комнаты:
    /// существа игрока сбрасывают задачи в `IDLE`, если они в `IDLE`
    /// (не рабочий или рабочий с маршрутом) или не рабочий в `WORK`, идущий к
    /// комнате задачи (`isWalkingToJobRoom`). Существа в бою, еде, сне и
    /// прочих состояниях не трогаются.
    ///
    /// `stopCreature` в Java снимает только `Navigation`. В порте
    /// безработный рабочий получает новую задачу из очереди только по
    /// `worker_lost_task` (так `IDLE` замечает снятую задачу), а `exit_state`
    /// для `WORK` очищает задачи; флаг также будит остановленного
    /// бездельника-рабочего в ближайшем такте.
    pub(super) fn reset_creatures(&mut self, player_id: u8) {
        let time = self.game_time;
        for index in 0..self.creatures.len() {
            let creature = &self.creatures[index];
            if creature.owner_id != player_id || creature.removed {
                continue;
            }
            let in_idle = creature.ai_state.is_none_or(|state| state == AiState::Idle);
            let reset = if in_idle {
                !creature.worker || creature.navigation().is_some()
            } else {
                !creature.worker
                    && creature.ai_state == Some(AiState::Work)
                    && Self::walks_to_job_room(self, index)
            };
            if reset {
                // `changeState(IDLE)`: `exit` прежнего состояния (у WORK
                // снимает задачи), `enter` нового в порте отложен до такта
                // безработных; флаг заставляет его искать работу.
                let repick = creature.worker || creature.ai_state == Some(AiState::Work);
                self.creatures[index].stop_navigation();
                self.creatures[index].exit_state();
                if repick {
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
        let center = |(x, y): Point| [f32::from(x), f32::from(y)];
        let centered = |tile: Point| (tile, center(tile));
        let target = if let Some(work) = creature.research_work {
            Some((work.furniture_tile, work.position))
        } else if let Some(work) = creature.manufacture_work {
            Some((work.bench_tile, work.position))
        } else if let Some(work) = creature.train_work {
            Some((work.dummy_tile, work.position))
        } else if let Some(work) = creature.guard_work {
            Some((work.reserved_tile, center(work.post)))
        } else if let Some(work) = creature.pray_work {
            Some((work.tile, work.position))
        } else if let Some(work) = creature.torture_work {
            Some((work.device_tile, work.position))
        } else if let Some(work) = creature.gamble_work {
            Some((work.furniture_tile, work.position))
        } else if let Some(work) = creature.collect_work {
            Some(centered(work.tile))
        } else if let Some(work) = creature.eat_work {
            let position = self.object(work.food).map_or(center(work.tile), |food| {
                [food.position[0], food.position[2]]
            });
            Some((work.tile, position))
        } else if let Some(work) = creature.lair_work {
            Some(centered(work.tile()))
        } else if let Some(work) = creature.pay_work {
            Some((work.tile, work.work_position.unwrap_or_else(|| center(work.tile))))
        } else {
            creature.mood_work.map(|work| centered(work.tile))
        };
        let Some((target, exact)) = target else {
            return false;
        };
        let approach = crate::movement::position_tile(exact).unwrap_or(target);
        if creature.is_at_work_target(center(approach), exact) {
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
        request: &mut ActiveSelection,
    ) -> Vec<Point> {
        let player_id = request.selection.player_id;
        let plots = &request.plots;
        let bridge_origins = request.bridge_origins.as_ref();
        let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)).cloned() else {
            return Vec::new();
        };
        let mut built = Vec::new();
        for &(x, y) in wave {
            let (Ok(tx), Ok(ty)) = (u16::try_from(x), u16::try_from(y)) else {
                continue;
            };
            let point = (tx, ty);
            if !plots.contains(&point) || self.is_construction_blocked(point) {
                continue;
            }
            let still_buildable = match bridge_origins {
                Some(origins) => self.tile(tx, ty).is_some_and(|tile| {
                    origins.get(&point) == Some(&tile.terrain_id)
                }),
                None => self.is_buildable(kwd, tx, ty, player_id, room_id),
            };
            if !still_buildable {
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
        self.notify_room_build_events(room_id, plots, &built, !request.placement_announced);
        request.placement_announced = true;
        built
    }

    /// Один тайл стройки: смена владельца и террейна, затем регистрация
    /// инстанса (загрузка комнаты, если тайл уже в комнате).
    pub(super) fn build_room_tile(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        room: &ok_assets::kwd::catalog::Room,
        player_id: u8,
    ) {
        let Some(tile) = self.tile_mut(x, y) else { return };
        // Java buildRoomTiles only replaces the owner and terrain. The
        // tile keeps its existing health, gold and random texture index.
        tile.set_owner_id(player_id);
        tile.set_terrain_id(room.terrain_id);
        if !room.has_flag(room_flag::PLACEABLE_ON_LAND) {
            tile.mana_gain = crate::map_data::BRIDGE_MANA_GAIN as i16;
        }
        let burns = room.room_id == super::decay::WOODEN_BRIDGE_ROOM_ID
            && tile.bridge == BridgeTerrainType::Lava;
        if burns {
            self.add_wooden_bridge_decay(kwd, x, y);
        }
        let point = (x, y);
        let mut adjacent = Vec::new();
        // For one slab Java iterates its default-capacity HashSet<Point>.
        // There are at most five points, so the table stays at 16 buckets.
        let mut neighbours: Vec<_> = super::dig_work::around(point)
            .filter(|&tile| tile != point)
            .collect();
        neighbours.sort_by_key(|&(x, y)| {
            let hash = 31 * u32::from(x) + u32::from(y);
            (hash ^ (hash >> 16)) & 15
        });
        for neighbour in neighbours {
            let Some(tile) = self.tile(neighbour.0, neighbour.1) else { continue };
            let Some(index) = tile.room_id else { continue };
            if tile.owner_id == player_id
                && self.rooms.get(index as usize).is_some_and(|other| {
                    !other.destroyed && other.room_id == room.room_id && other.owner_id == player_id
                })
                && !adjacent.contains(&index)
            {
                adjacent.push(index);
            }
        }

        // Java extends the first matching controller in place. That controller's
        // stored objects remain stored; only the secondary controllers are retired.
        let room_index = if let Some((&primary, rest)) = adjacent.split_first() {
            let mut instance = self.rooms[primary as usize].clone();
            let kept_beds = self.room_lair_beds(primary);
            if room.room_id == 15 {
                self.remove_casino_furniture(primary);
            }
            self.remove_room_furniture(kwd, &instance, &kept_beds, &[]);
            if let Some(hatchery) = self.hatcheries.get_mut(&primary) {
                hatchery.coops.clear();
            }
            let mut transferred_beds = Vec::new();
            for &secondary in rest {
                instance.coordinates.extend_from_slice(&self.rooms[secondary as usize].coordinates);
                let beds = self.room_lair_beds(secondary);
                self.detach_lair_items(secondary);
                self.remove_room_instance(kwd, secondary, &beds);
                let retired = &mut self.rooms[secondary as usize];
                retired.coordinates.clear();
                retired.wall_sections.clear();
                retired.health = 0;
                retired.max_health = 0;
                transferred_beds.extend(beds);
            }
            instance.coordinates.push(point);
            self.write_constructed_room(kwd, primary, instance);
            self.construct_single_room_furniture(kwd, primary);
            self.resize_constructed_room(kwd, primary);
            self.reattach_lairs(&transferred_beds, kwd);
            primary
        } else {
            let room_index = self.rooms.len() as u32;
            self.write_constructed_room(kwd, room_index, super::RoomInstance {
                room_id: room.room_id,
                terrain_id: room.terrain_id,
                has_thing: false,
                direction: None,
                initial_health: 100,
                coordinates: vec![point],
                owner_id: player_id,
                health: 0,
                max_health: 0,
                destroyed: false,
                wall_sections: Vec::new(),
            });
            self.note_portal_acquisition(room_index, room.room_id);
            self.construct_single_room_furniture(kwd, room_index);
            self.register_built_room(kwd, room_index);
            self.on_room_built(kwd, room_index);
            room_index
        };
        self.research.set_room_owned(player_id, room.room_id, true);
        self.on_tile_owner_changed(&[point]);
        self.on_room_built_fog(player_id, room_index);
        self.mark_dirty(kwd, x, y);
    }

    fn write_constructed_room(
        &mut self,
        kwd: &KwdFile,
        index: u32,
        mut instance: super::RoomInstance,
    ) {
        Self::finish_room(&mut instance);
        instance.coordinates.dedup();
        instance.wall_sections = self.find_wall_sections(kwd, &instance);
        instance.health = 0;
        instance.max_health = 0;
        for &(x, y) in &instance.coordinates {
            if let Some(tile) = self.tile_mut(x, y) {
                tile.room_id = Some(index);
                instance.health += tile.health;
                instance.max_health += tile.max_health;
            }
        }
        if let Some(existing) = self.rooms.get_mut(index as usize) {
            *existing = instance;
        } else {
            self.rooms.push(instance);
        }
    }

    fn resize_constructed_room(&mut self, kwd: &KwdFile, index: u32) {
        let size = self.rooms[index as usize].coordinates.len();
        self.resize_treasury_room(kwd, index, size);
        self.resize_lair_room(index, size);
        if let Some(hatchery) = self.hatcheries.get_mut(&index) {
            hatchery.max_capacity = size as i32;
        }
        self.register_library_room(index);
        self.register_workshop_room(kwd, index);
    }

    /// Порт `GameWorldController.sell` для одиночного тайла (Java
    /// GameWorldController.java:609-616): сначала своя ловушка (`sellTrap`),
    /// затем своя дверь (`sellDoor`); `true` — тайл продан как ловушка или
    /// дверь, комнаты на нём нет. `getMapData().getTile(tile) == null` даёт
    /// ложь — тайл вне карты не продаётся.
    fn sell_trap_or_door(&mut self, kwd: &KwdFile, tile: (i32, i32), player_id: u8) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(tile.0), u16::try_from(tile.1)) else {
            return false;
        };
        if !self.tile(x, y).is_some() {
            return false;
        }
        self.sell_trap(kwd, (x, y), player_id) || self.sell_door(kwd, (x, y), player_id)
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
        let players: Vec<u8> = kwd.players.as_ref().unwrap().keys().copied().collect();
        let world = World::new(&kwd, &players).expect("world");
        (kwd, world)
    }

    #[test]
    fn waves_sweep_diagonals_from_end() {
        // start (0, 0), end (2, 1): width 2, height 1.
        let mut request = ActiveSelection {
            selection: RoomSelection::sell((0, 0), (2, 1), PLAYER),
            width: 2,
            height: 1,
            wave: 0,
            prepared: false,
            plots: Vec::new(),
            bridge_origins: None,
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
            selection: RoomSelection::sell((3, 3), (3, 3), PLAYER),
            width: 0,
            height: 0,
            wave: 0,
            prepared: false,
            plots: Vec::new(),
            bridge_origins: None,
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

        world.queue_room_sell((2, 2), (2, 2), PLAYER);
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

        world.queue_room_sell((2, 2), (2, 2), PLAYER);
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

        world.queue_room_sell((2, 2), (2, 2), PLAYER);
        world.process_room_actions(&kwd);

        let tile = world.tile(2, 2).unwrap();
        assert_eq!(tile.terrain_id, ROCK);
        assert_eq!(tile.owner_id, PLAYER); // Java replaces only terrainId.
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

    #[test]
    fn land_room_sale_keeps_existing_cell_attributes() {
        let (kwd, mut world) = sell_world(true, |_| {});
        let point = (2u16, 2u16);
        assert!(world.is_sellable(&kwd, point.0, point.1, PLAYER));
        let cell = world.tile_mut(point.0, point.1).unwrap();
        cell.health = 8;
        cell.max_health = 97;
        cell.gold = 21;
        cell.mana_gain = 6;
        cell.random_texture_index = 4;
        assert_eq!(world.sell_tiles(&kwd, &[(i32::from(point.0), i32::from(point.1))], PLAYER), vec![point]);
        let cell = world.tile(point.0, point.1).unwrap();
        assert_eq!((cell.health, cell.max_health, cell.gold, cell.mana_gain, cell.random_texture_index),
            (8, 97, 21, 6, 4));
    }

    #[test]
    fn room_input_keeps_its_keeper_on_campaign_roster() {
        use std::time::Duration;

        let (kwd, mut world) = build_test_world(|kwd| {
            for player_id in [1, NEUTRAL] {
                kwd.players.as_mut().unwrap().insert(player_id, Player {
                    player_id,
                    ..Player::default()
                });
            }
        });
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        let mut simulation = crate::level_simulation::LevelSimulation::new(&world, 1);
        let point = (4, 1);

        simulation.queue_room_build(point, point, 1, PLAYER);
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(50), |_, _| {});
        assert_eq!(world.tile(4, 1).unwrap().terrain_id, TREASURY);
        assert_eq!(world.tile(4, 1).unwrap().owner_id, PLAYER);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 900);
        assert_eq!(world.keeper(1).unwrap().gold(), 0);
        assert_eq!(world.keeper(NEUTRAL).unwrap().gold(), 0);

        // The heroes cannot sell a room belonging to the keeper.
        simulation.queue_room_sell(point, point, 1);
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(100), |_, _| {});
        assert_eq!(world.tile(4, 1).unwrap().terrain_id, TREASURY);

        simulation.queue_room_sell(point, point, PLAYER);
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(150), |_, _| {});
        assert_eq!(world.tile(4, 1).unwrap().terrain_id, ROCK);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 950);
        assert_eq!(world.keeper(1).unwrap().gold(), 0);
        assert_eq!(world.keeper(NEUTRAL).unwrap().gold(), 0);
    }

    #[test]
    fn adding_a_treasury_slab_keeps_one_controller_and_its_gold() {
        let (kwd, mut world) = build_test_world(|_| {});
        let primary = world.tile(2, 2).unwrap().room_id.unwrap();
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        world.queue_room_build((3, 2), (3, 2), 1, PLAYER);
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(3, 2).unwrap().room_id, Some(primary));
        assert_eq!(world.rooms[primary as usize].coordinates, vec![(2, 2), (3, 2)]);
        assert_eq!(world.room_type_count(PLAYER, 1), 1);
        let treasury = world.treasury(primary).unwrap();
        assert_eq!(treasury.max_capacity(), 2000);
        assert_eq!(treasury.piles().collect::<Vec<_>>(), vec![((2, 2), 900)]);
        assert_eq!(world.gold_max(PLAYER), 2000);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 900);
        assert_eq!(world.loose_gold_at((2, 2)), 0);
    }

    #[test]
    fn treasury_controller_is_selected_by_catalog_not_numeric_id() {
        const CUSTOM_TREASURY_ID: u8 = 7;
        let (kwd, mut world) = build_test_world(|kwd| {
            let rooms = kwd.rooms.as_mut().unwrap();
            let mut room = rooms.remove(&1).unwrap();
            room.room_id = CUSTOM_TREASURY_ID;
            rooms.insert(CUSTOM_TREASURY_ID, room.clone());
            kwd.rooms_by_terrain_id.as_mut().unwrap().insert(TREASURY, room);
        });
        let primary = world.tile(2, 2).unwrap().room_id.unwrap();
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        world.queue_room_build((3, 2), (3, 2), CUSTOM_TREASURY_ID, PLAYER);
        world.process_room_actions(&kwd);
        assert_eq!(world.gold_max(PLAYER), 2000);
        assert_eq!(world.treasury(primary).unwrap().used_capacity(), 900);

        world.queue_room_build((1, 1), (1, 1), CUSTOM_TREASURY_ID, PLAYER);
        world.process_room_actions(&kwd);
        let separate = world.tile(1, 1).unwrap().room_id.unwrap();
        assert_ne!(separate, primary);
        assert_eq!(world.treasury(separate).unwrap().max_capacity(), 1000);
        assert_eq!(world.gold_max(PLAYER), 3000);
    }

    #[test]
    fn inserting_the_middle_slab_retires_secondary_and_reabsorbs_its_gold() {
        let (kwd, mut world) = build_test_world(|kwd| {
            use ok_assets::kwd::catalog::{GameObject, object_flag};
            kwd.objects = Some([(1, GameObject { object_id: 1,
                flags: object_flag::PLACEABLE | object_flag::OBJECT_TYPE_GOLD, ..GameObject::default() })].into());
        });
        let left = world.tile(2, 2).unwrap().room_id.unwrap();
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        world.queue_room_build((4, 2), (4, 2), 1, PLAYER);
        world.process_room_actions(&kwd);
        let right = world.tile(4, 2).unwrap().room_id.unwrap();
        assert_ne!(left, right);
        assert_eq!(world.add_gold(&kwd, PLAYER, Some((4, 2)), 200), 0);

        // Java HashSet bucket 0 at (2,2) precedes bucket 14 at (4,2).
        world.queue_room_build((3, 2), (3, 2), 1, PLAYER);
        world.process_room_actions(&kwd);
        for x in 2..=4 {
            assert_eq!(world.tile(x, 2).unwrap().room_id, Some(left));
        }
        assert!(world.rooms[right as usize].destroyed);
        assert!(world.rooms[right as usize].coordinates.is_empty());
        assert!(world.treasury(right).is_none());
        assert_eq!(world.rooms[left as usize].coordinates, vec![(2, 2), (3, 2), (4, 2)]);
        assert_eq!(world.room_type_count(PLAYER, 1), 1);
        assert_eq!(world.gold_max(PLAYER), 3000);
        assert_eq!(world.treasury(left).unwrap().used_capacity(), 850);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 850);
        // The new pile exists immediately, but positional lookups use the
        // tick's snapshot. Advance that snapshot before checking its tile.
        assert_eq!(world.loose_gold_at((4, 2)), 0);
        world.begin_gold_lookup_tick();
        assert_eq!(world.loose_gold_at((4, 2)), 150);
        world.tick_loose_objects(&kwd);
        assert_eq!(world.loose_gold_at((4, 2)), 0);
        assert_eq!(world.treasury(left).unwrap().used_capacity(), 1000);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 1000);
    }

    #[test]
    fn same_type_foreign_room_is_not_absorbed_on_construction_or_sale() {
        for foreign in [1, NEUTRAL] {
            let (kwd, mut world) = build_test_world(|kwd| {
                kwd.players.as_mut().unwrap().insert(foreign, Player {
                    player_id: foreign,
                    ..Player::default()
                });
            });
            let room = &kwd.rooms.as_ref().unwrap()[&1];
            world.build_room_tile(&kwd, 4, 2, room, foreign);
            let foreign_index = world.tile(4, 2).unwrap().room_id.unwrap();
            assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
            world.queue_room_build((3, 2), (3, 2), 1, PLAYER);
            world.process_room_actions(&kwd);
            world.queue_room_sell((2, 2), (2, 2), PLAYER);
            world.process_room_actions(&kwd);

            let owned = world.tile(3, 2).unwrap().room_id.unwrap();
            assert_ne!(owned, foreign_index);
            assert_eq!(world.rooms[owned as usize].coordinates, vec![(3, 2)]);
            assert_eq!(world.tile(4, 2).unwrap().owner_id, foreign);
            assert_eq!(world.tile(4, 2).unwrap().room_id, Some(foreign_index));
            assert_eq!(world.rooms[foreign_index as usize].coordinates, vec![(4, 2)]);
            assert!(!world.rooms[foreign_index as usize].destroyed);
            assert_eq!(world.room_type_count(PLAYER, 1), 1);
            assert_eq!(world.room_type_count(foreign, 1), 1);
            assert_eq!(world.gold_max(PLAYER), 1000);
            assert_eq!(world.gold_max(foreign), 1000);
        }
    }

    #[test]
    fn expanding_a_hatchery_rebuilds_furniture_without_resetting_its_eggs() {
        use crate::navigation::JavaRandom;
        use crate::world::hatchery::HATCHERY_ROOM_ID;

        const HATCHERY: u8 = 5;
        const COOP: u8 = 77;

        let (kwd, mut world) = build_test_world(|kwd| {
            kwd.map.as_mut().unwrap().tiles[2 + 2 * 6].terrain_id = FLOOR;
            kwd.terrain_tiles.as_mut().unwrap().insert(HATCHERY, Terrain {
                terrain_id: HATCHERY,
                flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                ..Terrain::default()
            });
            let room = Room {
                room_id: HATCHERY_ROOM_ID,
                terrain_id: HATCHERY,
                tile_construction: TileConstruction::Normal,
                flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                objects: [COOP, 0, 0, 0, 0, 0, 0, 0],
                ..Room::default()
            };
            kwd.rooms.as_mut().unwrap().insert(HATCHERY_ROOM_ID, room.clone());
            kwd.rooms_by_terrain_id.as_mut().unwrap().insert(HATCHERY, room);
        });
        let room = &kwd.rooms.as_ref().unwrap()[&HATCHERY_ROOM_ID];
        for y in 1..=3 {
            for x in 1..=3 {
                world.build_room_tile(&kwd, x, y, room, PLAYER);
            }
        }
        let index = world.tile(2, 2).unwrap().room_id.unwrap();
        let old_coop = world.hatcheries[&index].coops[0];
        world.tick_chicken_spawn(&kwd, 0.1, 0.1, &mut JavaRandom::new(1));
        assert_eq!(world.hatcheries[&index].used_capacity, 1);
        let last_spawn = world.hatcheries[&index].last_spawn_time;

        for y in 1..=3 {
            world.build_room_tile(&kwd, 4, y, room, PLAYER);
        }
        assert_eq!(world.hatcheries.len(), 1);
        assert_eq!(world.tile(4, 3).unwrap().room_id, Some(index));
        let hatchery = &world.hatcheries[&index];
        assert_eq!(hatchery.max_capacity, 12);
        assert_eq!(hatchery.used_capacity, 1);
        assert_eq!(hatchery.last_spawn_time, last_spawn);
        assert!(hatchery.spawned);
        assert!(world.object(old_coop).is_none());
        assert_eq!(hatchery.coops.len(), 1);
        assert_eq!(world.objects().filter(|(_, object)| object.object_id == COOP).count(), 1);
    }

    #[test]
    fn merging_lairs_reuses_both_existing_beds() {
        use crate::world::{lair::LAIR_ROOM_ID, WorldObject};

        const LAIR_TERRAIN: u8 = 5;
        const BED: u8 = 96;

        let (kwd, mut world) = build_test_world(|kwd| {
            kwd.map.as_mut().unwrap().tiles[2 + 2 * 6].terrain_id = FLOOR;
            kwd.terrain_tiles.as_mut().unwrap().insert(LAIR_TERRAIN, Terrain {
                terrain_id: LAIR_TERRAIN,
                flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                ..Terrain::default()
            });
            let room = Room {
                room_id: LAIR_ROOM_ID,
                terrain_id: LAIR_TERRAIN,
                tile_construction: TileConstruction::Normal,
                flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                ..Room::default()
            };
            kwd.rooms.as_mut().unwrap().insert(LAIR_ROOM_ID, room.clone());
            kwd.rooms_by_terrain_id.as_mut().unwrap().insert(LAIR_TERRAIN, room);
        });
        let room = &kwd.rooms.as_ref().unwrap()[&LAIR_ROOM_ID];
        let mut old_beds = Vec::new();
        for x in [2, 4] {
            world.build_room_tile(&kwd, x, 2, room, PLAYER);
            let room_index = world.tile(x, 2).unwrap().room_id.unwrap();
            let bed = world.push_object(WorldObject {
                object_id: BED,
                owner_id: PLAYER,
                position: [f32::from(x), 0.0, 2.0],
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
            world.lairs.get_mut(&room_index).unwrap().move_bed(bed, (x, 2));
            old_beds.push(((x, 2), bed));
        }
        let retired = world.tile(4, 2).unwrap().room_id.unwrap();
        world.build_room_tile(&kwd, 3, 2, room, PLAYER);
        let merged = world.tile(3, 2).unwrap().room_id.unwrap();
        let storage = world.lair(merged).unwrap();
        assert_eq!(storage.beds().collect::<Vec<_>>(), old_beds);
        assert_eq!(storage.used_capacity(), 2);
        assert_eq!(storage.max_capacity(), 3);
        assert!(world.lair(retired).is_none());
        assert!(old_beds.iter().all(|&(_, bed)| world.object(bed).is_some()));
    }

    const WATER: u8 = 21;
    const WATER_ALT: u8 = 22;
    const LAVA: u8 = 23;
    const BRIDGE: u8 = 24;
    const WOOD_BRIDGE: u8 = super::super::decay::WOODEN_BRIDGE_ROOM_ID;

    fn bridge_world(liquid: u8) -> (KwdFile, World) {
        build_test_world(|kwd| {
            let map = kwd.map.as_mut().unwrap();
            for x in 2..=4 {
                map.tiles[6 + x].terrain_id = liquid;
                map.tiles[6 + x].player_id = NEUTRAL;
            }
            // The leftmost liquid tile touches our shore; the others cannot
            // pass a per-tile adjacency check before the bridge exists.
            for x in 3..=4 {
                map.tiles[12 + x].terrain_id = ROCK;
                map.tiles[12 + x].player_id = NEUTRAL;
            }
            for (terrain_id, flags, mana_gain) in [
                (WATER, terrain_flag::WATER, 3),
                (WATER_ALT, terrain_flag::WATER, 3),
                (LAVA, terrain_flag::LAVA, 7),
                (BRIDGE, terrain_flag::OWNABLE | terrain_flag::ROOM, 9),
            ] {
                kwd.terrain_tiles.as_mut().unwrap().insert(terrain_id, Terrain {
                    terrain_id, flags, mana_gain, ..Terrain::default()
                });
            }
            kwd.lava_terrain_id = Some(LAVA);
            kwd.water_terrain_id = Some(WATER);
            let room = Room {
                room_id: WOOD_BRIDGE,
                terrain_id: BRIDGE,
                flags: room_flag::BUILDABLE | room_flag::PLACEABLE_ON_WATER
                    | room_flag::PLACEABLE_ON_LAVA,
                cost: 100,
                ..Room::default()
            };
            kwd.rooms.as_mut().unwrap().insert(WOOD_BRIDGE, room.clone());
            kwd.rooms_by_terrain_id.as_mut().unwrap().insert(BRIDGE, room);
            let variable_id = MiscType::WoodBridgeLifeOnLavaSeconds.value();
            kwd.vars.variables.insert(variable_id, ok_assets::kwd::variables::MiscVariable {
                variable_id,
                value: 5.0,
                ..Default::default()
            });
        })
    }

    #[test]
    fn accepted_bridge_builds_far_end_before_shore() {
        let (kwd, mut world) = bridge_world(WATER);
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        assert!(!world.is_buildable(&kwd, 4, 1, PLAYER, WOOD_BRIDGE));
        world.queue_room_build((2, 1), (4, 1), WOOD_BRIDGE, PLAYER);
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(4, 1).unwrap().terrain_id, BRIDGE);
        assert_eq!(world.tile(2, 1).unwrap().terrain_id, WATER);
        for _ in 0..2 {
            world.process_room_actions(&kwd);
        }
        let first = world.tile(4, 1).unwrap().room_id;
        assert!(first.is_some());
        for x in 2..=4 {
            let tile = world.tile(x, 1).unwrap();
            assert_eq!(tile.room_id, first);
            assert_eq!(tile.owner_id, PLAYER);
            assert_eq!(tile.mana_gain, 1);
            assert!(!world.has_wooden_bridge_decay(x, 1));
        }
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 700);
    }

    #[test]
    fn bridge_wave_does_not_build_or_charge_if_original_liquid_changed() {
        let (kwd, mut world) = bridge_world(WATER);
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        world.queue_room_build((2, 1), (4, 1), WOOD_BRIDGE, PLAYER);
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(4, 1).unwrap().terrain_id, BRIDGE);
        world.tile_mut(3, 1).unwrap().set_terrain_id(WATER_ALT);
        assert!(world.is_buildable(&kwd, 3, 1, PLAYER, WOOD_BRIDGE));
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(3, 1).unwrap().terrain_id, WATER_ALT);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 900);
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(2, 1).unwrap().terrain_id, BRIDGE);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 800);
    }

    #[test]
    fn newly_built_wooden_bridge_on_lava_expires_at_placement_time_plus_lifetime() {
        let (kwd, mut world) = bridge_world(LAVA);
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        world.game_time = 10.0;
        world.queue_room_build((2, 1), (2, 1), WOOD_BRIDGE, PLAYER);
        world.process_room_actions(&kwd);
        assert_eq!(world.tile(2, 1).unwrap().terrain_id, BRIDGE);
        assert!(world.has_wooden_bridge_decay(2, 1));
        assert_eq!(world.tile(2, 1).unwrap().mana_gain, 1);

        world.game_time = 14.9;
        world.tick_wooden_bridge_decay(&kwd);
        assert_eq!(world.tile(2, 1).unwrap().terrain_id, BRIDGE);
        world.game_time = 15.0;
        world.tick_wooden_bridge_decay(&kwd);
        let tile = world.tile(2, 1).unwrap();
        assert_eq!(tile.terrain_id, LAVA);
        assert_eq!(tile.mana_gain, 7);
        assert_eq!(tile.room_id, None);
        assert!(!world.has_wooden_bridge_decay(2, 1));
    }

    #[test]
    fn land_construction_keeps_health_gold_mana_and_texture_index() {
        let (kwd, mut world) = build_test_world(|_| {});
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1000), 0);
        let tile = world.tile_mut(4, 1).unwrap();
        tile.health = 19;
        tile.max_health = 71;
        tile.gold = 11;
        tile.mana_gain = 6;
        tile.random_texture_index = 13;
        world.queue_room_build((4, 1), (4, 1), 1, PLAYER);
        world.process_room_actions(&kwd);
        let tile = world.tile(4, 1).unwrap();
        assert_eq!(tile.terrain_id, TREASURY);
        assert_eq!((tile.health, tile.max_health, tile.gold), (19, 71, 11));
        assert_eq!((tile.mana_gain, tile.random_texture_index), (6, 13));
    }

    #[test]
    fn room_selection_completion_resets_walking_workers_and_jobs_outside_their_room() {
        use crate::movement::Route;
        use crate::world::research_work::test_research_work;

        let (kwd, mut world) = build_test_world(|_| {});
        let treasury = &kwd.rooms.as_ref().unwrap()[&1];
        world.build_room_tile(&kwd, 3, 2, treasury, PLAYER);
        let worker_walk = world.push_test_creature([1.0, 1.0], PLAYER, true, false);
        let worker_still = world.push_test_creature([1.0, 2.0], PLAYER, true, false);
        let research_walk = world.push_test_creature([4.0, 1.0], PLAYER, false, false);
        let research_inside = world.push_test_creature([2.0, 2.0], PLAYER, false, false);
        let route = || Route { target: (3, 2), face: None, waypoints: vec![[3.0, 2.0]] };
        for id in [worker_walk, worker_still] {
            world.creatures[id.0].ai_state = Some(AiState::Idle);
            world.creatures[id.0].state_started_at = 0.0;
        }
        world.creatures[worker_walk.0].navigation = Some(route());
        for id in [research_walk, research_inside] {
            let mut work = test_research_work(false);
            work.furniture_tile = (3, 2);
            work.destination = (3, 2);
            work.position = [3.0, 2.0];
            world.creatures[id.0].research_work = Some(work);
            world.creatures[id.0].ai_state = Some(AiState::Work);
            world.creatures[id.0].navigation = Some(route());
        }
        world.game_time = 42.0;

        world.reset_creatures(PLAYER);

        assert!(world.creatures[worker_walk.0].navigation().is_none());
        assert!(world.creatures[worker_walk.0].worker_lost_task);
        assert_eq!(world.creatures[worker_walk.0].state_started_at, 42.0);
        assert_eq!(world.creatures[worker_still.0].state_started_at, 0.0);
        assert!(!world.creatures[worker_still.0].worker_lost_task);
        assert_eq!(world.creatures[research_walk.0].ai_state, Some(AiState::Idle));
        assert!(world.creatures[research_walk.0].research_work.is_none());
        assert_eq!(world.creatures[research_inside.0].ai_state, Some(AiState::Work));
        assert!(world.creatures[research_inside.0].research_work.is_some());
        assert!(world.creatures[research_inside.0].navigation().is_some());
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
        world.queue_room_build((1, 1), (4, 1), 1, PLAYER);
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
        world.queue_room_build((1, 1), (4, 1), 1, PLAYER);
        world.process_room_actions(&kwd);

        let events = world.take_game_events();
        let laid: Vec<_> = events
            .iter()
            .filter(|event| event.event_type == GameEventType::RoomTilesLaid)
            .collect();
        assert_eq!(laid.len(), 1);
        assert_eq!(laid[0].tile, Some((1, 1)));
        assert_eq!(laid[0].subject_kind, Some(ThingFlag::Room));
        assert_eq!(laid[0].subject_id, 1);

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

        world.queue_room_sell((2, 2), (3, 2), PLAYER);
        // Волна на такт: (3, 2) — дверь, (2, 2) — тайл комнаты.
        world.process_room_actions(&kwd);
        world.process_room_actions(&kwd);

        assert_eq!(world.tile(2, 2).unwrap().terrain_id, ROCK, "тайл комнаты продан");
        assert!(world.door(id).is_some(), "дверь рамкой не продаётся");
        assert_eq!(world.tile(3, 2).unwrap().terrain_id, FLOOR);
    }
}
