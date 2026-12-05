//! Фундамент `KeeperDefeatSystem` (OpenKeeper, GPL-3.0-or-later).
//!
//! При уничтожении Сердца Подземелья хранитель помечается побеждённым
//! (`HealthSystem::remove_object`), после чего его земля уходит нейтралу:
//! ownable-тайлы становятся разрушенной местностью, комнаты (кроме Сердца)
//! меняют владельца на `NEUTRAL_PLAYER_ID`.
//!
//! Уничтожение Сердца: `heartDestroyed` (`getKiller` + `setDestroyed`),
//! `ruinHeartRoom` (золото/вместимость и разрушение комнаты) и `abandonLand`.
//! Не перенесены: компонент `KeeperDefeated`, `endGame`, Portal Gem и уход
//! существ побеждённого (`sendCreaturesAway`) — E23.

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

use super::{World, NEUTRAL_PLAYER_ID};

/// Порт `KwdFile.ROOM_DUNGEON_HEART_ID`.
const ROOM_DUNGEON_HEART_ID: u8 = 5;

impl World {
    /// Порт `MapController.alterTerrain`: владелец ставится до смены
    /// местности (`changeTerrain` сам делает нейтральным не-ownable тайл),
    /// затем тайл метится изменённым.
    pub fn alter_terrain(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        terrain_id: u8,
        player_id: u8,
    ) {
        if player_id != 0 {
            if let Some(tile) = self.tile_mut(x, y) {
                tile.owner_id = player_id;
            }
        }
        self.change_terrain(kwd, x, y, terrain_id);
        self.mark_dirty(kwd, x, y);
    }

    /// Порт `KeeperDefeatSystem.heartDestroyed` (Java KeeperDefeatSystem.java:
    /// 176-195). `killer_id` — владелец атакующего Сердце, 0 если неизвестен
    /// (`getKiller`, строки 204-213). Как и в Java, повторное уничтожение
    /// уже побеждённого хранителя ничего не делает.
    ///
    /// Не перенесены: компонент `KeeperDefeated`, `endGame`,
    /// `checkLastKeeperStanding`, Portal Gem и уход существ (E23).
    pub(super) fn heart_destroyed(&mut self, kwd: &KwdFile, owner_id: u8, killer_id: u8) {
        // Java: `keeper == null || keeper.isDestroyed()` — выход.
        let Some(destroyed) = self.keeper(owner_id).map(|keeper| keeper.is_destroyed()) else {
            return;
        };
        if destroyed {
            return;
        }
        // `getKiller` возвращает 0, если внешнего атакующего нет.
        let killer_id = if killer_id == owner_id { 0 } else { killer_id };
        if let Some(keeper) = self.research.keeper_mut(owner_id) {
            keeper.set_destroyed(i16::from(killer_id));
            // Java `GameController.endGame` -> `Keeper.claimResult`: результат
            // игры выставляется только один раз. `endGame` ещё не перенесён
            // (E23), поэтому право на результат забирается здесь.
            keeper.claim_result();
        }
        // Keeper.isDestroyed виден правилам захвата (`MapInformation`).
        self.set_player_destroyed(owner_id, true);
        // Java: `ruinHeartRoom`, затем `abandonLand`.
        self.ruin_heart_room(kwd, owner_id);
        self.abandon_land(kwd, owner_id);
    }

