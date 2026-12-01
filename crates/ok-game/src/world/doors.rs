//! Состояние дверей для `DoorsController` и `PositionSystem`.

use std::collections::HashMap;

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use super::World;
use crate::navigation::{offset, Point, CARDINAL};

const LOCKED: u8 = 1;
const BLUEPRINT: u8 = 2;
const IS_BARRICADE: u32 = 0x0040;

/// Ссылка на дверь не переиспользуется после её удаления.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldDoorId(usize);

#[derive(Debug, Clone, Copy)]
enum Support {
    EastWest,
    NorthSouth,
    Free,
}

impl Support {
    fn stands(self, world: &World, kwd: &KwdFile, point: Point) -> bool {
        let walls = match self {
            Self::EastWest => [(-1, 0), (1, 0)],
            Self::NorthSouth => [(0, -1), (0, 1)],
            Self::Free => return true,
        };
        walls.into_iter().all(|(dx, dy)| {
            offset(point, dx, dy)
                .and_then(|(x, y)| world.tile(x, y))
                .is_some_and(|tile| World::has_flag(kwd, tile.terrain_id, terrain_flag::SOLID))
        })
    }
}

#[derive(Debug)]
pub struct WorldDoor {
    pub point: Point,
    pub door_id: u8,
    pub owner_id: u8,
    pub locked: bool,
    pub blueprint: bool,
    /// Здоровье из каталога, пока без боевого урона. У чертежа здоровья нет.
    max_health: u16,
    /// Дверь не поворачивается, когда теряет стену с одной из сторон.
    support: Support,
}

impl WorldDoor {
    pub(super) fn is_breakable(&self) -> bool {
        !self.blueprint && self.max_health > 0
    }

    fn stands(&self, world: &World, kwd: &KwdFile) -> bool {
        world
            .tile(self.point.0, self.point.1)
            .is_some_and(|tile| tile.owner_id == self.owner_id)
            && self.support.stands(world, kwd, self.point)
    }
}

#[derive(Default)]
pub(super) struct WorldDoors {
    entries: Vec<Option<WorldDoor>>,
    by_tile: HashMap<Point, Vec<WorldDoorId>>,
}

impl World {
    pub(super) fn load_doors(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else { return };
        for thing in things {
            let Thing::Door(door) = thing else { continue };
            let (Ok(x), Ok(y)) = (u16::try_from(door.pos_x), u16::try_from(door.pos_y)) else {
                continue;
            };
            self.insert_door(
                kwd,
                (x, y),
                door.door_id,
                door.player_id,
                door.flag == LOCKED,
                door.flag == BLUEPRINT,
            );
        }
    }

    fn insert_door(
        &mut self,
        kwd: &KwdFile,
        point: Point,
        door_id: u8,
        owner_id: u8,
        locked: bool,
        blueprint: bool,
    ) -> Option<WorldDoorId> {
        let definition = kwd.doors.as_ref()?.get(&door_id)?;
        if !self.players.contains(&owner_id) {
            return None;
        }
        let support = if definition.flags & IS_BARRICADE != 0 {
            Support::Free
        } else if !Support::EastWest.stands(self, kwd, point)
            && Support::NorthSouth.stands(self, kwd, point)
        {
            Support::NorthSouth
        } else {
            Support::EastWest
        };
        let door = WorldDoor {
            point,
            door_id,
            owner_id,
            locked,
            blueprint,
            max_health: definition.health,
            support,
        };
        if !door.stands(self, kwd) {
            return None;
        }
        let id = WorldDoorId(self.doors.entries.len());
        self.doors.entries.push(Some(door));
        self.doors.by_tile.entry(point).or_default().push(id);
        Some(id)
    }

    pub fn door(&self, id: WorldDoorId) -> Option<&WorldDoor> {
        self.doors.entries.get(id.0)?.as_ref()
    }

    pub(super) fn door_mut(&mut self, id: WorldDoorId) -> Option<&mut WorldDoor> {
        self.doors.entries.get_mut(id.0)?.as_mut()
    }

    pub fn doors_at(&self, point: Point) -> impl Iterator<Item = (WorldDoorId, &WorldDoor)> {
        self.doors
            .by_tile
            .get(&point)
            .into_iter()
            .flatten()
            .filter_map(|&id| Some((id, self.door(id)?)))
    }

    pub fn blocking_door(&self, point: Point, player_id: u8) -> Option<WorldDoorId> {
        let (id, door) = self.doors_at(point).find(|(_, door)| !door.blueprint)?;
        (door.locked || door.owner_id != player_id).then_some(id)
    }

    /// Создать чертёж после проверки стоимости и прочих условий строительства.
    pub fn add_door_blueprint(
        &mut self,
        kwd: &KwdFile,
        point: Point,
        door_id: u8,
        owner_id: u8,
    ) -> Option<WorldDoorId> {
        if self.doors.by_tile.contains_key(&point) {
            return None;
        }
        self.insert_door(kwd, point, door_id, owner_id, false, true)
    }

    pub fn build_door(&mut self, id: WorldDoorId) -> bool {
        let Some(Some(door)) = self.doors.entries.get_mut(id.0) else {
            return false;
        };
        std::mem::replace(&mut door.blueprint, false)
    }

    pub fn toggle_door_lock(&mut self, id: WorldDoorId, player_id: u8) -> bool {
        let Some(Some(door)) = self.doors.entries.get_mut(id.0) else {
            return false;
        };
        if door.blueprint || door.owner_id != player_id {
            return false;
        }
        door.locked = !door.locked;
        true
    }

    pub fn remove_door(&mut self, id: WorldDoorId) -> bool {
        let Some(door) = self.doors.entries.get_mut(id.0).and_then(Option::take) else {
            return false;
        };
        if let Some(ids) = self.doors.by_tile.get_mut(&door.point) {
            ids.retain(|&other| other != id);
            if ids.is_empty() {
                self.doors.by_tile.remove(&door.point);
            }
        }
        true
    }

    /// Слушатель `DoorFallListener`: проверяет изменённую клетку и её соседей.
    pub(super) fn fall_unsupported_doors(&mut self, kwd: &KwdFile, point: Point) {
        let affected = std::iter::once(point).chain(
            CARDINAL
                .into_iter()
                .filter_map(|(dx, dy)| offset(point, dx, dy)),
        );
        let world = &*self;
        let fallen: Vec<_> = affected
            .flat_map(|p| world.doors_at(p))
            .filter_map(|(id, door)| (!door.stands(world, kwd)).then_some(id))
            .collect();
        for id in fallen {
            self.remove_door(id);
        }
    }
}
