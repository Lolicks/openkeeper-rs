//! `CreatureController.checkSurroundings` и чувства из `PositionSystem`.

use std::collections::HashSet;

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

use super::{World, WorldCreatureId, WorldDoorId, NEUTRAL_PLAYER_ID};
use crate::keeper::GOOD_PLAYER_ID;
use crate::movement::position_tile;
use crate::navigation::{offset, Point};

/// Порт `Door.DoorFlag.IS_BARRICADE`.
const DOOR_IS_BARRICADE: u32 = 0x0040;

/// Сущность в индексе `PositionSystem.entitiesByMapTile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Sensed {
    Creature(usize),
    Object(usize),
    Door(WorldDoorId),
}

impl World {
    /// `PositionSystem.isBarricade`: первая дверь на тайле.
    fn is_barricade(&self, kwd: &KwdFile, point: Point) -> bool {
        self.doors_at(point).next().is_some_and(|(_, door)| {
            kwd.doors
                .as_ref()
                .and_then(|defs| defs.get(&door.door_id))
                .is_some_and(|def| def.flags & DOOR_IS_BARRICADE != 0)
        })
    }

    /// `PositionSystem.addSensedEntities`: тайлы, до которых доходят чувства.
    fn sensed_tiles(&self, kwd: &KwdFile, start: Point, range: i32, player_id: u8, over_barricades: bool) -> HashSet<Point> {
        let mut visited = HashSet::new();
        let mut sensed = HashSet::new();
        let mut tiles = vec![start];
        let mut distance = 0;
        while distance <= range && !tiles.is_empty() {
            let mut next = Vec::new();
            for point in tiles {
                let blocks_senses = self
                    .tile(point.0, point.1)
                    .is_none_or(|tile| self.terrain(kwd, tile).is_some_and(|t| t.has_flag(terrain_flag::SOLID)));
                if !visited.insert(point) || blocks_senses {
                    continue;
                }
                sensed.insert(point);

                // Дверь закрывает обзор (DK II 0x4511A0), через баррикаду видно
                if self.blocking_door(point, player_id).is_some() && !(over_barricades && self.is_barricade(kwd, point)) {
                    continue;
                }
                next.extend([(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().filter_map(|(x, y)| offset(point, x, y)));
            }
            tiles = next;
            distance += 1;
        }
        sensed
    }

    /// Сущности на тайлах в том виде, в каком их видит индекс `PositionSystem`
    /// в начале такта: объекты, созданные в этом такте, попадут туда в следующем.
    fn entities_on(&self, tiles: &HashSet<Point>) -> Vec<Sensed> {
        let creatures = self.creatures.iter().enumerate().filter_map(|(index, creature)| {
            let tile = position_tile(creature.pose.position)?;
            tiles.contains(&tile).then_some(Sensed::Creature(index))
        });
        let objects = self.objects[..self.gold_lookup_limit].iter().enumerate().filter_map(|(index, object)| {
            let object = object.as_ref()?;
            let tile = position_tile([object.position[0], object.position[2]])?;
            tiles.contains(&tile).then_some(Sensed::Object(index))
        });
        let doors = tiles.iter().flat_map(|&point| self.doors_at(point).map(|(id, _)| Sensed::Door(id)));
        creatures.chain(objects).chain(doors).collect()
    }

    fn sensed_owner(&self, entity: Sensed) -> Option<u8> {
        match entity {
            Sensed::Creature(index) => Some(self.creatures[index].owner_id),
            Sensed::Object(index) => Some(self.objects[index].as_ref()?.owner_id),
            Sensed::Door(id) => Some(self.door(id)?.owner_id),
        }
    }

    fn set_sensed_owner(&mut self, entity: Sensed, owner: u8) {
        match entity {
            Sensed::Creature(index) => self.creatures[index].owner_id = owner,
            Sensed::Object(index) => {
                if let Some(object) = self.objects[index].as_mut() {
                    object.owner_id = owner;
                }
            }
            Sensed::Door(id) => {
                if let Some(door) = self.door_mut(id) {
                    door.owner_id = owner;
                }
            }
        }
    }

    /// `CreatureController.checkSurroundings`: всё нейтральное в пределах
    /// чувств переходит игроку существа. Как и в оригинале, `convertCreature`
    /// сбрасывает автомат самого существа в `IDLE`, а не цели, и считает
    /// нейтральной в том числе кучу золота, брошенную рабочим. Возвращает
    /// true, если сброс был: `WORK.exit` снимает задачу, `IDLE.enter` ставит
    /// рабочего в очередь безработных этого же такта.
    pub(super) fn check_surroundings(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        if owner == NEUTRAL_PLAYER_ID || i16::from(owner) == GOOD_PLAYER_ID {
            return false;
        }
        // `Senses` есть только у существ с `Health`
        if creature.health.is_none() {
            return false;
        }
        let Some(start) = position_tile(creature.pose.position) else { return false };
        let range = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
            .map_or(0, |def| def.attributes.distance_can_hear.max(def.attributes.distance_can_see) as i32);

        let sensed = self.entities_on(&self.sensed_tiles(kwd, start, range, owner, true));
        let mut unblocked = None;
        let mut converted = false;
        for entity in sensed {
            if entity == Sensed::Creature(id.0) || self.sensed_owner(entity) != Some(NEUTRAL_PLAYER_ID) {
                continue;
            }
            // `isBehindBlockingDoor`: те же чувства, но баррикада тоже останавливает
            let unblocked = unblocked.get_or_insert_with(|| self.entities_on(&self.sensed_tiles(kwd, start, range, owner, false)));
            if !unblocked.contains(&entity) {
                continue;
            }
            // Ошибка оригинала: `removeFromRoomStrorage` и `removeLair` относятся
            // к самому существу, а не к цели, и оно теряет свою кровать при каждом
            // обращении. Хранилища у существа нет. `Objective` здесь не моделируется.
            self.remove_lair(id);
            self.set_sensed_owner(entity, owner);
            converted = true;
        }
        converted
    }
}
