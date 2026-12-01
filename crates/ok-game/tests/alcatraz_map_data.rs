//! Интеграционная проверка порта `MapData` на реальной карте Alcatraz.
//!
//! Оригинал: `toniarts.openkeeper.game.map.MapData`,
//! Copyright (C) 2014-2020 OpenKeeper, GPL-3.0-or-later.
//!
//! Тест пропускается, если установка Dungeon Keeper 2 не найдена: ассеты
//! игры не входят в репозиторий.

use std::collections::BTreeMap;

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::{BridgeTerrainType, KwdFile};
use ok_core::Config;
use ok_game::map_data::{MapData, NEUTRAL_PLAYER_ID};

fn load_alcatraz() -> Option<(KwdFile, Config)> {
    let config = match Config::detect() {
        Ok(config) => config,
        Err(_) => {
            eprintln!("Dungeon Keeper 2 not found; skipping Alcatraz map data test");
            return None;
        }
    };
    let path = config.dk2_path.join("Data/editor/maps/Alcatraz.kwd");
    if !path.is_file() {
        eprintln!("{} not found; skipping Alcatraz map data test", path.display());
        return None;
    }

    let mut kwd = KwdFile::load(&path).expect("Alcatraz.kwd must load");
    kwd.load_level_set(&config.dk2_path)
        .expect("Alcatraz level set must load");
    Some((kwd, config))
}

fn terrains(kwd: &KwdFile) -> &BTreeMap<u8, Terrain> {
    kwd.terrain_tiles
        .as_ref()
        .expect("Terrain.kwd must be loaded")
}

#[test]
fn alcatraz_dimensions_and_players() {
    let Some((kwd, _config)) = load_alcatraz() else {
        return;
    };

    // Порт `new MapData(kwdFile, entityData, levelInfo.getPlayers().values())`:
    // в игре участвуют все игроки уровня.
    let player_ids: Vec<u8> = kwd
        .players
        .as_ref()
        .expect("Players.kld must be loaded")
        .keys()
        .copied()
        .collect();
    assert_eq!(player_ids, vec![1, 2, 3, 4]);

    let map = MapData::new(&kwd, &player_ids);
    assert_eq!(map.get_width(), 61);
    assert_eq!(map.get_height(), 61);
    assert_eq!(map.get_size(), 61 * 61);
    assert_eq!(map.iter().count(), 61 * 61);

    // Индексация и порядок `MapIterator`: построчно, x быстрее y.
    for (index, tile) in map.iter().enumerate() {
        assert_eq!(tile.get_index(), index);
        assert_eq!(
            tile.get_location(),
            ((index % 61) as u16, (index / 61) as u16)
        );
        assert!(map.get_tile(tile.get_x() as i32, tile.get_y() as i32).is_some());
    }
    assert!(map.get_tile(-1, 0).is_none());
    assert!(map.get_tile(0, -1).is_none());
    assert!(map.get_tile(61, 0).is_none());
    assert!(map.get_tile(0, 61).is_none());
}

#[test]
fn alcatraz_tile_attributes_match_terrain() {
    let Some((kwd, _config)) = load_alcatraz() else {
        return;
    };
    let player_ids: Vec<u8> = kwd.players.as_ref().unwrap().keys().copied().collect();
    let map = MapData::new(&kwd, &player_ids);
    let terrain_catalog = terrains(&kwd);

    for tile in map.iter() {
        let terrain = terrain_catalog
            .get(&(tile.get_terrain_id() as u8))
            .unwrap_or_else(|| panic!("unknown terrain {} at {:?}", tile.get_terrain_id(), tile.get_location()));

        // Порт `setAttributesFromTerrain`: health/gold/mana из террейна.
        assert_eq!(tile.get_health(), terrain.starting_health as i32, "{:?}", tile.get_location());
        assert_eq!(tile.get_max_health(), terrain.max_health as i32, "{:?}", tile.get_location());
        assert_eq!(tile.get_gold(), terrain.gold_value as i32, "{:?}", tile.get_location());

        let room = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&(tile.get_terrain_id() as u8)));
        let bridge_mana = terrain.has_flag(terrain_flag::ROOM)
            && room
                .map(|room| !room.has_flag(room_flag::PLACEABLE_ON_LAND))
                .unwrap_or(false);
        let expected_mana = if bridge_mana { 1 } else { terrain.mana_gain as i32 };
        assert_eq!(tile.get_mana_gain(), expected_mana, "{:?}", tile.get_location());

        // Вода/лава под мостом выставляются по флагу террейна; иначе
        // остаётся флаг из тайла карты (порт `MapData.createMapTile`).
        let raw_tile = kwd
            .map
            .as_ref()
            .and_then(|map| map.tile(tile.get_x() as u32, tile.get_y() as u32))
            .expect("raw map tile must exist");
        let expected_bridge = if terrain.has_flag(terrain_flag::LAVA) {
            BridgeTerrainType::Lava
        } else if terrain.has_flag(terrain_flag::WATER) {
            BridgeTerrainType::Water
        } else {
            raw_tile.bridge
        };
        assert_eq!(
            tile.get_bridge_terrain_type(),
            expected_bridge,
            "{:?} terrain {}",
            tile.get_location(),
            tile.get_terrain_id()
        );

        // Случайный индекс текстуры лежит в диапазоне кадров.
        if terrain.has_flag(terrain_flag::RANDOM_TEXTURE) && terrain.texture_frames > 0 {
            let index = tile.get_random_texture_index();
            assert!(
                (0..terrain.texture_frames as i32).contains(&index),
                "{:?}: random texture index {} out of 0..{}",
                tile.get_location(),
                index,
                terrain.texture_frames
            );
        }
    }
}