    /// Порт `KeeperDefeatSystem.abandonLand` (Java KeeperDefeatSystem.java:238-260).
    ///
    /// Для каждого тайла побеждённого: ownable-местность превращается в
    /// `destroyedTypeTerrainId`, владелец — нейтрал; комнаты этого игрока,
    /// кроме Сердца Подземелья, переходят нейтралу.
    pub fn abandon_land(&mut self, kwd: &KwdFile, keeper_id: u8) {
        // Координаты снимаются заранее: ниже мир меняется.
        let tiles: Vec<(u16, u16, u8, Option<u32>)> = self
            .tiles
            .iter()
            .filter(|tile| tile.owner_id == keeper_id)
            .map(|tile| (tile.x, tile.y, tile.terrain_id, tile.room_id))
            .collect();

        let mut rooms: Vec<u32> = Vec::new();
        for (x, y, terrain_id, room_id) in tiles {
            if let Some(room_index) = room_id {
                // Сердце Подземелья пропускается: в Java его руинит
                // `ruinHeartRoom` до `abandonLand`.
                if self.rooms[room_index as usize].room_id != ROOM_DUNGEON_HEART_ID
                    && !rooms.contains(&room_index)
                {
                    rooms.push(room_index);
                }
                continue;
            }
            let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&terrain_id)) else {
                continue;
            };
            let terrain_id = if terrain.has_flag(terrain_flag::OWNABLE) {
                terrain.destroyed_type_terrain_id
            } else {
                terrain.terrain_id
            };
            self.alter_terrain(kwd, x, y, terrain_id, NEUTRAL_PLAYER_ID);
        }

        for room_index in rooms {
            self.transfer_room(kwd, room_index, NEUTRAL_PLAYER_ID);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, GameObject, Room, TileConstruction};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{ObjectThing, Thing};
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::world::OBJECT_HEART_ID;

    const PLAYER: u8 = 3;
    const KILLER: u8 = 4;
    const LAND: u8 = 1;
    const ROOM_TERRAIN: u8 = 2;
    const HEART_TERRAIN: u8 = 3;
    const ROCK: u8 = 4;

    fn terrain(terrain_id: u8, flags: u32, destroyed: u8) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            destroyed_type_terrain_id: destroyed,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    fn room(room_id: u8, terrain_id: u8) -> Room {
        Room {
            room_id,
            terrain_id,
            // `RoomControllerFactory` делает Сердце `FiveByFiveRotated`.
            tile_construction: if room_id == ROOM_DUNGEON_HEART_ID {
                TileConstruction::FiveByFiveRotated
            } else {
                TileConstruction::Normal
            },
            flags: room_flag::PLACEABLE_ON_LAND,
            ..Room::default()
        }
    }

    fn set_var(kwd: &mut KwdFile, kind: MiscType, value: f32) {
        let variable_id = kind.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value,
                ..Default::default()
            },
        );
    }

    /// Карта 5×3: комната Сердца 3×3 слева, обычная комната-колонка и путь.
    fn land_kwd() -> KwdFile {
        let mut tiles = Vec::new();
        for _ in 0..3i32 {
            for x in 0..5i32 {
                let (terrain_id, player_id) = match x {
                    0..=2 => (HEART_TERRAIN, PLAYER),
                    3 => (ROOM_TERRAIN, PLAYER),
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
        let terrains: BTreeMap<u8, Terrain> = [
            (
                LAND,
                terrain(
                    LAND,
                    terrain_flag::OWNABLE | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
            (
                ROOM_TERRAIN,
                terrain(
                    ROOM_TERRAIN,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
            (
                HEART_TERRAIN,
                terrain(
                    HEART_TERRAIN,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
            (
                ROCK,
                terrain(
                    ROCK,
                    terrain_flag::SOLID | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
        ]
        .into_iter()
        .collect();
        let rooms_by_terrain: BTreeMap<u8, Room> = [
            (ROOM_TERRAIN, room(7, ROOM_TERRAIN)),
            (HEART_TERRAIN, room(ROOM_DUNGEON_HEART_ID, HEART_TERRAIN)),
        ]
        .into_iter()
        .collect();
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 5,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms: Some(rooms_by_terrain.clone()),
            rooms_by_terrain_id: Some(rooms_by_terrain),
            objects: Some(
                [(
                    OBJECT_HEART_ID,
                    GameObject {
                        object_id: OBJECT_HEART_ID,
                        hp: 100,
                        ..GameObject::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        // Сердце: `ObjectsController.loadObject` берёт здоровье из переменной.
        set_var(&mut kwd, MiscType::DungeonHeartObjectHealth, 100.0);
        kwd
    }

    /// Карта 3×3 с полом и одним объектом с `hp = 50` в центре.
    fn object_kwd() -> KwdFile {
        let tiles = (0..9)
            .map(|_| Tile {
                terrain_id: LAND,
                player_id: PLAYER,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            })
            .collect();
        KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(
                [(
                    LAND,
                    terrain(LAND, terrain_flag::OWNABLE, ROCK),
                )]
                .into_iter()
                .collect(),
            ),
            objects: Some(
                [(
                    50,
                    GameObject {
                        object_id: 50,
                        hp: 50,
                        ..GameObject::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            things: Some(vec![Thing::Object(ObjectThing {
                object_id: 50,
                player_id: PLAYER,
                pos_x: 1,
                pos_y: 1,
                ..ObjectThing::default()
            })]),
            ..KwdFile::default()
        }
    }

    #[test]
    fn object_health_is_applied_on_the_next_health_tick() {
        let kwd = object_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = world
            .objects()
            .find(|(_, object)| object.object_id == 50)
            .expect("object")
            .0;
        assert_eq!(world.object(id).unwrap().health.unwrap().current, 50);

        // Урон копится в `Damage`, как в оригинале, до ближайшего тика.
        assert!(world.damage_object(id, 20));
        assert_eq!(world.object(id).unwrap().health.unwrap().current, 50);
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.object(id).unwrap().health.unwrap().current, 30);

        // Не-существо удаляется сразу, как `processHealthDepleted`.
        assert!(world.damage_object(id, 30));
        world.tick_health(&kwd, 0.01, 0.01);
        assert!(world.object(id).is_none());
    }

    /// E21/E22: смерть Сердца помечает хранителя побеждённым с известным
    /// убийцей, руинит комнату Сердца и снимает её хранилище из реестра.
    #[test]
    fn destroyed_heart_marks_its_keeper_destroyed_by_the_attacker() {
        let kwd = land_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let heart = world
            .objects()
            .find(|(_, object)| object.object_id == OBJECT_HEART_ID)
            .expect("heart")
            .0;
        let heart_room = world.tile(1, 1).unwrap().room_id.expect("heart room");
        assert_eq!(world.object(heart).unwrap().health.unwrap().current, 100);
        assert!(!world.player_is_destroyed(PLAYER));
        assert!(world.treasury(heart_room).is_some());

        assert!(world.damage_object_by(heart, 100, KILLER));
        world.tick_health(&kwd, 0.0, 0.0);

        assert!(world.object(heart).is_none());
        assert!(world.player_is_destroyed(PLAYER));
        let keeper = world.keeper(PLAYER).expect("keeper");
        assert!(keeper.is_destroyed());
        assert_eq!(keeper.killer_id(), i16::from(KILLER));
        // E21: `claimResult` уже вызван при поражении, повторно — false.
        assert!(!world
            .research
            .keeper_mut(PLAYER)
            .expect("keeper")
            .claim_result());
        // `ruinHeartRoom`: комната разрушена, её хранилище снято.
        assert!(world.rooms[heart_room as usize].destroyed);
        assert!(world.treasury(heart_room).is_none());
        assert_eq!(world.gold_max(PLAYER), 0);
    }

    #[test]
    fn abandoned_land_and_rooms_become_neutral() {
        let kwd = land_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let room_index = world.tile(3, 1).unwrap().room_id.expect("room");

        world.abandon_land(&kwd, PLAYER);

        // Путь: ownable-местность превращается в destroyed-тип, владелец нейтрал.
        let path = world.tile(4, 1).unwrap();
        assert_eq!(path.owner_id, NEUTRAL_PLAYER_ID);
        assert_eq!(path.terrain_id, ROCK);

        // Обычная комната переходит нейтралу.
        assert_eq!(world.tile(3, 1).unwrap().owner_id, NEUTRAL_PLAYER_ID);
        assert_eq!(world.rooms[room_index as usize].owner_id, NEUTRAL_PLAYER_ID);

        // Комнату Сердца Java пропускает (её руинит `ruinHeartRoom`).
        assert_eq!(world.tile(1, 1).unwrap().owner_id, PLAYER);
    }
}
