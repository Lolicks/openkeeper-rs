//! Порт `MapData`, `MapTileController`, `AbstractMapTileInformation` и
//! компонента `MapTile` (`toniarts.openkeeper.game.map`).
//!
//! Java хранит состояние тайла в ECS-компонентах (`MapTile`, `Owner`,
//! `Health`, `Gold`, `Mana`). В Rust ECS пока нет, поэтому те же компоненты
//! лежат полями `MapTileController`; состав полей, значения и порядок
//! инициализации повторяют оригинал один-в-один.
//!
//! Оригинал: Copyright (C) 2014-2020 OpenKeeper, GPL-3.0-or-later.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::{BridgeTerrainType, KwdFile, Tile};

/// Порт `Player.NEUTRAL_PLAYER_ID`.
pub const NEUTRAL_PLAYER_ID: u16 = 2;

/// Порт `PlayerNumbers.playerNumber`: в этом коде id игрока уже является
/// номером палитры мини-карты (1..7), поэтому перевод — тождество.
pub const fn player_number(player_id: u16) -> u16 {
    player_id
}

/// Порт `MapTileController.BRIDGE_MANA_GAIN`: мана, которую мост уровня даёт
/// владельцу каждую секунду (число зашито в DK II, DKII.EXE 0x455B90).
pub const BRIDGE_MANA_GAIN: i32 = 1;

/// Порт `KwdFile.ROOM_DUNGEON_HEART_ID`.
const ROOM_DUNGEON_HEART_ID: u8 = 5;

/// Порт `java.util.Random` (48-битный LCG) — используется
/// `FastMath.nextRandomInt`.
struct JavaRandom {
    seed: u64,
}

const RANDOM_MULTIPLIER: u64 = 0x5DEECE66D;
const RANDOM_ADDEND: u64 = 0xB;
const RANDOM_MASK: u64 = (1 << 48) - 1;

impl JavaRandom {
    fn new(seed: u64) -> Self {
        Self {
            seed: (seed ^ RANDOM_MULTIPLIER) & RANDOM_MASK,
        }
    }

    /// Порт `new Random()`: сид из времени.
    fn from_time() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        Self::new(nanos)
    }

    fn next(&mut self, bits: u32) -> u32 {
        self.seed = self
            .seed
            .wrapping_mul(RANDOM_MULTIPLIER)
            .wrapping_add(RANDOM_ADDEND)
            & RANDOM_MASK;
        (self.seed >> (48 - bits)) as u32
    }

    /// Порт `Random.nextInt(bound)` (bound > 0).
    fn next_int(&mut self, bound: u32) -> u32 {
        debug_assert!(bound > 0);
        // Степень двойки — без отбраковки.
        if bound & bound.wrapping_neg() == bound {
            return ((bound as u64 * self.next(31) as u64) >> 31) as u32;
        }
        loop {
            let bits = self.next(31) as i32;
            let val = bits % bound as i32;
            if bits - val + (bound as i32 - 1) >= 0 {
                return val as u32;
            }
        }
    }
}

thread_local! {
    /// Порт статического `FastMath.rand`.
    static FAST_MATH_RANDOM: RefCell<JavaRandom> = RefCell::new(JavaRandom::from_time());
}

/// Порт `FastMath.nextRandomInt(min, max)` — обе границы включительно.
pub(crate) fn fast_math_next_random_int(min: i32, max: i32) -> i32 {
    let bound = (max - min + 1).max(1) as u32;
    FAST_MATH_RANDOM.with(|rng| rng.borrow_mut().next_int(bound) as i32 + min)
}

/// Порт компонента `MapTile`.
#[derive(Debug, Clone, PartialEq)]
pub struct MapTile {
    pub selection: HashMap<u16, bool>,
    pub flashing: HashMap<u16, bool>,
    pub random_texture_index: i32,
    pub terrain_id: u16,
    pub bridge_terrain_type: BridgeTerrainType,
    pub p: (u16, u16),
    pub index: usize,
    pub room: Option<u32>,
}