#[test]
fn alcatraz_terrain_owner_rules() {
    let Some((kwd, _config)) = load_alcatraz() else {
        return;
    };
    let player_ids: Vec<u8> = kwd.players.as_ref().unwrap().keys().copied().collect();
    let map = MapData::new(&kwd, &player_ids);
    let terrain_catalog = terrains(&kwd);
    let dungeon_heart_terrain = kwd
        .rooms
        .as_ref()
        .and_then(|rooms| rooms.values().find(|room| room.room_id == 5))
        .map(|room| room.terrain_id)
        .expect("Dungeon Heart room must exist");

    let mut owners = BTreeMap::<u16, usize>::new();
    for tile in map.iter() {
        let terrain = terrain_catalog
            .get(&(tile.get_terrain_id() as u8))
            .expect("terrain must exist");
        let owner = tile.get_owner_id();
        *owners.entry(owner).or_default() += 1;

        if !terrain.has_flag(terrain_flag::OWNABLE) {
            // Невладеемый террейн (скала, золото, вода...) — нейтральный игрок.
            assert_eq!(owner, NEUTRAL_PLAYER_ID, "{:?}", tile.get_location());
        } else {
            // Владеемый террейн — только существующий игрок, нейтрал или 0.
            assert!(
                player_ids.iter().any(|&id| id as u16 == owner)
                    || owner == NEUTRAL_PLAYER_ID
                    || owner == 0,
                "unexpected owner {} at {:?}",
                owner,
                tile.get_location()
            );
        }

        // Сердце подземелья сохраняет владельца, даже если игрок не участвует.
        if tile.get_terrain_id() as u8 == dungeon_heart_terrain {
            assert_ne!(owner, 0, "Dungeon Heart must keep its owner at {:?}", tile.get_location());
        }
    }

    // В Alcatraz есть тайлы всех четырёх игроков и нейтральные.
    for id in player_ids {
        assert!(
            owners.contains_key(&(id as u16)),
            "player {} owns no tiles",
            id
        );
    }
    assert!(owners.contains_key(&NEUTRAL_PLAYER_ID));
}

#[test]
fn alcatraz_prison_doors() {
    let Some((kwd, _config)) = load_alcatraz() else {
        return;
    };
    let player_ids: Vec<u8> = kwd.players.as_ref().unwrap().keys().copied().collect();
    let map = MapData::new(&kwd, &player_ids);

    // Двери тюрьмы (things 109/116) стоят на тайлах (21, 28) и (36, 28).
    for (x, y) in [(21, 28), (36, 28)] {
        let tile = map.get_tile(x, y).expect("door tile must exist");
        assert_eq!(tile.get_terrain_id(), 20, "Prison terrain at ({x}, {y})");
        assert_eq!(tile.get_owner_id(), 1, "Prison owner at ({x}, {y})");
        assert_eq!(tile.get_location(), (x as u16, y as u16));
    }

    // Тюремные комнаты принадлежат игроку 1 и содержат по 30 тайлов.
    let prison_tiles: Vec<_> = map
        .iter()
        .filter(|tile| tile.get_terrain_id() == 20)
        .collect();
    assert_eq!(prison_tiles.len(), 60);
    assert!(prison_tiles.iter().all(|tile| tile.get_owner_id() == 1));
}
