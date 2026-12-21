//! Порт хранилищ `LibraryController` / `AbstractLibraryStorageControl`.
//!
//! Вместимость считается по всей напольной мебели комнаты
//! (`getNumberOfAccessibleTiles() == getFloorFurnitureCount()`), а не только
//! по шкафам: каждый предмет мебели даёт два места (`getObjectsPerTile`),
//! общих для книг и артефактов. Порядок полок — порядок создания мебели;
//! Java обходит `HashSet<EntityId>`, где для последовательно созданных
//! сущностей он совпадает с порядком id.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use std::collections::{BTreeMap, BTreeSet};

use super::{World, WorldObject, WorldObjectId, FLOOR_HEIGHT};
use crate::navigation::Point;
use crate::researchable::ResearchableType;

pub const LIBRARY_ROOM_ID: u8 = 6;
pub(super) const OBJECT_SPELL_BOOK_ID: u8 = 4;
pub(super) const OBJECT_BOOKCASE_ID: u8 = 64;
const ITEMS_PER_SHELF: usize = 2;
const STORED_HEIGHT: f32 = FLOOR_HEIGHT + 19.0 / 16.0;
const PAIR_OFFSET: f32 = 682.0 / 4096.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryItem {
    SpellBook { kind: ResearchableType, id: i16 },
    Special,
}

/// Книги и артефакты занимают одни и те же два места на тайле напольной
/// мебели (`AbstractLibraryStorageControl.objectsByCoordinate`: хранилище
/// по точке, `getObjectsPerTile() == 2`, вместимость — по числу тайлов
/// напольной мебели, `LibraryController.construct`).
#[derive(Debug, Default)]
pub struct LibraryStorage {
    /// Напольная мебель по тайлу в порядке создания (`getFloorFurniture`).
    furniture: Vec<(Point, WorldObjectId)>,
    /// Хранимые предметы по тайлу напольной мебели (не более
    /// `ITEMS_PER_SHELF` на тайл, книги и артефакты вместе).
    slots: BTreeMap<Point, Vec<WorldObjectId>>,
    /// Спецпредметы среди хранимых (`RoomSpecialControl`): в Java у них
    /// отдельный счётчик вместимости, но те же полки.
    special_objects: BTreeSet<WorldObjectId>,
    wall_furniture: Vec<(Point, WorldObjectId)>,
    /// Замороженная при регистрации (`register_library_room`) вместимость
    /// исследователей: `Storage.maxCapacity` контроллера в Java считается
    /// в конструкторе. 0 — ещё не заморожена, считается живой.
    max_researchers: usize,
}

impl LibraryStorage {
    /// `AbstractLibraryStorageControl.getMaxCapacity`: по два места на тайл
    /// мебели у книг и у спецпредметов; библиотека показывает место на
    /// полках (`hasShelves` -> `SPELL_BOOK`), поэтому эта вместимость.
    pub fn max_capacity(&self) -> usize {
        self.furniture.len() * ITEMS_PER_SHELF
    }

    /// `AbstractLibraryStorageControl.getCurrentCapacity`: книги и
    /// спецпредметы на общих полках.
    pub fn used_capacity(&self) -> usize {
        self.slots.values().map(|items| items.len()).sum()
    }

    /// `RoomSpecialControl.getCurrentCapacity`: столько же спецпредметов.
    pub fn used_special_capacity(&self) -> usize {
        self.special_objects.len()
    }

    /// В Java учитывается и настенная мебель, но только при подсчёте рабочих мест.
    pub fn researcher_capacity(&self) -> usize {
        if self.max_researchers > 0 {
            return self.max_researchers;
        }
        let furniture = self.furniture.len() + self.wall_furniture.len();
        if furniture == 0 {
            0
        } else {
            furniture + 1
        }
    }

    pub fn shelf_tiles(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.furniture.iter().map(|&(tile, _)| tile)
    }