impl Default for MapTile {
    fn default() -> Self {
        Self {
            selection: HashMap::new(),
            flashing: HashMap::new(),
            random_texture_index: 0,
            terrain_id: 0,
            bridge_terrain_type: BridgeTerrainType::None,
            p: (0, 0),
            index: 0,
            room: None,
        }
    }
}

/// Порт компонента `Owner`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Owner {
    pub owner_id: u16,
    /// Кто реально управляет сущностью.
    pub control_id: u16,
}

impl Owner {
    pub fn new(owner_id: u16, control_id: u16) -> Self {
        Self {
            owner_id,
            control_id,
        }
    }
}

/// Порт компонента `Health`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Health {
    pub health: i32,
    pub max_health: i32,
}

impl Health {
    pub fn new(health: i32, max_health: i32) -> Self {
        Self { health, max_health }
    }
}

/// Порт компонента `Gold`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Gold {
    pub gold: i32,
    pub max_gold: i32,
}

impl Gold {
    pub fn new(gold: i32, max_gold: i32) -> Self {
        Self { gold, max_gold }
    }
}

/// Порт компонента `Mana`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mana {
    pub mana_generation: i32,
}

impl Mana {
    pub fn new(mana_generation: i32) -> Self {
        Self { mana_generation }
    }
}

/// Порт `MapTileController` / `AbstractMapTileInformation`.
#[derive(Debug, Clone)]
pub struct MapTileController {
    pub map_tile: MapTile,
    pub owner: Owner,
    pub health: Health,
    pub gold: Gold,
    pub mana: Mana,
}

impl MapTileController {
    pub fn new(map_tile: MapTile, owner: Owner) -> Self {
        Self {
            map_tile,
            owner,
            health: Health::default(),
            gold: Gold::default(),
            mana: Mana::default(),
        }
    }

    /// Порт `setAttributesFromTerrain`.
    pub fn set_attributes_from_terrain(&mut self, terrain: &Terrain) {
        self.health = Health::new(terrain.starting_health as i32, terrain.max_health as i32);
        self.gold = Gold::new(terrain.gold_value as i32, terrain.gold_value as i32);
        self.mana = Mana::new(terrain.mana_gain as i32);

        // Случайный индекс текстуры — как в Java, только для RANDOM_TEXTURE.
        if terrain.has_flag(terrain_flag::RANDOM_TEXTURE) && terrain.texture_frames > 0 {
            self.map_tile.random_texture_index =
                fast_math_next_random_int(0, terrain.texture_frames as i32 - 1);
        }
    }

    pub fn get_location(&self) -> (u16, u16) {
        self.map_tile.p
    }

    pub fn get_x(&self) -> usize {
        self.map_tile.p.0 as usize
    }

    pub fn get_y(&self) -> usize {
        self.map_tile.p.1 as usize
    }

    pub fn get_index(&self) -> usize {
        self.map_tile.index
    }

    pub fn get_terrain_id(&self) -> u16 {
        self.map_tile.terrain_id
    }

    pub fn get_bridge_terrain_type(&self) -> BridgeTerrainType {
        self.map_tile.bridge_terrain_type
    }

    pub fn get_random_texture_index(&self) -> i32 {
        self.map_tile.random_texture_index
    }

    pub fn get_owner_id(&self) -> u16 {
        self.owner.owner_id
    }

    pub fn get_health(&self) -> i32 {
        self.health.health
    }

    pub fn get_max_health(&self) -> i32 {
        self.health.max_health
    }

    /// Порт `getHealthPercent`: `Math.round((float) health / maxHealth * 100)`.
    pub fn get_health_percent(&self) -> i32 {
        (self.health.health as f32 / self.health.max_health as f32 * 100.0).round() as i32
    }

    pub fn is_at_full_health(&self) -> bool {
        self.health.health == self.health.max_health
    }

    pub fn get_gold(&self) -> i32 {
        self.gold.gold
    }

    pub fn get_mana_gain(&self) -> i32 {
        self.mana.mana_generation
    }

    pub fn is_selected(&self, player_id: u16) -> bool {
        self.map_tile
            .selection
            .get(&player_id)
            .copied()
            .unwrap_or(false)
    }

    pub fn is_flashed(&self, player_id: u16) -> bool {
        self.map_tile
            .flashing
            .get(&player_id)
            .copied()
            .unwrap_or(false)
    }

