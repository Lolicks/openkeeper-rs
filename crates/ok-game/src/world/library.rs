//! Порт хранилищ `LibraryController` / `AbstractLibraryStorageControl`.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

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

#[derive(Debug)]
struct Shelf {
    tile: (u16, u16),
    furniture: WorldObjectId,
    items: Vec<WorldObjectId>,
}

/// Книги и артефакты занимают одни и те же два места на напольном шкафу.
#[derive(Debug, Default)]
pub struct LibraryStorage {
    shelves: Vec<Shelf>,
    wall_furniture: Vec<(Point, WorldObjectId)>,
}

impl LibraryStorage {
    pub fn max_capacity(&self) -> usize {
        self.shelves.len() * ITEMS_PER_SHELF
    }

    pub fn used_capacity(&self) -> usize {
        self.shelves.iter().map(|shelf| shelf.items.len()).sum()
    }

    /// В Java учитывается и настенная мебель, но только при подсчёте рабочих мест.
    pub fn researcher_capacity(&self) -> usize {
        let furniture = self.shelves.len() + self.wall_furniture.len();
        if furniture == 0 {
            0
        } else {
            furniture + 1
        }
    }

    pub fn shelf_tiles(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.shelves.iter().map(|shelf| shelf.tile)
    }

    pub(super) fn add_shelf(&mut self, tile: (u16, u16), furniture: WorldObjectId) {
        self.shelves.push(Shelf {
            tile,
            furniture,
            items: Vec::new(),
        });
    }

    pub(super) fn add_wall_furniture(&mut self, tile: Point, furniture: WorldObjectId) {
        self.wall_furniture.push((tile, furniture));
    }

    /// В Java RoomResearcherControl сначала перебирает напольные, затем настенные предметы.
    pub(super) fn research_furniture(
        &self,
    ) -> impl Iterator<Item = (Point, WorldObjectId, bool)> + '_ {
        self.shelves
            .iter()
            .map(|shelf| (shelf.tile, shelf.furniture, false))
            .chain(
                self.wall_furniture
                    .iter()
                    .map(|&(tile, object)| (tile, object, true)),
            )
    }

    pub fn stored_objects(&self) -> impl Iterator<Item = WorldObjectId> + '_ {
        self.shelves
            .iter()
            .flat_map(|shelf| shelf.items.iter().copied())
    }

    pub(super) fn find_shelf(
        &self,
        position: [f32; 3],
        preferred: Option<(u16, u16)>,
    ) -> Option<usize> {
        let available = self
            .shelves
            .iter()
            .enumerate()
            .filter(|(_, shelf)| shelf.items.len() < ITEMS_PER_SHELF);
        if let Some(tile) = preferred {
            if let Some((index, _)) = available.clone().find(|(_, shelf)| shelf.tile == tile) {
                return Some(index);
            }
        }
        let distance = |shelf: &Shelf| {
            let dx = f32::from(shelf.tile.0) - position[0];
            let dz = f32::from(shelf.tile.1) - position[2];
            dx * dx + dz * dz
        };
        // При равном расстоянии Rust сохраняет порядок создания шкафов;
        // Java берёт первый из обхода HashSet мебели.
        available
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
            .map(|(index, _)| index)
    }

    pub(super) fn place(
        &mut self,
        shelf_index: usize,
        id: WorldObjectId,
        owner_id: u8,
        objects: &mut [Option<WorldObject>],
    ) {
        let shelf = &mut self.shelves[shelf_index];
        debug_assert!(shelf.items.len() < ITEMS_PER_SHELF);
        shelf.items.push(id);
        objects[id.0].as_mut().expect("object to store").owner_id = owner_id;
        for (index, &item) in shelf.items.iter().enumerate() {
            let offset = match (shelf.items.len(), index) {
                (ITEMS_PER_SHELF, 0) => PAIR_OFFSET,
                (ITEMS_PER_SHELF, _) => -PAIR_OFFSET,
                _ => 0.0,
            };
            objects[item.0].as_mut().expect("stored object").position = [
                f32::from(shelf.tile.0) + offset,
                STORED_HEIGHT,
                f32::from(shelf.tile.1) + offset,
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
        for shelf in &mut storage.shelves {
            if let Some(index) = shelf.items.iter().position(|&item| item == id) {
                shelf.items.remove(index);
                self.lower_library_item(id);
                return true;
            }
        }
        false
    }

    /// Убирает напольный шкаф и освобождает его содержимое (`furnitureChanged`).
    /// Не перестраивает геометрию комнаты или остальную мебель.
    pub fn remove_library_shelf(&mut self, room_index: u32, tile: (u16, u16)) -> bool {
        let Some(storage) = self.libraries.get_mut(&room_index) else {
            return false;
        };
        let Some(index) = storage.shelves.iter().position(|shelf| shelf.tile == tile) else {
            return false;
        };
        let shelf = storage.shelves.remove(index);
        self.objects[shelf.furniture.0] = None;
        for id in shelf.items {
            self.lower_library_item(id);
        }
        true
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
