//! Порт `toniarts.openkeeper.game.map.MapInformation` — правила
//! строительства, захвата, продажи, стен и свойств тайла.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;

use super::{TileState, World, NEUTRAL_PLAYER_ID};

/// Порт `KwdFile.ROOM_DUNGEON_HEART_ID`.
const ROOM_DUNGEON_HEART_ID: u8 = 5;

/// Порт `TerrainClaimability.isClaimableFloor`: ничейный «пол», который при
/// полном здоровье превращается в другой террейн (Dirt Path, Mana Vault).
/// Это не `MapInformation.isClaimable` — здесь нет проверки соседства и
/// принадлежности игроку.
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
    fn is_claimable_tile_state(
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
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;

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
}