    pub fn get_room_id(&self) -> Option<u32> {
        self.map_tile.room
    }

    pub fn set_selected(&mut self, selected: bool, player_id: u16) {
        self.map_tile.selection.insert(player_id, selected);
    }

    pub fn set_flashed(&mut self, flashed: bool, player_id: u16) {
        self.map_tile.flashing.insert(player_id, flashed);
    }

    pub fn set_owner_id(&mut self, owner_id: u16) {
        self.owner = Owner::new(owner_id, owner_id);
    }

    pub fn set_terrain_id(&mut self, terrain_id: u16) {
        self.map_tile.terrain_id = terrain_id;
    }

    pub fn set_bridge_terrain_type(&mut self, bridge_terrain_type: BridgeTerrainType) {
        self.map_tile.bridge_terrain_type = bridge_terrain_type;
    }

    pub fn set_random_texture_index(&mut self, random_texture_index: i32) {
        self.map_tile.random_texture_index = random_texture_index;
    }

    pub fn set_health(&mut self, health: i32) {
        self.health.health = health;
    }

    pub fn set_max_health(&mut self, max_health: i32) {
        self.health.max_health = max_health;
    }

    pub fn set_index(&mut self, index: usize) {
        self.map_tile.index = index;
    }

    pub fn set_point(&mut self, p: (u16, u16)) {
        self.map_tile.p = p;
    }

    pub fn set_gold(&mut self, gold: i32) {
        self.gold.gold = gold;
    }

    pub fn set_room_id(&mut self, room: Option<u32>) {
        self.map_tile.room = room;
    }
}

/// Порт `MapData` — контейнер тайлов карты.
#[derive(Debug, Clone)]
pub struct MapData {
    width: usize,
    height: usize,
    tiles: Vec<MapTileController>,
}

impl MapData {
    /// Порт конструктора `MapData(IKwdFile, EntityData, Collection<Keeper>)`.
    ///
    /// `players` — id участвующих в игре игроков (как `Collection<Keeper>`);
    /// Java передаёт сюда `levelInfo.getPlayers().values()`.
    pub fn new(kwd: &KwdFile, players: &[u8]) -> Self {
        let Some(map) = kwd.map.as_ref() else {
            return Self {
                width: 0,
                height: 0,
                tiles: Vec::new(),
            };
        };

        let width = map.width as usize;
        let height = map.height as usize;
        let players: HashSet<u16> = players.iter().map(|&id| id as u16).collect();
        let mut tiles = Vec::with_capacity(width * height);

        // Java: внешний цикл по y, внутренний по x; index = y * width + x.
        for y in 0..height {
            for x in 0..width {
                let index = y * width + x;
                match map.tile(x as u32, y as u32) {
                    Some(tile) => tiles.push(create_map_tile(kwd, tile, x, y, index, &players)),
                    None => {
                        let map_tile = MapTile {
                            p: (x as u16, y as u16),
                            index,
                            ..Default::default()
                        };
                        tiles.push(MapTileController::new(
                            map_tile,
                            Owner::new(NEUTRAL_PLAYER_ID, NEUTRAL_PLAYER_ID),
                        ));
                    }
                }
            }
        }

        Self {
            width,
            height,
            tiles,
        }
    }

    pub fn get_width(&self) -> usize {
        self.width
    }

    pub fn get_height(&self) -> usize {
        self.height
    }

    pub fn get_size(&self) -> usize {
        self.width * self.height
    }

    /// Порт `getTile(int, int)`: `null` за границами карты.
    pub fn get_tile(&self, x: i32, y: i32) -> Option<&MapTileController> {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return None;
        }
        self.tiles.get(y as usize * self.width + x as usize)
    }

    pub fn get_tile_mut(&mut self, x: i32, y: i32) -> Option<&mut MapTileController> {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return None;
        }
        let index = y as usize * self.width + x as usize;
        self.tiles.get_mut(index)
    }

    /// Порт `getTile(Point)`.
    pub fn get_tile_at(&self, p: (i32, i32)) -> Option<&MapTileController> {
        self.get_tile(p.0, p.1)
    }

    /// Порт `setTiles(List<IMapTileController>)`.
    pub fn set_tiles(&mut self, tiles: impl IntoIterator<Item = MapTileController>) {
        for tile in tiles {
            let x = tile.get_x();
            let y = tile.get_y();
            if x < self.width && y < self.height {
                self.tiles[y * self.width + x] = tile;
            }
        }
    }

    /// Порт `MapIterator`: построчно, x быстрее y.
    pub fn iter(&self) -> std::slice::Iter<'_, MapTileController> {
        self.tiles.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, MapTileController> {
        self.tiles.iter_mut()
    }
}

