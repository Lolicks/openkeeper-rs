//! Порт `toniarts.openkeeper.game.map.MapInformation` — правила
//! строительства, захвата, продажи, стен и свойств тайла.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use std::collections::{HashSet, VecDeque};

use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room};
use ok_assets::kwd::catalog2::{door_flag, Door, Trap};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;

use super::{TileState, World, WorldTrap, NEUTRAL_PLAYER_ID};
use crate::movement::position_tile;
use crate::navigation::Point;
use crate::researchable::ResearchableType;

/// Порт `KwdFile.ROOM_DUNGEON_HEART_ID`.
const ROOM_DUNGEON_HEART_ID: u8 = 5;

/// Порт `TrapPlacementValidator.WORKSHOP_ROOM_ID`.
pub const WORKSHOP_ROOM_ID: u8 = 10;

/// Порт `RoomPlacementValidator.Failure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomPlacementFailure {
    None,
    InvalidRoom,
    OutOfBounds,
    InvalidTerrain,
    BlockedByEntity,
    BridgeNotAnchored,
    BridgeNotConnected,
    NotEnoughGold,
}

/// Порт `RoomPlacementValidator.Result`.
#[derive(Debug, Clone)]
pub struct RoomPlacement {
    pub failure: RoomPlacementFailure,
    pub plots: Vec<Point>,
}

impl RoomPlacement {
    pub fn is_valid(&self) -> bool {
        self.failure == RoomPlacementFailure::None
    }

    fn invalid(failure: RoomPlacementFailure) -> Self {
        Self {
            failure,
            plots: Vec::new(),
        }
    }
}

/// Порт `TrapPlacementValidator.Failure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapPlacementFailure {
    None,
    InvalidTrap,
    NoWorkshop,
    OutOfBounds,
    InvalidTerrain,
    Occupied,
    NotEnoughGold,
}

/// Порт `DoorPlacementValidator.Failure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorPlacementFailure {
    None,
    InvalidDoor,
    OutOfBounds,
    InvalidTerrain,
    Occupied,
    NotBetweenWalls,
    NotEnoughGold,
}

/// Порт `TerrainClaimability.isClaimableFloor`: ничейный «пол», который при
/// полном здоровье превращается в другой террейн (Dirt Path, Mana Vault).
/// Это не `MapInformation.isClaimable` — здесь нет проверки соседства и
/// принадлежности игроку.
#[allow(dead_code)] // Классификатор миникарты складов ещё не перенесён.
pub fn is_claimable_floor(terrain: &Terrain) -> bool {
    !terrain.has_flag(terrain_flag::OWNABLE)
        && terrain.starting_health < terrain.max_health
        && terrain.terrain_id != terrain.max_health_type_terrain_id
}

impl World {
    /// Порт `MapInformation.isSelected(Point, playerId)`.
    pub fn is_selected(&self, x: u16, y: u16, player_id: u8) -> bool {
        self.tile(x, y)
            .is_some_and(|tile| tile.is_selected(player_id))
    }