    /// Тайл напольной мебели с данным индексом (`getFloorFurniture`).
    pub fn shelf_tile(&self, index: usize) -> Option<Point> {
        self.furniture.get(index).map(|&(tile, _)| tile)
    }

    /// Rebuilding cabinets must not discard the books/specials already stored.
    pub(super) fn clear_furniture(&mut self) {
        self.furniture.clear();
        self.wall_furniture.clear();
    }

    pub(super) fn add_shelf(&mut self, tile: (u16, u16), furniture: WorldObjectId) {
        self.furniture.push((tile, furniture));
    }

    pub(super) fn add_wall_furniture(&mut self, tile: Point, furniture: WorldObjectId) {
        self.wall_furniture.push((tile, furniture));
    }

    /// В Java RoomResearcherControl сначала перебирает напольные, затем настенные предметы.
    pub(super) fn research_furniture(
        &self,
    ) -> impl Iterator<Item = (Point, WorldObjectId, bool)> + '_ {
        self.furniture
            .iter()
            .map(|&(tile, furniture)| (tile, furniture, false))
            .chain(
                self.wall_furniture
                    .iter()
                    .map(|&(tile, object)| (tile, object, true)),
            )
    }

    pub fn stored_objects(&self) -> impl Iterator<Item = WorldObjectId> + '_ {
        self.slots.values().flat_map(|items| items.iter().copied())
    }

    /// Спецпредметы стоят на тех же полках, у них отдельный счётчик.
    pub fn special_objects(&self) -> impl Iterator<Item = WorldObjectId> + '_ {
        self.special_objects.iter().copied()
    }

    /// Detach the slot, not the item's position: keeper pickup has already
    /// removed Position and its event must retain the original shelf coordinates.
    pub(super) fn detach(&mut self, id: WorldObjectId) -> bool {
        for items in self.slots.values_mut() {
            if let Some(index) = items.iter().position(|&item| item == id) {
                items.remove(index);
                self.special_objects.remove(&id);
                return true;
            }
        }
        false
    }

    /// Индекс напольной мебели (порядок создания) со свободным местом —
    /// API для `research.rs`; сам предмет хранится по тайлу в `slots`.
    pub(super) fn find_shelf(
        &self,
        position: [f32; 3],
        preferred: Option<(u16, u16)>,
    ) -> Option<usize> {
        let available = |index: usize, tile: &Point| {
            self.slots.get(tile).map_or(0, |items| items.len()) < ITEMS_PER_SHELF
                && self.furniture.get(index).is_some()
        };
        if let Some(tile) = preferred {
            if let Some(index) = self
                .furniture
                .iter()
                .position(|&(t, _)| t == tile)
                .filter(|&index| available(index, &tile))
            {
                return Some(index);
            }
        }
        let distance = |tile: &Point| {
            let dx = f32::from(tile.0) - position[0];
            let dz = f32::from(tile.1) - position[2];
            dx * dx + dz * dz
        };
        // При равном расстоянии Rust сохраняет порядок создания шкафов;
        // Java берёт первый из обхода HashSet мебели.
        self.furniture
            .iter()
            .enumerate()
            .filter(|(index, (tile, _))| available(*index, tile))
            .min_by(|(_, &(tile_a, _)), (_, &(tile_b, _))| {
                distance(&tile_a).total_cmp(&distance(&tile_b))
            })
            .map(|(index, _)| index)
    }

    pub(super) fn place(
        &mut self,
        shelf_index: usize,
        id: WorldObjectId,
        owner_id: u8,
        objects: &mut [Option<WorldObject>],
    ) {
        let tile = self.furniture[shelf_index].0;
        let items = self.slots.entry(tile).or_default();
        debug_assert!(items.len() < ITEMS_PER_SHELF);
        items.push(id);
        if objects[id.0]
            .as_ref()
            .is_some_and(|object| object.library_item == Some(LibraryItem::Special))
        {
            self.special_objects.insert(id);
        }
        objects[id.0].as_mut().expect("object to store").owner_id = owner_id;
        for (index, &item) in items.iter().enumerate() {
            let offset = match (items.len(), index) {
                (ITEMS_PER_SHELF, 0) => PAIR_OFFSET,
                (ITEMS_PER_SHELF, _) => -PAIR_OFFSET,
                _ => 0.0,
            };
            objects[item.0].as_mut().expect("stored object").position = [
                f32::from(tile.0) + offset,
                STORED_HEIGHT,
                f32::from(tile.1) + offset,
            ];
        }
    }
}