impl<'a> IntoIterator for &'a MapData {
    type Item = &'a MapTileController;
    type IntoIter = std::slice::Iter<'a, MapTileController>;

    fn into_iter(self) -> Self::IntoIter {
        self.tiles.iter()
    }
}

impl<'a> IntoIterator for &'a mut MapData {
    type Item = &'a mut MapTileController;
    type IntoIter = std::slice::IterMut<'a, MapTileController>;

    fn into_iter(self) -> Self::IntoIter {
        self.tiles.iter_mut()
    }
}

fn get_terrain(kwd: &KwdFile, terrain_id: u16) -> Option<&Terrain> {
    kwd.terrain_tiles
        .as_ref()
        .and_then(|terrains| terrains.get(&(terrain_id as u8)))
}

/// Порт `MapData.createMapTile`.
fn create_map_tile(
    kwd: &KwdFile,
    tile: &Tile,
    x: usize,
    y: usize,
    index: usize,
    players: &HashSet<u16>,
) -> MapTileController {
    let mut map_tile = MapTile {
        p: (x as u16, y as u16),
        index,
        bridge_terrain_type: tile.bridge,
        ..Default::default()
    };

    let (terrain_id, owner_id) = setup_terrain_owner(kwd, tile, players);
    map_tile.terrain_id = terrain_id;

    let terrain = get_terrain(kwd, terrain_id);
    // Вода/лава под мостом известны сразу — мост их не меняет.
    if let Some(terrain) = terrain {
        if terrain.has_flag(terrain_flag::LAVA) {
            map_tile.bridge_terrain_type = BridgeTerrainType::Lava;
        } else if terrain.has_flag(terrain_flag::WATER) {
            map_tile.bridge_terrain_type = BridgeTerrainType::Water;
        }
    }

    let mut controller =
        MapTileController::new(map_tile, Owner::new(owner_id, owner_id));

    if let Some(terrain) = terrain {
        controller.set_attributes_from_terrain(terrain);

        // Мост уровня даёт владельцу ману, как построенный.
        if terrain.has_flag(terrain_flag::ROOM) {
            let placeable_on_land = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&(terrain_id as u8)))
                .map(|room| room.has_flag(room_flag::PLACEABLE_ON_LAND))
                .unwrap_or(false);
            if !placeable_on_land {
                controller.mana = Mana::new(BRIDGE_MANA_GAIN);
            }
        }
    }

    controller
}