    /// Порт `MapInformation.isTaggable(Point)`.
    pub fn is_taggable_tile(&self, kwd: &KwdFile, x: u16, y: u16) -> bool {
        self.tile(x, y)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::TAGGABLE))
    }

    /// Порт `MapInformation.isBuildableLand`: пол, на который можно ставить
    /// комнату, но не хранилище маны (у него те же флаги, но своя мана).
    pub fn is_buildable_land(terrain: &Terrain) -> bool {
        !terrain.has_flag(terrain_flag::SOLID)
            && terrain.has_flag(terrain_flag::OWNABLE)
            && !terrain.has_flag(terrain_flag::ROOM)
            && terrain.max_mana_gain == 0
    }

    /// Порт `MapInformation.isBuildable(p, playerId, roomId)`.
    pub fn is_buildable(
        &self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        player_id: u8,
        room_id: u8,
    ) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)) else {
            return false;
        };
        let Some(terrain) = self.terrain(kwd, tile) else {
            return false;
        };

        // Ownable tile is needed for land building (and needs to be owned by us)
        if room.has_flag(room_flag::PLACEABLE_ON_LAND)
            && Self::is_buildable_land(terrain)
            && tile.owner_id == player_id
        {
            return true;
        }

        // See if we are dealing with bridges
        if (room.has_flag(room_flag::PLACEABLE_ON_WATER)
            && terrain.has_flag(terrain_flag::WATER))
            || (room.has_flag(room_flag::PLACEABLE_ON_LAVA)
                && terrain.has_flag(terrain_flag::LAVA))
        {
            // We need to have an adjacent owned tile
            return self.has_adjacent_owned_path(kwd, tile, player_id);
        }

        false
    }

    /// Порт `MapInformation.hasAdjacentOwnedPath`.
    ///
    /// Java `WorldUtils.getSurroundingTiles(mapData, point, false)` включает
    /// сам тайл и четырёх соседей — повторяем это включение.
    fn has_adjacent_owned_path(&self, kwd: &KwdFile, tile: &TileState, player_id: u8) -> bool {
        let (x, y) = (i32::from(tile.x), i32::from(tile.y));
        let candidates = [(x, y), (x, y - 1), (x + 1, y), (x, y + 1), (x - 1, y)];
        for (nx, ny) in candidates {
            if nx < 0 || ny < 0 {
                continue;
            }
            let (Ok(nx), Ok(ny)) = (u16::try_from(nx), u16::try_from(ny)) else {
                continue;
            };
            let Some(neighbour) = self.tile(nx, ny) else {
                continue;
            };
            let Some(neighbour_terrain) = self.terrain(kwd, neighbour) else {
                continue;
            };
            if neighbour.owner_id == player_id
                && neighbour_terrain.has_flag(terrain_flag::OWNABLE)
                && !neighbour_terrain.has_flag(terrain_flag::SOLID)
            {
                return true;
            }
        }
        false
    }

    /// Порт `Keeper.isAlly` по данным уровня.
    fn player_is_ally(&self, kwd: &KwdFile, player_id: u8, other_id: u8) -> bool {
        if player_id == other_id {
            return true;
        }
        let (a, b) = (i32::from(player_id), i32::from(other_id));
        kwd.vars.player_alliances.iter().any(|alliance| {
            (alliance.player_id_one == a && alliance.player_id_two == b)
                || (alliance.player_id_one == b && alliance.player_id_two == a)
        })
    }

    /// Порт `MapInformation.isClaimable(tile, terrain, playerId)`.
    pub(super) fn is_claimable_tile_state(
        &self,
        kwd: &KwdFile,
        tile: &TileState,
        terrain: &Terrain,
        player_id: u8,
    ) -> bool {
        // See if the terrain is claimable at all
        let mut claimable = false;
        if terrain.has_flag(terrain_flag::ROOM) {
            // Somebody else's land can only be taken if it is attackable,
            // the Hero Lair and the Hero Gates are not
            if terrain.has_flag(terrain_flag::ATTACKABLE)
                && (tile.owner_id == NEUTRAL_PLAYER_ID
                    || !self.player_is_ally(kwd, player_id, tile.owner_id))
            {
                // A Dungeon Heart can't be claimed while its keeper is in the
                // game, only once it is destroyed
                let owner_in_game = self.players.contains(&tile.owner_id);
                let is_dungeon_heart = kwd
                    .rooms_by_terrain_id
                    .as_ref()
                    .and_then(|rooms| rooms.get(&terrain.terrain_id))
                    .is_some_and(|room| room.room_id == ROOM_DUNGEON_HEART_ID);
                claimable = !owner_in_game
                    || self.destroyed_players.contains(&tile.owner_id)
                    || !is_dungeon_heart;
            }
        } else if terrain.has_flag(terrain_flag::OWNABLE) {
            if terrain.has_flag(terrain_flag::ATTACKABLE)
                && (tile.owner_id == NEUTRAL_PLAYER_ID
                    || !self.player_is_ally(kwd, player_id, tile.owner_id))
            {
                claimable = true;
            }
        } else {
            claimable = terrain.max_health_type_terrain_id != terrain.terrain_id;
        }

        // In order to claim, it needs to be adjacent to your own tiles
        claimable && self.has_adjacent_owned_path(kwd, tile, player_id)
    }

    /// Порт `MapInformation.isClaimable(Point, playerId)`.
    pub fn is_claimable(&self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        let Some(terrain) = self.terrain(kwd, tile) else {
            return false;
        };
        self.is_claimable_tile_state(kwd, tile, terrain, player_id)
    }

    /// Порт `MapInformation.isClaimableTile`.
    pub fn is_claimable_tile(&self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        let Some(terrain) = self.terrain(kwd, tile) else {
            return false;
        };
        !terrain.has_flag(terrain_flag::ROOM)
            && !terrain.has_flag(terrain_flag::SOLID)
            && self.is_claimable_tile_state(kwd, tile, terrain, player_id)
    }

    /// Порт `MapInformation.isClaimableRoom`.
    pub fn is_claimable_room(&self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        let Some(terrain) = self.terrain(kwd, tile) else {
            return false;
        };
        terrain.has_flag(terrain_flag::ROOM)
            && self.is_claimable_tile_state(kwd, tile, terrain, player_id)
    }

    /// Порт `MapInformation.isClaimableWall`.
    pub fn is_claimable_wall(&self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        let Some(terrain) = self.terrain(kwd, tile) else {
            return false;
        };
        terrain.has_flag(terrain_flag::SOLID)
            && (!terrain.has_flag(terrain_flag::OWNABLE)
                || (tile.owner_id == NEUTRAL_PLAYER_ID && !tile.is_at_full_health()))
            && self.is_claimable_tile_state(kwd, tile, terrain, player_id)
    }

    /// Порт `MapInformation.isRepairableWall`.
    pub fn is_repairable_wall(&self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        let Some(terrain) = self.terrain(kwd, tile) else {
            return false;
        };
        !tile.is_selected(player_id)
            && tile.owner_id == player_id
            && terrain.has_flag(terrain_flag::SOLID)
            && terrain.has_flag(terrain_flag::OWNABLE)
            && !tile.is_at_full_health()
    }

    /// Порт `MapInformation.isSellable`.
    pub fn is_sellable(&self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        if tile.owner_id != player_id {
            return false;
        }
        let Some(terrain) = self.terrain(kwd, tile) else {
            return false;
        };
        terrain.has_flag(terrain_flag::ROOM)
            && kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&terrain.terrain_id))
                .is_some_and(|room| room.has_flag(room_flag::BUILDABLE))
    }

    /// Порт `MapInformation.isWater`.
    pub fn is_water(&self, kwd: &KwdFile, x: u16, y: u16) -> bool {
        self.tile(x, y)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::WATER))
    }

    /// Порт `MapInformation.isLava`.
    pub fn is_lava(&self, kwd: &KwdFile, x: u16, y: u16) -> bool {
        self.tile(x, y)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::LAVA))
    }

    /// Порт `MapInformation.isSolid`.
    pub fn is_solid(&self, kwd: &KwdFile, x: u16, y: u16) -> bool {
        self.tile(x, y)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID))
    }

    /// Порт `Keeper.setDestroyed` в объёме, нужном `MapInformation`.
    pub fn set_player_destroyed(&mut self, player_id: u8, destroyed: bool) {
        if destroyed {
            self.destroyed_players.insert(player_id);
        } else {
            self.destroyed_players.remove(&player_id);
        }
    }

    pub fn player_is_destroyed(&self, player_id: u8) -> bool {
        self.destroyed_players.contains(&player_id)
    }

    // ---- RoomPlacementValidator (Java controller/RoomPlacementValidator.java) ----

    /// Порт `RoomPlacementValidator.isConstructionBlockingObject`: только
    /// препятствия блокируют стройку; свободные предметы (золото, книги,
    /// ящики) не мешают — их подберут рабочие или поглотит комната.
    pub fn is_construction_blocking_object(object: Option<&GameObject>) -> bool {
        object.is_none_or(|object| object.has_flag(object_flag::OBSTACLE))
    }

    /// Порт `GameWorldController.isConstructionBlocked` (Java
    /// GameWorldController.java:505-515): на тайле стоит дверь, ловушка или
    /// блокирующий объект.
    pub(super) fn is_construction_blocked(&self, tile: Point) -> bool {
        if self.doors_at(tile).next().is_some() {
            return true;
        }
        // Ловушки на тайле: в Java сущности берутся из lookup позиций,
        // снятые (`removed`) там отсутствуют и не блокируют стройку.
        if self
            .traps
            .iter()
            .any(|trap| !trap.removed && trap.point == Some(tile))
        {
            return true;
        }
        self.objects().any(|(_, object)| {
            position_tile([object.position[0], object.position[2]]) == Some(tile)
                && self
                    .hand_catalog
                    .object_flags
                    .get(&object.object_id)
                    .is_none_or(|flags| flags & object_flag::OBSTACLE != 0)
        })
    }

    /// Порт `TrapPlacementValidator.isOwnFloor`: своя земля вне комнат,
    /// на которую ставятся ловушки и двери.
    pub fn is_own_floor(&self, kwd: &KwdFile, tile: &TileState, player_id: u8) -> bool {
        self.terrain(kwd, tile).is_some_and(|terrain| {
            tile.owner_id == player_id
                && terrain.has_flag(terrain_flag::OWNABLE)
                && !terrain.has_flag(terrain_flag::SOLID)
                && !terrain.has_flag(terrain_flag::ROOM)
        })
    }

    /// Порт `PlayerRoomControl.getTypeCount`: число комнат типа у игрока.
    pub fn room_type_count(&self, player_id: u8, room_id: u8) -> usize {
        self.rooms
            .iter()
            .filter(|room| {
                room.owner_id == player_id && room.room_id == room_id && !room.destroyed
            })
            .count()
    }

    /// Порт `RoomPlacementValidator.validate` (Java
    /// RoomPlacementValidator.java:66-96). Выделение прямоугольником:
    /// невалидные полы пропускаются, мост строится только целиком и должен
    /// иметь якорь на своей земле и связность одного типа местности.
    pub fn validate_room_placement(
        &self,
        kwd: &KwdFile,
        start: (f32, f32),
        end: (f32, f32),
        player_id: u8,
        room_id: u8,
        available_gold: i32,
    ) -> RoomPlacement {
        let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)) else {
            return RoomPlacement::invalid(RoomPlacementFailure::InvalidRoom);
        };
        if !room.has_flag(room_flag::BUILDABLE) {
            return RoomPlacement::invalid(RoomPlacementFailure::InvalidRoom);
        }

        let x1 = start.0.min(end.0) as i32;
        let x2 = start.0.max(end.0) as i32;
        let y1 = start.1.min(end.1) as i32;
        let y2 = start.1.max(end.1) as i32;
        if x1 < 0
            || y1 < 0
            || x2 >= i32::from(self.width)
            || y2 >= i32::from(self.height)
        {
            return RoomPlacement::invalid(RoomPlacementFailure::OutOfBounds);
        }

        let mut plots = Vec::with_capacity(((x2 - x1 + 1) * (y2 - y1 + 1)) as usize);
        for x in x1..=x2 {
            for y in y1..=y2 {
                plots.push((x as u16, y as u16));
            }
        }

        let result = if Self::room_is_bridge(room) {
            let start_point = (
                start.0.round() as i32,
                start.1.round() as i32,
            );
            let start_point = match (u16::try_from(start_point.0), u16::try_from(start_point.1)) {
                (Ok(x), Ok(y)) => (x, y),
                _ => (u16::MAX, u16::MAX),
            };
            self.validate_bridge_room(kwd, &plots, start_point, player_id, room)
        } else {
            self.validate_land_room(kwd, &plots, player_id, room_id)
        };
        if !result.is_valid() {
            return result;
        }

        // Только фактически построенные тайлы стоят золота.
        let cost = result.plots.len() as i64 * i64::from(room.cost);
        if cost > i64::from(available_gold) {
            return RoomPlacement::invalid(RoomPlacementFailure::NotEnoughGold);
        }
        result
    }

    /// Порт `GameWorldController.payForRoom` (Java GameWorldController.java:
    /// 517-523): списание `plotCount * room.cost`. Возвращает `false`, если
    /// золота не хватает.
    pub fn pay_for_room(&mut self, room: &Room, plot_count: usize, player_id: u8) -> bool {
        let cost = (plot_count as i32).wrapping_mul(i32::from(room.cost));
        if cost > self.keeper(player_id).map_or(0, |keeper| keeper.gold()) {
            return false;
        }
        self.substract_gold(cost, player_id);
        true
    }

    fn room_is_bridge(room: &Room) -> bool {
        room.has_flag(room_flag::PLACEABLE_ON_WATER)
            || room.has_flag(room_flag::PLACEABLE_ON_LAVA)
    }

    fn validate_land_room(
        &self,
        kwd: &KwdFile,
        plots: &[Point],
        player_id: u8,
        room_id: u8,
    ) -> RoomPlacement {
        let mut buildable = Vec::with_capacity(plots.len());
        let mut blocked_by_entity = false;
        for &plot in plots {
            if !self.is_buildable(kwd, plot.0, plot.1, player_id, room_id) {
                continue;
            }
            if self.is_construction_blocked(plot) {
                blocked_by_entity = true;
                continue;
            }
            buildable.push(plot);
        }
        if buildable.is_empty() {
            return RoomPlacement::invalid(if blocked_by_entity {
                RoomPlacementFailure::BlockedByEntity
            } else {
                RoomPlacementFailure::InvalidTerrain
            });
        }
        RoomPlacement {
            failure: RoomPlacementFailure::None,
            plots: buildable,
        }
    }

    fn validate_bridge_room(
        &self,
        kwd: &KwdFile,
        plots: &[Point],
        start: Point,
        player_id: u8,
        room: &Room,
    ) -> RoomPlacement {
        let selected: HashSet<Point> = plots.iter().copied().collect();
        for &plot in plots {
            let Some(tile) = self.tile(plot.0, plot.1) else {
                return RoomPlacement::invalid(RoomPlacementFailure::InvalidTerrain);
            };
            let Some(terrain) = self.terrain(kwd, tile) else {
                return RoomPlacement::invalid(RoomPlacementFailure::InvalidTerrain);
            };
            let compatible = (room.has_flag(room_flag::PLACEABLE_ON_WATER)
                && terrain.has_flag(terrain_flag::WATER))
                || (room.has_flag(room_flag::PLACEABLE_ON_LAVA)
                    && terrain.has_flag(terrain_flag::LAVA));
            if !compatible {
                return RoomPlacement::invalid(RoomPlacementFailure::InvalidTerrain);
            }
            if self.is_construction_blocked(plot) {
                return RoomPlacement::invalid(RoomPlacementFailure::BlockedByEntity);
            }
        }

        if !self.start_has_adjacent_owned_tile(kwd, start, player_id) {
            return RoomPlacement::invalid(RoomPlacementFailure::BridgeNotAnchored);
        }

        let mut open = VecDeque::new();
        let mut connected = HashSet::new();
        open.push_back(start);
        connected.insert(start);
        while let Some(current) = open.pop_front() {
            let Some(current_tile) = self.tile(current.0, current.1) else {
                continue;
            };
            let terrain_id = current_tile.terrain_id;
            for neighbour in self.surrounding_five(current) {
                if !selected.contains(&neighbour) || connected.contains(&neighbour) {
                    continue;
                }
                let same_terrain = self
                    .tile(neighbour.0, neighbour.1)
                    .is_some_and(|tile| tile.terrain_id == terrain_id);
                if same_terrain {
                    connected.insert(neighbour);
                    open.push_back(neighbour);
                }
            }
        }

        if connected.len() == plots.len() {
            RoomPlacement {
                failure: RoomPlacementFailure::None,
                plots: plots.to_vec(),
            }
        } else {
            RoomPlacement::invalid(RoomPlacementFailure::BridgeNotConnected)
        }
    }

    fn start_has_adjacent_owned_tile(
        &self,
        kwd: &KwdFile,
        start: Point,
        player_id: u8,
    ) -> bool {
        self.surrounding_five(start).into_iter().any(|point| {
            self.tile(point.0, point.1).is_some_and(|tile| {
                tile.owner_id == player_id
                    && self.terrain(kwd, tile).is_some_and(|terrain| {
                        terrain.has_flag(terrain_flag::OWNABLE)
                            && !terrain.has_flag(terrain_flag::SOLID)
                    })
            })
        })
    }

    /// `WorldUtils.getSurroundingTiles(..., false)`: сам тайл и четыре
    /// соседа, только существующие на карте.
    fn surrounding_five(&self, point: Point) -> Vec<Point> {
        let (x, y) = (i32::from(point.0), i32::from(point.1));
        let mut points = Vec::with_capacity(5);
        for (nx, ny) in [(x, y), (x, y - 1), (x + 1, y), (x, y + 1), (x - 1, y)] {
            if nx < 0 || ny < 0 {
                continue;
            }
            let (Ok(nx), Ok(ny)) = (u16::try_from(nx), u16::try_from(ny)) else {
                continue;
            };
            if self.tile(nx, ny).is_some() {
                points.push((nx, ny));
            }
        }
        points
    }

    // ---- TrapPlacementValidator (Java controller/TrapPlacementValidator.java) ----

    /// Порт `GameWorldController.getTrapBlockingTiles`: тайл занят, если на
    /// нём уже стоит ловушка или дверь (включая чертежи).
    /// Проверка места ловушки/двери: двери по индексу, ловушки по точке.
    /// Снятые ловушки (`removed` — продана или уничтожена) не занимают
    /// тайл: в Java сущность удалена из lookup позиций.
    fn trap_or_door_at(&self, tile: Point) -> bool {
        self.doors_at(tile).next().is_some()
            || self
                .traps
                .iter()
                .any(|trap| !trap.removed && trap.point == Some(tile))
    }

    /// Порт `TrapPlacementValidator.validate` (Java
    /// TrapPlacementValidator.java:67-96): ловушка ставится на свою землю
    /// вне комнат, только при своей Мастерской, на свободный тайл, за
    /// стоимость ловушки.
    pub fn validate_trap_placement(
        &self,
        kwd: &KwdFile,
        tile: (i32, i32),
        player_id: u8,
        trap_id: u8,
        has_workshop: bool,
        available_gold: i32,
    ) -> TrapPlacementFailure {
        let Some(trap) = kwd.traps.as_ref().and_then(|traps| traps.get(&trap_id)) else {
            return TrapPlacementFailure::InvalidTrap;
        };
        if !has_workshop {
            return TrapPlacementFailure::NoWorkshop;
        }
        let Some(point) = tile_to_point(tile) else {
            return TrapPlacementFailure::OutOfBounds;
        };
        let Some(map_tile) = self.tile(point.0, point.1) else {
            return TrapPlacementFailure::OutOfBounds;
        };
        if !self.is_own_floor(kwd, map_tile, player_id) {
            return TrapPlacementFailure::InvalidTerrain;
        }
        if self.trap_or_door_at(point) {
            return TrapPlacementFailure::Occupied;
        }
        if i32::from(trap.gold_cost) > available_gold {
            return TrapPlacementFailure::NotEnoughGold;
        }
        TrapPlacementFailure::None
    }

    /// Порт `GameWorldController.placeTrap` (Java GameWorldController.java:
    /// 1838-1877): проверка доступности ловушки (research), валидация,
    /// списание золота и чертёж ловушки для Мастерской.
    pub fn place_trap(
        &mut self,
        kwd: &KwdFile,
        trap_id: u8,
        tile: (i32, i32),
        player_id: u8,
    ) -> TrapPlacementFailure {
        let Some(trap) = kwd.traps.as_ref().and_then(|traps| traps.get(&trap_id)) else {
            return TrapPlacementFailure::InvalidTrap;
        };
        let Some(keeper) = self.keeper(player_id) else {
            return TrapPlacementFailure::InvalidTrap;
        };
        // Java: `researchableEntity == null || !isDiscovered()` — молча выходим.
        if !keeper
            .available_researchable(ResearchableType::Trap, i16::from(trap_id))
            .is_some_and(|entity| entity.is_discovered())
        {
            return TrapPlacementFailure::InvalidTrap;
        }
        let has_workshop = self.room_type_count(player_id, WORKSHOP_ROOM_ID) > 0;
        let available_gold = keeper.gold();
        let failure = self.validate_trap_placement(
            kwd,
            tile,
            player_id,
            trap_id,
            has_workshop,
            available_gold,
        );
        if failure != TrapPlacementFailure::None {
            return failure;
        }
        if !self.pay_for_trap(trap, player_id) {
            return TrapPlacementFailure::NotEnoughGold;
        }
        let point = tile_to_point(tile).expect("validated trap tile");
        self.blueprints.push(super::manufacture::Blueprint::Trap(self.traps.len()));
        self.traps.push(WorldTrap {
            trap_id,
            owner_id: player_id,
            // `TrapsController.loadTrap(..., blueprint = true)`: `setArmed`
            // не вызывается, `Mana` нет.
            armed: false,
            mana_generation: 0,
            point: Some(point),
            blueprint: true,
            hidden: trap.flags & ok_assets::kwd::catalog2::trap_flag::INVISIBLE != 0,
            // `setArmed` для чертежа не вызывается: `Health`/`HealthGain` нет.
            health: 0,
            max_health: 0,
            health_gain: 0,
            health_gain_time: None,
            recharged_time: 0.0,
            charge_start_time: None,
            threat: 0,
            threat_end_time: 0.0,
            removed: false,
        });
        // `TaskManager.processTick`: появление чертежа ловушки будит существ
        // владельца (идти на работу, а бездельникам — выбирать заново).
        self.reset_creatures(player_id);
        TrapPlacementFailure::None
    }

    /// Порт `GameWorldController.payForTrap`.
    pub fn pay_for_trap(&mut self, trap: &Trap, player_id: u8) -> bool {
        let cost = i32::from(trap.gold_cost);
        if cost > self.keeper(player_id).map_or(0, |keeper| keeper.gold()) {
            return false;
        }
        self.substract_gold(cost, player_id);
        true
    }

    // ---- DoorPlacementValidator (Java controller/DoorPlacementValidator.java) ----

    /// Порт `DoorPlacementValidator.validate` (Java
    /// DoorPlacementValidator.java:62-92): дверь ставится на свою землю вне
    /// комнат, на свободный тайл, между стенами (баррикаде стены не нужны),
    /// за стоимость двери.
    pub fn validate_door_placement(
        &self,
        kwd: &KwdFile,
        tile: (i32, i32),
        player_id: u8,
        door_id: u8,
        available_gold: i32,
    ) -> DoorPlacementFailure {
        let Some(door) = kwd.doors.as_ref().and_then(|doors| doors.get(&door_id)) else {
            return DoorPlacementFailure::InvalidDoor;
        };
        let Some(point) = tile_to_point(tile) else {
            return DoorPlacementFailure::OutOfBounds;
        };
        let Some(map_tile) = self.tile(point.0, point.1) else {
            return DoorPlacementFailure::OutOfBounds;
        };
        if !self.is_own_floor(kwd, map_tile, player_id) {
            return DoorPlacementFailure::InvalidTerrain;
        }
        if self.trap_or_door_at(point) {
            return DoorPlacementFailure::Occupied;
        }
        let barricade = door.flags & door_flag::IS_BARRICADE != 0;
        if !barricade
            && !self.is_between_walls_east_and_west(kwd, i32::from(point.0), i32::from(point.1))
            && !self.is_between_walls_north_and_south(kwd, i32::from(point.0), i32::from(point.1))
        {
            return DoorPlacementFailure::NotBetweenWalls;
        }
        if i32::from(door.gold_cost) > available_gold {
            return DoorPlacementFailure::NotEnoughGold;
        }
        DoorPlacementFailure::None
    }

    /// Порт `DoorPlacementValidator.isBetweenWallsEastAndWest`.
    pub fn is_between_walls_east_and_west(&self, kwd: &KwdFile, x: i32, y: i32) -> bool {
        self.is_wall(kwd, x - 1, y) && self.is_wall(kwd, x + 1, y)
    }

    /// Порт `DoorPlacementValidator.isBetweenWallsNorthAndSouth`.
    pub fn is_between_walls_north_and_south(&self, kwd: &KwdFile, x: i32, y: i32) -> bool {
        self.is_wall(kwd, x, y - 1) && self.is_wall(kwd, x, y + 1)
    }

    fn is_wall(&self, kwd: &KwdFile, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 {
            return false;
        }
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return false;
        };
        self.tile(x, y)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID))
    }

    /// Порт `GameWorldController.placeDoor` (Java GameWorldController.java:
    /// 1789-1826): проверка доступности двери (research), валидация,
    /// списание `gold_cost` и чертёж двери.
    pub fn place_door(
        &mut self,
        kwd: &KwdFile,
        door_id: u8,
        tile: (i32, i32),
        player_id: u8,
    ) -> DoorPlacementFailure {
        let Some(door) = kwd.doors.as_ref().and_then(|doors| doors.get(&door_id)) else {
            return DoorPlacementFailure::InvalidDoor;
        };
        let Some(keeper) = self.keeper(player_id) else {
            return DoorPlacementFailure::InvalidDoor;
        };
        // Java: `researchableEntity == null || !isDiscovered()` — молча выходим.
        if !keeper
            .available_researchable(ResearchableType::Door, i16::from(door_id))
            .is_some_and(|entity| entity.is_discovered())
        {
            return DoorPlacementFailure::InvalidDoor;
        }
        let available_gold = keeper.gold();
        let failure =
            self.validate_door_placement(kwd, tile, player_id, door_id, available_gold);
        if failure != DoorPlacementFailure::None {
            return failure;
        }
        if !self.pay_for_door(door, player_id) {
            return DoorPlacementFailure::NotEnoughGold;
        }
        let point = tile_to_point(tile).expect("validated door tile");
        if self
            .add_door_blueprint(kwd, point, door_id, player_id)
            .is_none()
        {
            return DoorPlacementFailure::InvalidTerrain;
        }
        // `TaskManager.processTick`: чертеж двери будит существ владельца.
        self.reset_creatures(player_id);
        DoorPlacementFailure::None
    }

    /// Порт `GameWorldController.payForDoor`.
    pub fn pay_for_door(&mut self, door: &Door, player_id: u8) -> bool {
        let cost = i32::from(door.gold_cost);
        if cost > self.keeper(player_id).map_or(0, |keeper| keeper.gold()) {
            return false;
        }
        self.substract_gold(cost, player_id);
        true
    }
}

