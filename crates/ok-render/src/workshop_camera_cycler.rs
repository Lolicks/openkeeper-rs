//! Порт `WorkshopCameraCycler`: ПКМ по иконке двери/ловушки в Мастерской
//! переводит камеру к следующему экземпляру этого типа, который есть у
//! игрока (по кругу, включая чертежи).
//!
//! Оригинал: Copyright (C) 2026 OpenKeeper, GPL-3.0-or-later.

use std::collections::HashMap;

use ok_game::world::{World, WorldDoorId};

/// Следующий элемент по кругу: первый id больше прошлого, иначе первый.
fn next_in_cycle(candidates: &[usize], last: Option<usize>) -> Option<usize> {
    let first = candidates.first().copied()?;
    match last {
        Some(last) => candidates
            .iter()
            .copied()
            .find(|&id| id > last)
            .or(Some(first)),
        None => Some(first),
    }
}

/// Последняя выбранная сущность по типу (порт `lastDoors`/`lastTraps`).
#[derive(Default)]
pub struct WorkshopCameraCycler {
    /// Тип двери -> id последней выбранной двери.
    last_doors: HashMap<u8, WorldDoorId>,
    /// Тип ловушки -> индекс последней выбранной ловушки.
    last_traps: HashMap<u8, usize>,
}

impl WorkshopCameraCycler {
    /// `nextDoor`: следующая дверь того же типа у игрока по возрастанию id,
    /// иначе первая. `None` — таких дверей нет.
    pub fn next_door(&mut self, world: &World, player_id: u8, door_id: u8) -> Option<[f32; 3]> {
        self.door_position(door_id, world.doors_with_ids()
            .filter(|(_, door)| door.door_id == door_id && door.owner_id == player_id)
            .map(|(id, door)| (id, door.point)).collect())
    }

    #[cfg(windows)]
    pub(crate) fn next_map_door(
        &mut self, map: &ok_game::map_scene_snapshot::MapSceneSnapshot, player_id: u8, door_id: u8,
    ) -> Option<[f32; 3]> {
        self.door_position(door_id, map.doors_with_ids()
            .filter(|(_, door)| door.door_id == door_id && door.owner_id == player_id)
            .map(|(id, door)| (id, door.point)).collect())
    }

    fn door_position(
        &mut self, door_id: u8, candidates: Vec<(WorldDoorId, (u16, u16))>,
    ) -> Option<[f32; 3]> {
        let ids: Vec<_> = candidates.iter().map(|(id, _)| id.index()).collect();
        let last = self.last_doors.get(&door_id).map(|id| id.index());
        let selected = next_in_cycle(&ids, last)?;
        let id = WorldDoorId::from_index(selected);
        self.last_doors.insert(door_id, id);
        let (_, (x, y)) = candidates.into_iter().find(|(candidate, _)| *candidate == id)?;
        Some([f32::from(x), ok_game::world::FLOOR_HEIGHT, f32::from(y)])
    }

    /// `nextTrap`: следующая ловушка того же типа у игрока по возрастанию
    /// индекса, иначе первая.
    pub fn next_trap(&mut self, world: &World, player_id: u8, trap_id: u8) -> Option<[f32; 3]> {
        self.trap_position(world.traps(), player_id, trap_id)
    }

    #[cfg(windows)]
    pub(crate) fn next_map_trap(
        &mut self, map: &ok_game::map_scene_snapshot::MapSceneSnapshot, player_id: u8, trap_id: u8,
    ) -> Option<[f32; 3]> {
        self.trap_position(map.traps(), player_id, trap_id)
    }

    fn trap_position(
        &mut self, traps: &[ok_game::world::WorldTrap], player_id: u8, trap_id: u8,
    ) -> Option<[f32; 3]> {
        let candidates: Vec<usize> = traps.iter().enumerate()
            .filter(|(_, trap)| trap.trap_id == trap_id && trap.owner_id == player_id && !trap.removed)
            .map(|(index, _)| index)
            .collect();
        let last = self.last_traps.get(&trap_id).copied();
        let selected = next_in_cycle(&candidates, last)?;
        self.last_traps.insert(trap_id, selected);
        let (x, y) = traps.get(selected)?.point?;
        Some([f32::from(x), ok_game::world::FLOOR_HEIGHT, f32::from(y)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Цикл идёт по возрастанию и заворачивается на первый.
    #[test]
    fn cycles_ascending_and_wraps() {
        let candidates = [2, 5, 9];
        assert_eq!(next_in_cycle(&candidates, None), Some(2));
        assert_eq!(next_in_cycle(&candidates, Some(2)), Some(5));
        assert_eq!(next_in_cycle(&candidates, Some(5)), Some(9));
        assert_eq!(next_in_cycle(&candidates, Some(9)), Some(2));
        // Прошлый id мог исчезнуть: берётся первый больше него.
        assert_eq!(next_in_cycle(&candidates, Some(3)), Some(5));
        assert_eq!(next_in_cycle(&[], Some(3)), None);
    }
}