impl World {
    pub fn library(&self, room_index: u32) -> Option<&LibraryStorage> {
        self.libraries.get(&room_index)
    }

    /// Кладёт существующую книгу/артефакт на предпочтительный или ближайший
    /// свободный шкаф. Повторное помещение в ту же комнату ничего не меняет.
    pub fn store_library_item(
        &mut self,
        room_index: u32,
        id: WorldObjectId,
        preferred: Option<(u16, u16)>,
    ) -> bool {
        let Some(room) = self
            .rooms
            .get(room_index as usize)
            .filter(|room| !room.destroyed)
        else {
            return false;
        };
        let Some(object) = self
            .object(id)
            .filter(|object| object.library_item.is_some())
        else {
            return false;
        };
        let position = object.position;
        for (&index, storage) in &self.libraries {
            if storage.stored_objects().any(|item| item == id) {
                return index == room_index;
            }
        }
        let Some(storage) = self.libraries.get_mut(&room_index) else {
            return false;
        };
        let Some(shelf) = storage.find_shelf(position, preferred) else {
            return false;
        };
        storage.place(shelf, id, room.owner_id, &mut self.objects);
        true
    }

    /// Снимает предмет с полки, не удаляя его и не сдвигая оставшегося соседа.
    pub fn release_library_item(&mut self, room_index: u32, id: WorldObjectId) -> bool {
        let Some(storage) = self.libraries.get_mut(&room_index) else {
            return false;
        };
        if !storage.detach(id) {
            return false;
        }
        self.lower_library_item(id);
        true
    }

    /// Убирает напольный шкаф и освобождает его содержимое (`furnitureChanged`).
    /// Не перестраивает геометрию комнаты или остальную мебель.
    pub fn remove_library_shelf(&mut self, room_index: u32, tile: (u16, u16)) -> bool {
        let Some(storage) = self.libraries.get_mut(&room_index) else {
            return false;
        };
        let Some(index) = storage.furniture.iter().position(|&(t, _)| t == tile) else {
            return false;
        };
        let (_, furniture) = storage.furniture.remove(index);
        let items = storage.slots.remove(&tile).unwrap_or_default();
        for id in &items {
            storage.special_objects.remove(id);
        }
        self.objects[furniture.0] = None;
        for id in items {
            self.lower_library_item(id);
        }
        true
    }

    /// Замораживает вместимость исследователей библиотеки по мебели на
    /// момент регистрации (`RoomResearcherControl` в Java).
    pub(super) fn register_library_room(&mut self, room_index: u32) {
        if let Some(storage) = self.libraries.get_mut(&room_index) {
            let furniture = storage.furniture.len() + storage.wall_furniture.len();
            storage.max_researchers = if furniture == 0 { 0 } else { furniture + 1 };
        }
    }

    /// `AbstractLibraryStorageControl.destroy`: хранимые предметы
    /// выпускаются на пол, запись хранилища снимается.
    pub(super) fn destroy_library_storage(&mut self, room_index: u32) {
        if let Some(storage) = self.libraries.remove(&room_index) {
            for id in storage.stored_objects() {
                self.lower_library_item(id);
            }
        }
    }

    fn lower_library_item(&mut self, id: WorldObjectId) {
        self.objects[id.0]
            .as_mut()
            .expect("released object")
            .position[1] = FLOOR_HEIGHT;
    }