/// `WorldUtils.vectorToPoint`/`MapData.getTile`: координаты выделения могут
/// быть отрицательными или за картой — тогда `None`.
fn tile_to_point(tile: (i32, i32)) -> Option<Point> {
    Some((
        u16::try_from(tile.0).ok()?,
        u16::try_from(tile.1).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, Player, Room, TileConstruction};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::researchable::ResearchableEntity;

    const PLAYER: u8 = 3;
    const NEUTRAL: u8 = 2;

    const LAND: u8 = 1;
    const ROOM: u8 = 2;
    const WALL: u8 = 3;
    const HEART: u8 = 4;
    const MANA_VAULT: u8 = 5;
    const PATH: u8 = 6;
    const BUILDABLE_ROOM_ID: u8 = 7;
    const HEART_ROOM_ID: u8 = 5;

    fn terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    fn room(room_id: u8, flags: u32) -> Room {
        Room {
            room_id,
            flags,
            ..Room::default()
        }
    }

    /// 3×3: свой пол, нейтральный тайл, стены, комната и Сердце Подземелья.
    fn world() -> (KwdFile, World) {
        let mut tiles = Vec::new();
        for y in 0..3u32 {
            for x in 0..3u32 {
                let (terrain_id, player_id) = match (x, y) {
                    (0, 0) => (HEART, NEUTRAL),
                    (0, 2) => (ROOM, PLAYER),
                    (2, 0) => (WALL, NEUTRAL),
                    (2, 1) => (WALL, PLAYER),
                    (2, 2) => (LAND, NEUTRAL),
                    _ => (LAND, PLAYER),
                };
                tiles.push(Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }

        let terrains = [
            (LAND, terrain(LAND, terrain_flag::OWNABLE | terrain_flag::ATTACKABLE)),
            (
                ROOM,
                terrain(ROOM, terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE),
            ),
            (
                WALL,
                terrain(WALL, terrain_flag::OWNABLE | terrain_flag::SOLID | terrain_flag::ATTACKABLE),
            ),
            (
                HEART,
                terrain(HEART, terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE),
            ),
            (
                MANA_VAULT,
                Terrain {
                    max_mana_gain: 1,
                    ..terrain(MANA_VAULT, terrain_flag::OWNABLE)
                },
            ),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>();

        let rooms_by_terrain = [
            (
                ROOM,
                room(
                    BUILDABLE_ROOM_ID,
                    room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                ),
            ),
            (HEART, room(HEART_ROOM_ID, room_flag::PLACEABLE_ON_LAND)),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>();
        let rooms = [
            (
                BUILDABLE_ROOM_ID,
                room(
                    BUILDABLE_ROOM_ID,
                    room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                ),
            ),
            (HEART_ROOM_ID, room(HEART_ROOM_ID, room_flag::PLACEABLE_ON_LAND)),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>();

        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms: Some(rooms),
            rooms_by_terrain_id: Some(rooms_by_terrain),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[NEUTRAL, PLAYER]).expect("world");
        (kwd, world)
    }

    #[test]
    fn buildable_land_rules_match_java() {
        let (kwd, world) = world();
        assert!(world.is_buildable(&kwd, 1, 1, PLAYER, BUILDABLE_ROOM_ID));
        // Хранилище маны — не пол для комнат.
        assert!(!World::is_buildable_land(&kwd.terrain_tiles.as_ref().unwrap()[&MANA_VAULT]));
        // Чужая комната — не своя земля.
        assert!(!world.is_buildable(&kwd, 0, 2, NEUTRAL, BUILDABLE_ROOM_ID));
    }

    #[test]
    fn claimable_tile_needs_attackable_neutral_and_adjacent_owned() {
        let (kwd, world) = world();
        assert!(world.is_claimable_tile(&kwd, 2, 2, PLAYER));
        // Свой тайл захватывать не нужно.
        assert!(!world.is_claimable_tile(&kwd, 1, 1, PLAYER));
        // Не у границы своих владений.
        assert!(!world.is_claimable_tile(&kwd, 0, 2, NEUTRAL));
    }

    #[test]
    fn walls_repair_and_claim_rules_match_java() {
        let (kwd, mut world) = world();
        world.tile_mut(2, 1).unwrap().health = 50;
        world.tile_mut(2, 0).unwrap().health = 50;

        // Своя повреждённая стена чинится, целая — нет.
        assert!(world.is_repairable_wall(&kwd, 2, 1, PLAYER));
        world.tile_mut(2, 1).unwrap().health = 100;
        assert!(!world.is_repairable_wall(&kwd, 2, 1, PLAYER));

        // Нейтральная повреждённая стена захватывается, целая — нет.
        assert!(world.is_claimable_wall(&kwd, 2, 0, PLAYER));
        world.tile_mut(2, 0).unwrap().health = 100;
        assert!(!world.is_claimable_wall(&kwd, 2, 0, PLAYER));
    }

    #[test]
    fn dungeon_heart_is_claimable_only_after_its_keeper_is_destroyed() {
        let (kwd, mut world) = world();
        assert!(!world.is_claimable_room(&kwd, 0, 0, PLAYER));

        world.set_player_destroyed(NEUTRAL, true);
        assert!(world.player_is_destroyed(NEUTRAL));
        assert!(world.is_claimable_room(&kwd, 0, 0, PLAYER));
    }

    #[test]
    fn own_buildable_room_is_sellable() {
        let (kwd, world) = world();
        assert!(world.is_sellable(&kwd, 0, 2, PLAYER));
        assert!(!world.is_sellable(&kwd, 0, 2, NEUTRAL));
        assert!(!world.is_sellable(&kwd, 1, 1, PLAYER));
    }

    #[test]
    fn water_lava_and_solid_follow_terrain_flags() {
        let (kwd, world) = world();
        assert!(world.is_solid(&kwd, 2, 0));
        assert!(!world.is_solid(&kwd, 1, 1));
        assert!(!world.is_water(&kwd, 1, 1));
        assert!(!world.is_lava(&kwd, 1, 1));
    }

    #[test]
    fn claimable_floor_matches_java() {
        // Ничейный террейн, который лечится до другого типа.
        let mut path = terrain(PATH, terrain_flag::ATTACKABLE);
        path.starting_health = 50;
        path.max_health = 100;
        path.max_health_type_terrain_id = LAND;
        assert!(is_claimable_floor(&path));

        // Ownable — не «пол» для захвата лечением.
        let mut ownable = terrain(LAND, terrain_flag::OWNABLE);
        ownable.starting_health = 50;
        ownable.max_health_type_terrain_id = PATH;
        assert!(!is_claimable_floor(&ownable));

        // Уже полное здоровье или совпадающий тип — нет.
        path.starting_health = 100;
        assert!(!is_claimable_floor(&path));
        path.starting_health = 50;
        path.max_health_type_terrain_id = PATH;
        assert!(!is_claimable_floor(&path));
    }

    // ---- E25/E26/E27: валидаторы комнат, ловушек и дверей ----

    use crate::world::{FLOOR_HEIGHT, WorldObject};

    const PL_PLAYER: u8 = 3;
    const PL_LAND: u8 = 1;
    const PL_ROCK: u8 = 2;
    const PL_WATER: u8 = 3;
    const PL_WATER2: u8 = 4;
    const PL_TREASURY: u8 = 5;
    const PL_WORKSHOP: u8 = 6;
    const PL_BUILDABLE_ROOM_ID: u8 = 7;
    const PL_BRIDGE_ROOM_ID: u8 = 8;
    const PL_TREASURY_ROOM_ID: u8 = 9;
    const PL_WORKSHOP_ROOM_ID: u8 = 10;
    const PL_TRAP_ID: u8 = 1;
    const PL_DOOR_ID: u8 = 1;
    const PL_BARRICADE_ID: u8 = 2;
    const PL_OBSTACLE_OBJECT_ID: u8 = 50;

    fn placement_room(
        room_id: u8,
        name: &str,
        terrain_id: u8,
        flags: u32,
        cost: u16,
    ) -> Room {
        Room {
            room_id,
            name: name.to_string(),
            terrain_id,
            tile_construction: TileConstruction::Normal,
            flags,
            cost,
            ..Room::default()
        }
    }

    /// 8×5: Сокровищница (x=0), своя земля, скалы, вода для моста,
    /// стены для двери (3,1)/(5,1), Мастерская (x=7) и каталог.
    fn placement_world() -> (KwdFile, World) {
        let width = 8u16;
        let height = 5u16;
        let layout = |x: u16, y: u16| -> (u8, u8) {
            match (x, y) {
                (0, _) => (PL_TREASURY, PL_PLAYER),
                (7, _) => (PL_WORKSHOP, PL_PLAYER),
                (1, 4) | (3, 4) => (PL_WATER, NEUTRAL_PLAYER_ID),
                (2, 4) => (PL_WATER2, NEUTRAL_PLAYER_ID),
                (1, _) => (PL_LAND, PL_PLAYER),
                (2, _) => (PL_ROCK, NEUTRAL_PLAYER_ID),
                (3, 1) | (5, 1) => (PL_ROCK, NEUTRAL_PLAYER_ID),
                (3, _) | (5, _) | (6, _) => (PL_LAND, PL_PLAYER),
                (4, 1) => (PL_LAND, PL_PLAYER),
                (4, _) => (PL_ROCK, NEUTRAL_PLAYER_ID),
                _ => (PL_LAND, PL_PLAYER),
            }
        };

        let mut tiles = Vec::with_capacity(usize::from(width * height));
        for y in 0..height {
            for x in 0..width {
                let (terrain_id, player_id) = layout(x, y);
                tiles.push(Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }

        let terrains: BTreeMap<u8, Terrain> = [
            (PL_LAND, terrain(PL_LAND, terrain_flag::OWNABLE | terrain_flag::ATTACKABLE)),
            (PL_ROCK, terrain(PL_ROCK, terrain_flag::SOLID | terrain_flag::ATTACKABLE)),
            (PL_WATER, terrain(PL_WATER, terrain_flag::WATER)),
            (PL_WATER2, terrain(PL_WATER2, terrain_flag::WATER)),
            (
                PL_TREASURY,
                terrain(
                    PL_TREASURY,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                ),
            ),
            (
                PL_WORKSHOP,
                terrain(
                    PL_WORKSHOP,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                ),
            ),
        ]
        .into_iter()
        .collect();

        let rooms: BTreeMap<u8, Room> = [
            (
                PL_BUILDABLE_ROOM_ID,
                placement_room(
                    PL_BUILDABLE_ROOM_ID,
                    "Buildable",
                    PL_LAND,
                    room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                    100,
                ),
            ),
            (
                PL_BRIDGE_ROOM_ID,
                placement_room(
                    PL_BRIDGE_ROOM_ID,
                    "Bridge",
                    PL_WATER,
                    room_flag::PLACEABLE_ON_WATER | room_flag::BUILDABLE,
                    50,
                ),
            ),
            (
                PL_TREASURY_ROOM_ID,
                placement_room(
                    PL_TREASURY_ROOM_ID,
                    "Treasury",
                    PL_TREASURY,
                    room_flag::PLACEABLE_ON_LAND,
                    0,
                ),
            ),
            (
                PL_WORKSHOP_ROOM_ID,
                placement_room(
                    PL_WORKSHOP_ROOM_ID,
                    "Workshop",
                    PL_WORKSHOP,
                    room_flag::PLACEABLE_ON_LAND,
                    0,
                ),
            ),
        ]
        .into_iter()
        .collect();
        let rooms_by_terrain: BTreeMap<u8, Room> = [
            (PL_TREASURY, rooms[&PL_TREASURY_ROOM_ID].clone()),
            (PL_WORKSHOP, rooms[&PL_WORKSHOP_ROOM_ID].clone()),
        ]
        .into_iter()
        .collect();

        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(width),
                height: u32::from(height),
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms: Some(rooms),
            rooms_by_terrain_id: Some(rooms_by_terrain),
            players: Some(
                [(
                    PL_PLAYER,
                    Player {
                        player_id: PL_PLAYER,
                        ..Player::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            traps: Some(
                [(
                    PL_TRAP_ID,
                    Trap {
                        trap_id: PL_TRAP_ID,
                        gold_cost: 200,
                        health: 100,
                        ..Trap::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            doors: Some(
                [
                    (
                        PL_DOOR_ID,
                        Door {
                            door_id: PL_DOOR_ID,
                            gold_cost: 300,
                            health: 100,
                            ..Door::default()
                        },
                    ),
                    (
                        PL_BARRICADE_ID,
                        Door {
                            door_id: PL_BARRICADE_ID,
                            gold_cost: 100,
                            health: 100,
                            flags: door_flag::IS_BARRICADE,
                            ..Door::default()
                        },
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            objects: Some(
                [
                    (
                        1u8,
                        GameObject {
                            object_id: 1,
                            ..GameObject::default()
                        },
                    ),
                    (
                        PL_OBSTACLE_OBJECT_ID,
                        GameObject {
                            object_id: PL_OBSTACLE_OBJECT_ID,
                            flags: object_flag::OBSTACLE,
                            ..GameObject::default()
                        },
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        for kind in [
            ok_assets::kwd::variables::MiscType::MaxGoldPerTreasuryTile,
            ok_assets::kwd::variables::MiscType::MaxGoldPerDungeonHeartTile,
        ] {
            let variable_id = kind.value();
            kwd.vars.variables.insert(
                variable_id,
                ok_assets::kwd::variables::MiscVariable {
                    variable_id,
                    value: 1000.0,
                    ..Default::default()
                },
            );
        }
        let mut world = World::new(&kwd, &[PL_PLAYER]).expect("world");
        // Сокровищница хранит золото; платить можно только из неё.
        assert_eq!(world.add_gold(&kwd, PL_PLAYER, None, 1000), 0);
        (kwd, world)
    }

    fn obstacle_at(x: u16, y: u16) -> WorldObject {
        WorldObject {
            object_id: PL_OBSTACLE_OBJECT_ID,
            owner_id: NEUTRAL_PLAYER_ID,
            position: [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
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
        }
    }

    fn discover(world: &mut World, kind: ResearchableType, id: u8) {
        world
            .research
            .keeper_mut(PL_PLAYER)
            .expect("keeper")
            .add_available_researchable(ResearchableEntity::with_discovered(
                i16::from(id),
                true,
                kind,
            ));
    }

    #[test]
    fn room_placement_validation_allows_and_rejects() {
        let (kwd, world) = placement_world();

        let ok = world.validate_room_placement(
            &kwd,
            (1.0, 1.0),
            (1.0, 2.0),
            PL_PLAYER,
            PL_BUILDABLE_ROOM_ID,
            1000,
        );
        assert!(ok.is_valid());
        assert_eq!(ok.plots, vec![(1, 1), (1, 2)]);

        // Не BUILDABLE комната.
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (1.0, 1.0),
                    (1.0, 1.0),
                    PL_PLAYER,
                    PL_TREASURY_ROOM_ID,
                    1000,
                )
                .failure,
            RoomPlacementFailure::InvalidRoom
        );
        // За границей карты.
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (1.0, 1.0),
                    (9.0, 1.0),
                    PL_PLAYER,
                    PL_BUILDABLE_ROOM_ID,
                    1000,
                )
                .failure,
            RoomPlacementFailure::OutOfBounds
        );
        // Скала не является полом для комнаты.
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (2.0, 0.0),
                    (2.0, 0.0),
                    PL_PLAYER,
                    PL_BUILDABLE_ROOM_ID,
                    1000,
                )
                .failure,
            RoomPlacementFailure::InvalidTerrain
        );
        // Стоимость: 2 тайла по 100 при 50 золота.
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (1.0, 1.0),
                    (1.0, 2.0),
                    PL_PLAYER,
                    PL_BUILDABLE_ROOM_ID,
                    50,
                )
                .failure,
            RoomPlacementFailure::NotEnoughGold
        );
    }

    #[test]
    fn room_placement_is_blocked_by_obstacle_object() {
        let (kwd, mut world) = placement_world();
        world.push_object(obstacle_at(1, 0));

        let result = world.validate_room_placement(
            &kwd,
            (1.0, 0.0),
            (1.0, 0.0),
            PL_PLAYER,
            PL_BUILDABLE_ROOM_ID,
            1000,
        );
        assert_eq!(result.failure, RoomPlacementFailure::BlockedByEntity);
    }

    #[test]
    fn bridge_placement_needs_anchor_and_connectivity() {
        let (kwd, mut world) = placement_world();

        // Один тайл воды у своей земли (1,3) — якорь есть.
        let ok = world.validate_room_placement(
            &kwd,
            (1.0, 4.0),
            (1.0, 4.0),
            PL_PLAYER,
            PL_BRIDGE_ROOM_ID,
            1000,
        );
        assert!(ok.is_valid());
        assert_eq!(ok.plots, vec![(1, 4)]);

        // Средний тайл другого типа воды: мост не связан.
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (1.0, 4.0),
                    (3.0, 4.0),
                    PL_PLAYER,
                    PL_BRIDGE_ROOM_ID,
                    1000,
                )
                .failure,
            RoomPlacementFailure::BridgeNotConnected
        );
        // (2,4) окружён только водой/скалой — якоря на своей земле нет.
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (2.0, 4.0),
                    (2.0, 4.0),
                    PL_PLAYER,
                    PL_BRIDGE_ROOM_ID,
                    1000,
                )
                .failure,
            RoomPlacementFailure::BridgeNotAnchored
        );
        // Комната-мост требует воду/лаву.
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (1.0, 3.0),
                    (1.0, 3.0),
                    PL_PLAYER,
                    PL_BRIDGE_ROOM_ID,
                    1000,
                )
                .failure,
            RoomPlacementFailure::InvalidTerrain
        );
        // Препятствие на выбранном тайле воды.
        world.push_object(obstacle_at(1, 4));
        assert_eq!(
            world
                .validate_room_placement(
                    &kwd,
                    (1.0, 4.0),
                    (1.0, 4.0),
                    PL_PLAYER,
                    PL_BRIDGE_ROOM_ID,
                    1000,
                )
                .failure,
            RoomPlacementFailure::BlockedByEntity
        );
    }

    #[test]
    fn room_payment_deducts_gold_and_rejects_when_short() {
        let (kwd, mut world) = placement_world();
        let room = kwd.rooms.as_ref().unwrap()[&PL_BUILDABLE_ROOM_ID].clone();
        assert_eq!(world.keeper(PL_PLAYER).unwrap().gold(), 1000);

        assert!(world.pay_for_room(&room, 3, PL_PLAYER));
        assert_eq!(world.keeper(PL_PLAYER).unwrap().gold(), 700);

        // 8 тайлов * 100 > 700 — отказ без списания.
        assert!(!world.pay_for_room(&room, 8, PL_PLAYER));
        assert_eq!(world.keeper(PL_PLAYER).unwrap().gold(), 700);
    }

    #[test]
    fn trap_placement_validation_allows_and_rejects() {
        let (kwd, mut world) = placement_world();

        assert_eq!(
            world.validate_trap_placement(&kwd, (1, 0), PL_PLAYER, PL_TRAP_ID, true, 1000),
            TrapPlacementFailure::None
        );
        // Без Мастерской нельзя.
        assert_eq!(
            world.validate_trap_placement(&kwd, (1, 0), PL_PLAYER, PL_TRAP_ID, false, 1000),
            TrapPlacementFailure::NoWorkshop
        );
        // Неизвестная ловушка.
        assert_eq!(
            world.validate_trap_placement(&kwd, (1, 0), PL_PLAYER, 99, true, 1000),
            TrapPlacementFailure::InvalidTrap
        );
        // Скала и комната — не своя земля вне комнат.
        assert_eq!(
            world.validate_trap_placement(&kwd, (2, 0), PL_PLAYER, PL_TRAP_ID, true, 1000),
            TrapPlacementFailure::InvalidTerrain
        );
        assert_eq!(
            world.validate_trap_placement(&kwd, (0, 0), PL_PLAYER, PL_TRAP_ID, true, 1000),
            TrapPlacementFailure::InvalidTerrain
        );
        // Вне карты.
        assert_eq!(
            world.validate_trap_placement(&kwd, (99, 0), PL_PLAYER, PL_TRAP_ID, true, 1000),
            TrapPlacementFailure::OutOfBounds
        );
        // Не хватает золота.
        assert_eq!(
            world.validate_trap_placement(&kwd, (1, 0), PL_PLAYER, PL_TRAP_ID, true, 10),
            TrapPlacementFailure::NotEnoughGold
        );
        // Тайл занят дверью (баррикада стоит без стен).
        world
            .add_door_blueprint(&kwd, (1, 0), PL_BARRICADE_ID, PL_PLAYER)
            .expect("barricade");
        assert_eq!(
            world.validate_trap_placement(&kwd, (1, 0), PL_PLAYER, PL_TRAP_ID, true, 1000),
            TrapPlacementFailure::Occupied
        );
    }

    #[test]
    fn trap_placement_requires_research_pays_gold_and_leaves_blueprint() {
        let (kwd, mut world) = placement_world();
        // Не исследовано — Java молча выходит.
        assert_eq!(
            world.place_trap(&kwd, PL_TRAP_ID, (1, 0), PL_PLAYER),
            TrapPlacementFailure::InvalidTrap
        );
        assert!(world.traps().is_empty());
        assert_eq!(world.keeper(PL_PLAYER).unwrap().gold(), 1000);

        discover(&mut world, ResearchableType::Trap, PL_TRAP_ID);
        assert_eq!(
            world.place_trap(&kwd, PL_TRAP_ID, (1, 0), PL_PLAYER),
            TrapPlacementFailure::None
        );
        assert_eq!(world.keeper(PL_PLAYER).unwrap().gold(), 800);
        let trap = world
            .traps()
            .iter()
            .find(|trap| trap.point == Some((1, 0)))
            .expect("trap blueprint");
        assert_eq!(trap.trap_id, PL_TRAP_ID);
        assert_eq!(trap.owner_id, PL_PLAYER);
        assert!(trap.blueprint);
        assert!(!trap.armed);
        assert_eq!(trap.mana_generation, 0);
    }

    #[test]
    fn door_placement_validation_allows_and_rejects() {
        let (kwd, mut world) = placement_world();

        // Между стенами (3,1)/(5,1).
        assert_eq!(
            world.validate_door_placement(&kwd, (4, 1), PL_PLAYER, PL_DOOR_ID, 1000),
            DoorPlacementFailure::None
        );
        // Баррикаде стены не нужны.
        assert_eq!(
            world.validate_door_placement(&kwd, (1, 0), PL_PLAYER, PL_BARRICADE_ID, 1000),
            DoorPlacementFailure::None
        );
        // Обычной двери нужны две противоположные стены.
        assert_eq!(
            world.validate_door_placement(&kwd, (1, 0), PL_PLAYER, PL_DOOR_ID, 1000),
            DoorPlacementFailure::NotBetweenWalls
        );
        // Неизвестная дверь и границы.
        assert_eq!(
            world.validate_door_placement(&kwd, (1, 0), PL_PLAYER, 99, 1000),
            DoorPlacementFailure::InvalidDoor
        );
        assert_eq!(
            world.validate_door_placement(&kwd, (-1, 0), PL_PLAYER, PL_DOOR_ID, 1000),
            DoorPlacementFailure::OutOfBounds
        );
        // Скала/комната — не своя земля вне комнат.
        assert_eq!(
            world.validate_door_placement(&kwd, (2, 0), PL_PLAYER, PL_DOOR_ID, 1000),
            DoorPlacementFailure::InvalidTerrain
        );
        assert_eq!(
            world.validate_door_placement(&kwd, (7, 0), PL_PLAYER, PL_DOOR_ID, 1000),
            DoorPlacementFailure::InvalidTerrain
        );
        // Не хватает золота.
        assert_eq!(
            world.validate_door_placement(&kwd, (4, 1), PL_PLAYER, PL_DOOR_ID, 10),
            DoorPlacementFailure::NotEnoughGold
        );
        // Занято.
        world
            .add_door_blueprint(&kwd, (1, 0), PL_BARRICADE_ID, PL_PLAYER)
            .expect("barricade");
        assert_eq!(
            world.validate_door_placement(&kwd, (1, 0), PL_PLAYER, PL_DOOR_ID, 1000),
            DoorPlacementFailure::Occupied
        );
    }

    #[test]
    fn door_placement_requires_research_pays_gold_and_leaves_blueprint() {
        let (kwd, mut world) = placement_world();
        // Не исследовано — Java молча выходит.
        assert_eq!(
            world.place_door(&kwd, PL_DOOR_ID, (4, 1), PL_PLAYER),
            DoorPlacementFailure::InvalidDoor
        );
        assert!(world.doors_at((4, 1)).next().is_none());
        assert_eq!(world.keeper(PL_PLAYER).unwrap().gold(), 1000);

        discover(&mut world, ResearchableType::Door, PL_DOOR_ID);
        assert_eq!(
            world.place_door(&kwd, PL_DOOR_ID, (4, 1), PL_PLAYER),
            DoorPlacementFailure::None
        );
        assert_eq!(world.keeper(PL_PLAYER).unwrap().gold(), 700);
        let (_, door) = world
            .doors_at((4, 1))
            .next()
            .expect("door blueprint");
        assert_eq!(door.door_id, PL_DOOR_ID);
        assert_eq!(door.owner_id, PL_PLAYER);
        assert!(door.blueprint);
    }
}