/// Порт `MapData.setupTerrainOwner`: возвращает (terrainId, ownerId).
fn setup_terrain_owner(
    kwd: &KwdFile,
    tile: &Tile,
    players: &HashSet<u16>,
) -> (u16, u16) {
    let mut terrain_id = tile.terrain_id as u16;
    let mut owner_id = tile.player_id as u16;

    // Если игрок не участвует в игре:
    // - комнаты становятся нейтральными (кроме сердца подземелья);
    // - OWNABLE-террейн разрушается (становится невыделенным).
    if !players.contains(&owner_id) {
        if let Some(terrain) = get_terrain(kwd, terrain_id) {
            if terrain.has_flag(terrain_flag::ROOM) {
                let is_dungeon_heart = kwd
                    .rooms_by_terrain_id
                    .as_ref()
                    .and_then(|rooms| rooms.get(&(terrain_id as u8)))
                    .map(|room| room.room_id == ROOM_DUNGEON_HEART_ID)
                    .unwrap_or(false);
                if !is_dungeon_heart {
                    owner_id = NEUTRAL_PLAYER_ID;
                }
            } else if terrain.has_flag(terrain_flag::OWNABLE) {
                owner_id = 0;
                terrain_id = terrain.destroyed_type_terrain_id as u16;
            }
        }
    }

    // Как в оригинале: террейн, которым нельзя владеть (скала, золото,
    // вода...), принадлежит нейтральному игроку.
    if let Some(terrain) = get_terrain(kwd, terrain_id) {
        if !terrain.has_flag(terrain_flag::OWNABLE) {
            owner_id = NEUTRAL_PLAYER_ID;
        }
    }

    (terrain_id, owner_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::Room;
    use ok_assets::kwd::{GameMap, Tile};
    use std::collections::BTreeMap;

    fn terrain(flags: u32, destroyed_type: u8) -> Terrain {
        Terrain {
            flags,
            destroyed_type_terrain_id: destroyed_type,
            starting_health: 10,
            max_health: 20,
            gold_value: 5,
            mana_gain: 3,
            texture_frames: 4,
            ..Default::default()
        }
    }

    fn tile(terrain_id: u8, player_id: u8) -> Tile {
        Tile {
            terrain_id,
            player_id,
            bridge: BridgeTerrainType::None,
            unknown: 0,
        }
    }

    fn test_kwd() -> KwdFile {
        let mut terrain_tiles = BTreeMap::new();
        terrain_tiles.insert(0, terrain(0, 0)); // скала
        terrain_tiles.insert(1, terrain(terrain_flag::OWNABLE, 2));
        terrain_tiles.insert(2, terrain(terrain_flag::OWNABLE, 2)); // destroyed type
        // Комнаты в данных DK2 помечены и ROOM, и OWNABLE.
        terrain_tiles.insert(3, terrain(terrain_flag::ROOM | terrain_flag::OWNABLE, 0));
        terrain_tiles.insert(4, terrain(terrain_flag::ROOM | terrain_flag::OWNABLE, 0));
        terrain_tiles.insert(5, terrain(terrain_flag::ROOM | terrain_flag::OWNABLE, 0));
        terrain_tiles.insert(6, terrain(terrain_flag::OWNABLE, 6));

        let mut rooms_by_terrain_id = BTreeMap::new();
        rooms_by_terrain_id.insert(
            3,
            Room {
                room_id: 6,
                flags: room_flag::PLACEABLE_ON_LAND,
                ..Default::default()
            },
        );
        rooms_by_terrain_id.insert(
            4,
            Room {
                room_id: ROOM_DUNGEON_HEART_ID,
                flags: room_flag::PLACEABLE_ON_LAND,
                ..Default::default()
            },
        );
        rooms_by_terrain_id.insert(5, Room { room_id: 7, ..Default::default() });

        KwdFile {
            map: Some(GameMap {
                width: 7,
                height: 1,
                tiles: vec![
                    tile(0, 5),
                    tile(1, 5),
                    tile(1, 4),
                    tile(3, 4),
                    tile(4, 4),
                    tile(5, 5),
                    tile(6, 5),
                ],
            }),
            terrain_tiles: Some(terrain_tiles),
            rooms_by_terrain_id: Some(rooms_by_terrain_id),
            ..Default::default()
        }
    }

    #[test]
    fn owner_rules_match_java() {
        let kwd = test_kwd();
        let map = MapData::new(&kwd, &[5]);

        assert_eq!(map.get_width(), 7);
        assert_eq!(map.get_height(), 1);

        // Невладеемый террейн — нейтральный игрок.
        assert_eq!(map.get_tile(0, 0).unwrap().get_owner_id(), NEUTRAL_PLAYER_ID);
        assert_eq!(map.get_tile(0, 0).unwrap().get_terrain_id(), 0);

        // Владеемый террейн участвующего игрока.
        assert_eq!(map.get_tile(1, 0).unwrap().get_owner_id(), 5);
        assert_eq!(map.get_tile(1, 0).unwrap().get_terrain_id(), 1);

        // Владеемый террейн неучаствующего игрока: owner 0 + destroyed type.
        assert_eq!(map.get_tile(2, 0).unwrap().get_owner_id(), 0);
        assert_eq!(map.get_tile(2, 0).unwrap().get_terrain_id(), 2);

        // Комната неучаствующего игрока (не сердце) — нейтральная.
        assert_eq!(map.get_tile(3, 0).unwrap().get_owner_id(), NEUTRAL_PLAYER_ID);
        assert_eq!(map.get_tile(3, 0).unwrap().get_terrain_id(), 3);

        // Сердце подземелья сохраняет владельца.
        assert_eq!(map.get_tile(4, 0).unwrap().get_owner_id(), 4);
        assert_eq!(map.get_tile(4, 0).unwrap().get_terrain_id(), 4);

        // Комната не на земле (мост) — мана моста.
        assert_eq!(map.get_tile(5, 0).unwrap().get_mana_gain(), BRIDGE_MANA_GAIN);
        // Обычная комната — мана из террейна.
        assert_eq!(map.get_tile(3, 0).unwrap().get_mana_gain(), 3);
    }

    #[test]
    fn attributes_from_terrain() {
        let kwd = test_kwd();
        let map = MapData::new(&kwd, &[5]);
        let tile = map.get_tile(1, 0).unwrap();

        assert_eq!(tile.get_health(), 10);
        assert_eq!(tile.get_max_health(), 20);
        assert_eq!(tile.get_health_percent(), 50);
        assert!(!tile.is_at_full_health());
        assert_eq!(tile.get_gold(), 5);
        assert_eq!(tile.get_mana_gain(), 3);
        assert_eq!(tile.get_index(), 1);
        assert_eq!(tile.get_location(), (1, 0));
    }

    #[test]
    fn out_of_bounds_and_iteration_order() {
        let kwd = test_kwd();
        let map = MapData::new(&kwd, &[5]);

        assert!(map.get_tile(-1, 0).is_none());
        assert!(map.get_tile(0, -1).is_none());
        assert!(map.get_tile(7, 0).is_none());
        assert!(map.get_tile(0, 1).is_none());

        let coords: Vec<(u16, u16)> = map.iter().map(|t| t.get_location()).collect();
        assert_eq!(
            coords,
            vec![(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 0)]
        );
    }

    #[test]
    fn random_texture_index_is_initialized_in_frame_range() {
        let mut kwd = test_kwd();
        // Террейн 1 — с флагом RANDOM_TEXTURE и четырьмя кадрами.
        kwd.terrain_tiles.as_mut().unwrap().insert(
            1,
            terrain(
                terrain_flag::OWNABLE | terrain_flag::RANDOM_TEXTURE,
                2,
            ),
        );
        let map = MapData::new(&kwd, &[5]);

        let tile = map.get_tile(1, 0).unwrap();
        assert!(
            (0..4).contains(&tile.get_random_texture_index()),
            "random texture index {}",
            tile.get_random_texture_index()
        );
        // У террейна без RANDOM_TEXTURE индекс остаётся нулевым.
        assert_eq!(map.get_tile(0, 0).unwrap().get_random_texture_index(), 0);
    }

    #[test]
    fn selection_and_flashing_per_player() {
        let kwd = test_kwd();
        let mut map = MapData::new(&kwd, &[5]);
        let tile = map.get_tile_mut(1, 0).unwrap();

        assert!(!tile.is_selected(5));
        assert!(!tile.is_flashed(5));

        tile.set_selected(true, 5);
        tile.set_flashed(true, 5);

        assert!(tile.is_selected(5));
        assert!(tile.is_flashed(5));
        assert!(!tile.is_selected(4));
        assert!(!tile.is_flashed(4));
    }

    #[test]
    fn java_random_in_range() {
        let mut rng = JavaRandom::new(42);        for _ in 0..1000 {
            let value = rng.next_int(7);
            assert!(value < 7);
        }
        // Детерминированный сид — детерминированная последовательность.
        let mut a = JavaRandom::new(123);
        let mut b = JavaRandom::new(123);
        for _ in 0..100 {
            assert_eq!(a.next_int(100), b.next_int(100));
        }
    }

    #[test]
    fn player_number_is_identity() {
        assert_eq!(player_number(0), 0);
        assert_eq!(player_number(1), 1);
        assert_eq!(player_number(NEUTRAL_PLAYER_ID), NEUTRAL_PLAYER_ID);
    }
}