    pub(super) fn capture_library_items(&mut self, room_index: u32, player_id: u8) {
        if let Some(storage) = self.libraries.get(&room_index) {
            for id in storage.stored_objects() {
                self.objects[id.0]
                    .as_mut()
                    .expect("captured object")
                    .owner_id = player_id;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{
        room_flag, Player, Room, TileConstruction,
    };
    use ok_assets::kwd::catalog2::KeeperSpell;
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::researchable::ResearchableType;

    const ROCK: u8 = 1;
    const LIBRARY_TERRAIN: u8 = 3;
    const PLAYER: u8 = 3;

    fn library_world() -> (KwdFile, World) {
        let room = Room {
            room_id: LIBRARY_ROOM_ID,
            name: "Library".into(),
            terrain_id: LIBRARY_TERRAIN,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::SPECIAL_TILES,
            // Шкаф и любая другая напольная мебель: Java считает всю.
            objects: [OBJECT_BOOKCASE_ID, 65, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        let mut tiles = Vec::new();
        for y in 0..7 {
            for x in 0..7 {
                let terrain_id = if (1..=5).contains(&x) && (1..=5).contains(&y) {
                    LIBRARY_TERRAIN
                } else {
                    ROCK
                };
                tiles.push(Tile {
                    terrain_id,
                    player_id: PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 7,
                height: 7,
                tiles,
            }),
            terrain_tiles: Some(BTreeMap::from([
                (
                    ROCK,
                    Terrain {
                        terrain_id: ROCK,
                        flags: terrain_flag::SOLID,
                        ..Default::default()
                    },
                ),
                (
                    LIBRARY_TERRAIN,
                    Terrain {
                        terrain_id: LIBRARY_TERRAIN,
                        flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                        ..Default::default()
                    },
                ),
            ])),
            objects: Some([(OBJECT_SPELL_BOOK_ID, ok_assets::kwd::catalog::GameObject {
                object_id: OBJECT_SPELL_BOOK_ID,
                flags: ok_assets::kwd::catalog::object_flag::PLACEABLE
                    | ok_assets::kwd::catalog::object_flag::OBJECT_TYPE_SPELL_BOOK,
                ..Default::default()
            })].into()),
            keeper_spells: Some(BTreeMap::from([(
                1,
                KeeperSpell {
                    keeper_spell_id: 1,
                    bonus_r_time: 100,
                    ..Default::default()
                },
            )])),
            rooms: Some(BTreeMap::from([(LIBRARY_ROOM_ID, room.clone())])),
            rooms_by_terrain_id: Some(BTreeMap::from([(
                LIBRARY_TERRAIN,
                room,
            )])),
            players: Some(BTreeMap::from([(
                PLAYER,
                Player {
                    player_id: PLAYER,
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let world = World::new(&kwd, &[PLAYER]).unwrap();
        (kwd, world)
    }

    fn spawn_book(
        world: &mut World,
        x: u16,
        y: u16,
        kind: ResearchableType,
        id: i16,
    ) -> WorldObjectId {
        world.push_object(WorldObject {
            object_id: OBJECT_SPELL_BOOK_ID,
            owner_id: PLAYER,
            position: [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: Some(LibraryItem::SpellBook { kind, id }),
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        })
    }

    #[test]
    fn picked_up_library_book_releases_its_shelf_before_next_placement_and_capture() {
        use crate::player_hand_input::{HandFeedback, HandInput, PickTarget, PlayerHands};
        use ok_assets::kwd::catalog::object_flag::CAN_BE_PICKED_UP;

        let (mut kwd, _) = library_world();
        kwd.objects.as_mut().unwrap().get_mut(&OBJECT_SPELL_BOOK_ID).unwrap().flags |= CAN_BE_PICKED_UP;
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let tile = (3, 3);
        let room = world.tile(tile.0, tile.1).unwrap().room_id.unwrap();
        let book = spawn_book(&mut world, tile.0, tile.1, ResearchableType::Spell, 1);
        assert!(world.store_library_item(room, book, Some(tile)));
        let mut hands = PlayerHands::default();
        assert_eq!(hands.apply(&mut world, &kwd, PLAYER + 1, HandInput::Pick(PickTarget::Object(book))), None);
        assert_eq!(world.library(room).unwrap().used_capacity(), 1);
        assert_eq!(hands.apply(&mut world, &kwd, PLAYER, HandInput::Pick(PickTarget::Object(book))),
            Some(HandFeedback::Picked));
        assert!(world.object(book).is_none());
        let other = spawn_book(&mut world, tile.0, tile.1, ResearchableType::Spell, 1);
        // Old code dereferenced the missing first item here ("stored object").
        assert!(world.store_library_item(room, other, Some(tile)));
        assert_eq!(world.library(room).unwrap().stored_objects().collect::<Vec<_>>(), vec![other]);
        world.capture_library_items(room, PLAYER + 1);
        assert_eq!(world.object(other).unwrap().owner_id, PLAYER + 1);
        let serial = hands.entries(PLAYER)[0].serial;
        assert_eq!(hands.apply(&mut world, &kwd, PLAYER, HandInput::Drop {
            serial, tile, point: [3.0, 3.0], on: None
        }), Some(HandFeedback::Dropped { gold: false }));
        assert!(hands.entries(PLAYER).is_empty());
        world.tick_loose_objects(&kwd);
        assert_eq!(world.library(room).unwrap().used_capacity(), 2);
        assert!(world.library(room).unwrap().stored_objects().any(|id| id == book));
        assert_eq!(world.object(book).unwrap().owner_id, PLAYER);
    }

    #[test]
    fn activating_a_stored_special_frees_the_shared_shelf_slot() {
        use ok_assets::kwd::catalog::{object_flag, GameObject};

        const INCREASE_GOLD: u8 = 121;
        let (mut kwd, mut world) = library_world();
        kwd.objects.get_or_insert_with(BTreeMap::new).insert(INCREASE_GOLD, GameObject {
            object_id: INCREASE_GOLD, flags: object_flag::OBJECT_TYPE_SPECIAL,
            ..GameObject::default()
        });
        let room = world.tile(3, 3).unwrap().room_id.unwrap();
        let special = spawn_book(&mut world, 3, 3, ResearchableType::Spell, 1);
        let object = world.objects[special.0].as_mut().unwrap();
        object.object_id = INCREASE_GOLD;
        object.library_item = Some(LibraryItem::Special);
        assert!(world.store_library_item(room, special, Some((3, 3))));
        let capacity = world.library(room).unwrap().max_capacity();
        for _ in 1..capacity {
            let book = spawn_book(&mut world, 3, 3, ResearchableType::Spell, 1);
            assert!(world.store_library_item(room, book, Some((3, 3))));
        }
        let extra = spawn_book(&mut world, 3, 3, ResearchableType::Spell, 1);
        assert!(!world.store_library_item(room, extra, None));

        assert!(world.activate_special_object(&kwd, PLAYER, special));
        assert!(world.object(special).is_none());
        assert_eq!(world.library(room).unwrap().used_special_capacity(), 0);
        assert_eq!(world.library(room).unwrap().used_capacity(), capacity - 1);
        assert!(world.store_library_item(room, extra, None));
    }

    /// E17: вместимость — два места на каждую напольную мебель, включая
    /// не-шкафы; полки идут в порядке создания (x, затем y).
    #[test]
    fn capacity_counts_all_floor_furniture_in_creation_order() {
        let (_kwd, world) = library_world();
        let room = world.tile(3, 3).unwrap().room_id.expect("библиотека");
        let storage = world.library(room).expect("хранилище");

        // Внутри комнаты 5×5 девять тайлов с мебелью, по два места на каждый.
        assert_eq!(storage.max_capacity(), 9 * ITEMS_PER_SHELF);
        assert_eq!(
            storage.shelf_tiles().collect::<Vec<_>>(),
            vec![
                (2, 2),
                (2, 3),
                (2, 4),
                (3, 2),
                (3, 3),
                (3, 4),
                (4, 2),
                (4, 3),
                (4, 4),
            ]
        );
    }

    #[test]
    fn nonplaceable_book_is_not_shelved() {
        let (mut kwd, mut world) = library_world();
        kwd.objects.as_mut().unwrap().get_mut(&OBJECT_SPELL_BOOK_ID).unwrap().flags &=
            !ok_assets::kwd::catalog::object_flag::PLACEABLE;
        let room = world.tile(3, 3).unwrap().room_id.unwrap();
        let book = spawn_book(&mut world, 3, 3, ResearchableType::Spell, 1);
        world.tick_loose_objects(&kwd);
        assert!(world.object(book).is_some());
        assert_eq!(world.library(room).unwrap().used_capacity(), 0);
    }

    /// E16: свободная книга на тайле Библиотеки кладётся на полку, получает
    /// владельца комнаты, а `PlayerSpellbookSystem` открывает заклинание.
    #[test]
    fn loose_spellbook_is_shelved_and_grants_discovery() {
        let (kwd, mut world) = library_world();
        let room = world.tile(3, 3).unwrap().room_id.expect("библиотека");
        let book = spawn_book(&mut world, 3, 3, ResearchableType::Spell, 1);

        world.tick_loose_objects(&kwd);

        assert!(
            world
                .library(room)
                .unwrap()
                .stored_objects()
                .any(|stored| stored == book)
        );
        assert_eq!(world.object(book).unwrap().owner_id, PLAYER);
        let spell = world
            .keeper(PLAYER)
            .unwrap()
            .available_spells()
            .iter()
            .find(|spell| spell.id() == 1)
            .expect("заклинание доступно");
        assert!(!spell.is_discovered());

        // `PlayerSpellbookSystem` учитывает книги на границе такта.
        world.tick_stored_books();
        assert!(
            world
                .keeper(PLAYER)
                .unwrap()
                .available_spells()
                .iter()
                .find(|spell| spell.id() == 1)
                .unwrap()
                .is_discovered()
        );
    }

    /// L7/M6: два места на тайл общие для книг; вместимость исследователей
    /// замораживается регистрацией и не падает при уборке шкафа.
    #[test]
    fn slots_are_per_tile_and_researcher_capacity_freezes_at_register() {
        let (_kwd, mut world) = library_world();
        let room = world.tile(3, 3).unwrap().room_id.expect("библиотека");
        let books: Vec<WorldObjectId> = (0..3)
            .map(|_| spawn_book(&mut world, 2, 2, ResearchableType::Spell, 1))
            .collect();
        for &book in &books {
            assert!(world.store_library_item(room, book, Some((2, 2))));
        }
        {
            let storage = world.library(room).unwrap();
            // Третья книга не влезла в две места тайла (2,2) — ушла на соседний.
            assert_eq!(storage.slots[&(2, 2)].len(), ITEMS_PER_SHELF);
            assert_eq!(storage.used_capacity(), 3);
        }
        world.register_library_room(room);
        let frozen = world.library(room).unwrap().researcher_capacity();
        assert_eq!(frozen, 10);

        assert!(world.remove_library_shelf(room, (2, 2)));

        let storage = world.library(room).unwrap();
        assert_eq!(storage.researcher_capacity(), frozen, "снимок не пересчитывается");
        assert_eq!(storage.used_capacity(), 1);
        for &book in &books[..2] {
            assert_eq!(world.object(book).unwrap().position[1], FLOOR_HEIGHT);
        }
    }
}
