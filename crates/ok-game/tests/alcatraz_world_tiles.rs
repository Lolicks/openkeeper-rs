//! Интеграционная проверка канонической модели тайлов `World`/`TileState`
//! на реальной карте Alcatraz.
//!
//! N16: ранее этот файл проверял дублирующий `MapData`/`MapTileController`.
//! Дублирующая модель удалена, проверки перенесены на `World`, чтобы они
//! закрепляли единственную модель тайлов порта.
//!
//! Оригинал: `toniarts.openkeeper.game.map.MapData`,
//! Copyright (C) 2014-2020 OpenKeeper, GPL-3.0-or-later.
//!
//! Тест пропускается, если установка Dungeon Keeper 2 не найдена: ассеты
//! игры не входят в репозиторий.

mod common;

use std::collections::BTreeMap;

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::{BridgeTerrainType, KwdFile};
use ok_game::world::NEUTRAL_PLAYER_ID;
use ok_game::World;

fn terrains(kwd: &KwdFile) -> &BTreeMap<u8, Terrain> {
    kwd.terrain_tiles
        .as_ref()
        .expect("Terrain.kwd must be loaded")
}

fn load_world(kwd: &KwdFile) -> World {
    let player_ids = common::player_ids(kwd);
    World::new(kwd, &player_ids).expect("World::new must build Alcatraz")
}

#[test]
fn alcatraz_dimensions_and_players() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };

    // Порт `new MapData(...)` + `loadRooms()`: в игре участвуют все игроки.
    let player_ids = common::player_ids(&kwd);
    assert_eq!(player_ids, vec![1, 2, 3, 4]);

    let world = load_world(&kwd);
    assert_eq!(world.width, 61);
    assert_eq!(world.height, 61);
    assert_eq!(world.tiles.len(), 61 * 61);

    // Индексация и порядок обхода: построчно, x быстрее y.
    for (index, tile) in world.tiles.iter().enumerate() {
        assert_eq!(tile.index, index);
        assert_eq!((tile.x, tile.y), ((index % 61) as u16, (index / 61) as u16));
        assert!(world.tile(tile.x, tile.y).is_some());
    }
    assert!(world.tile(61, 0).is_none());
    assert!(world.tile(0, 61).is_none());
}

#[test]
fn alcatraz_tile_attributes_match_terrain() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };
    let world = load_world(&kwd);
    let terrain_catalog = terrains(&kwd);

    for tile in &world.tiles {
        let terrain = terrain_catalog
            .get(&tile.terrain_id)
            .unwrap_or_else(|| panic!("unknown terrain {} at {:?}", tile.terrain_id, (tile.x, tile.y)));

        // Порт `setAttributesFromTerrain`: health/gold/mana из террейна.
        assert_eq!(tile.health, terrain.starting_health as i32, "{:?}", (tile.x, tile.y));
        assert_eq!(tile.max_health, terrain.max_health as i32, "{:?}", (tile.x, tile.y));
        assert_eq!(tile.gold, terrain.gold_value as i32, "{:?}", (tile.x, tile.y));

        let room = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&tile.terrain_id));
        let bridge_mana = terrain.has_flag(terrain_flag::ROOM)
            && room
                .map(|room| !room.has_flag(room_flag::PLACEABLE_ON_LAND))
                .unwrap_or(false);
        let expected_mana = if bridge_mana { 1 } else { terrain.mana_gain as i32 };
        assert_eq!(i32::from(tile.mana_gain), expected_mana, "{:?}", (tile.x, tile.y));

        // Вода/лава под мостом выставляются по флагу террейна; иначе
        // остаётся флаг из тайла карты (порт `createMapTile`).
        let raw_tile = kwd
            .map
            .as_ref()
            .and_then(|map| map.tile(tile.x as u32, tile.y as u32))
            .expect("raw map tile must exist");
        let expected_bridge = if terrain.has_flag(terrain_flag::LAVA) {
            BridgeTerrainType::Lava
        } else if terrain.has_flag(terrain_flag::WATER) {
            BridgeTerrainType::Water
        } else {
            raw_tile.bridge
        };
        assert_eq!(
            tile.bridge, expected_bridge,
            "{:?} terrain {}",
            (tile.x, tile.y),
            tile.terrain_id
        );

        // Случайный индекс текстуры лежит в диапазоне кадров.
        if terrain.has_flag(terrain_flag::RANDOM_TEXTURE) && terrain.texture_frames > 0 {
            assert!(
                (0..terrain.texture_frames as i32).contains(&tile.random_texture_index),
                "{:?}: random texture index {} out of 0..{}",
                (tile.x, tile.y),
                tile.random_texture_index,
                terrain.texture_frames
            );
        }
    }
}

#[test]
fn alcatraz_terrain_owner_rules() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };
    let player_ids = common::player_ids(&kwd);
    let world = load_world(&kwd);
    let terrain_catalog = terrains(&kwd);
    let dungeon_heart_terrain = kwd
        .rooms
        .as_ref()
        .and_then(|rooms| rooms.values().find(|room| room.room_id == 5))
        .map(|room| room.terrain_id)
        .expect("Dungeon Heart room must exist");

    let mut owners = BTreeMap::<u8, usize>::new();
    for tile in &world.tiles {
        let terrain = terrain_catalog
            .get(&tile.terrain_id)
            .expect("terrain must exist");
        let owner = tile.owner_id;
        *owners.entry(owner).or_default() += 1;

        if !terrain.has_flag(terrain_flag::OWNABLE) {
            // Невладеемый террейн (скала, золото, вода...) — нейтральный игрок.
            assert_eq!(owner, NEUTRAL_PLAYER_ID, "{:?}", (tile.x, tile.y));
        } else {
            // Владеемый террейн — только существующий игрок, нейтрал или 0.
            assert!(
                player_ids.iter().any(|&id| id == owner)
                    || owner == NEUTRAL_PLAYER_ID
                    || owner == 0,
                "unexpected owner {} at {:?}",
                owner,
                (tile.x, tile.y)
            );
        }

        // Сердце подземелья сохраняет владельца, даже если игрок не участвует.
        if tile.terrain_id == dungeon_heart_terrain {
            assert_ne!(owner, 0, "Dungeon Heart must keep its owner at {:?}", (tile.x, tile.y));
        }
    }

    // В Alcatraz есть тайлы всех четырёх игроков и нейтральные.
    for id in player_ids {
        assert!(owners.contains_key(&id), "player {} owns no tiles", id);
    }
    assert!(owners.contains_key(&NEUTRAL_PLAYER_ID));
}

#[test]
fn alcatraz_prison_doors() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };
    let world = load_world(&kwd);

    // Двери тюрьмы (things 109/116) стоят на тайлах (21, 28) и (36, 28).
    for (x, y) in [(21, 28), (36, 28)] {
        let tile = world.tile(x, y).expect("door tile must exist");
        assert_eq!(tile.terrain_id, 20, "Prison terrain at ({x}, {y})");
        assert_eq!(tile.owner_id, 1, "Prison owner at ({x}, {y})");
        assert_eq!((tile.x, tile.y), (x, y));
    }

    // Тюремные комнаты принадлежат игроку 1 и содержат по 30 тайлов.
    let prison_tiles: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.terrain_id == 20)
        .collect();
    assert_eq!(prison_tiles.len(), 60);
    assert!(prison_tiles.iter().all(|tile| tile.owner_id == 1));
}
