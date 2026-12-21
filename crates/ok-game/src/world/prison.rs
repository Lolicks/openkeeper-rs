//! Порт тюрьмы: `RoomPrisonerControl`, `PrisonController` (хранение
//! пленников, вместимость, открыто/закрыто) и `PrisonOvercrowdingSystem`
//! (бросок на побег при каждом вселении сверх вместимости) —
//! OpenKeeper, GPL-3.0-or-later.
//!
//! Пленник хранится на внутреннем тайле тюрьмы (`insideCoordinates`),
//! вместимость — внутренние тайлы плюс один; закрытая тюрьма
//! пленников не принимает. При потере комнаты (продажа/разрушение)
//! пленники освобождаются с возвратом своего владельца.

use std::collections::BTreeMap;

use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::position_tile;
use crate::navigation::{room_accessible, JavaRandom, PathFinder, Point};

use super::pay::misc_value;
use super::{World, WorldCreatureId, WorldObjectId};

/// Комната Тюрьмы (id 11).
pub(super) const PRISON_ROOM_ID: u8 = 11;

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::creatures::{creature_flag, Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscVariable, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const ENEMY: u8 = 4;

    fn fixture() -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&y) {
                                11
                            } else if (8..=10).contains(&x) && (1..=3).contains(&y) {
                                2
                            } else {
                                1
                            },
                            player_id: OWNER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (2, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (11, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| {
                    (
                        id,
                        Terrain { terrain_id: id, flags, ..Terrain::default() },
                    )
                })
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [
                    Room {
                        room_id: 11,
                        terrain_id: 11,
                        name: "Prison".to_string(),
                        flags: room_flag::SPECIAL_TILES,
                        ..Room::default()
                    },
                    Room {
                        room_id: 2,
                        terrain_id: 2,
                        flags: room_flag::SPECIAL_TILES,
                        objects: [22, 0, 0, 0, 0, 0, 0, 0],
                        ..Room::default()
                    },
                ]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [
                    (
                        1,
                        Creature {
                            creature_id: 1,
                            flags: creature_flag::IS_WORKER,
                            attributes: CreatureAttributes {
                                width: 0.75,
                                hp: 100,
                                speed: 2.0,
                                ..CreatureAttributes::default()
                            },
                            ..Creature::default()
                        },
                    ),
                    (
                        2,
                        Creature {
                            creature_id: 2,
                            attributes: CreatureAttributes {
                                width: 0.75,
                                hp: 100,
                                speed: 2.0,
                                ..CreatureAttributes::default()
                            },
                            ..Creature::default()
                        },
                    ),
                ]
                .into(),
            ),
            vars: Variables {
                variables: [
                    (
                        MiscType::OvercrowdingJailBreakPercentagePerExtraCreature.value(),
                        MiscVariable { variable_id: 151, value: 100.0, unknown1: 0, unknown2: 0 },
                    ),
                    (
                        MiscType::CreatureDyingStateDurationSeconds.value(),
                        MiscVariable { variable_id: 152, value: 30.0, unknown1: 0, unknown2: 0 },
                    ),
                    (
                        MiscType::PrisonModifyCreatureHealthPerSecond.value(),
                        MiscVariable { variable_id: 153, value: -5.0, unknown1: 0, unknown2: 0 },
                    ),
                ]
                .into_iter()
                .collect(),
                ..Variables::default()
            },
            things: Some(vec![
                Thing::KeeperCreature(KeeperCreature {
                    player_id: OWNER,
                    base: CreatureThing {
                        creature_id: 1,
                        pos_x: 6,
                        pos_y: 5,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
                Thing::KeeperCreature(KeeperCreature {
                    player_id: ENEMY,
                    base: CreatureThing {
                        creature_id: 2,
                        pos_x: 8,
                        pos_y: 6,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
                Thing::KeeperCreature(KeeperCreature {
                    player_id: OWNER,
                    base: CreatureThing {
                        creature_id: 2,
                        pos_x: 9,
                        pos_y: 6,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
            ]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        (kwd, world)
    }

    fn knock_out(world: &mut World, id: WorldCreatureId) {
        world.creatures[id.0].condition = super::super::CreatureCondition::Unconscious;
        world.creatures[id.0].unconscious_since = Some(0.0);
        world.creatures[id.0].health =
            Some(crate::movement::Health { current: 50, maximum: 100 });
    }

    #[test]
    fn worker_captures_enemy_to_prison() {
        let (kwd, mut world) = fixture();
        let worker = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        knock_out(&mut world, enemy);
        let mut rng = JavaRandom::new(7);
        world.assign_diggers(&kwd, vec![(worker, super::super::dig_work::WorkRequest::Enter)], 0.0, &mut rng);
        let work = world.creatures[worker.0].haul_work.expect("capture assigned");
        assert!(matches!(
            work,
            super::super::dig_work::HaulWork::Capture { phase: super::super::dig_work::HaulPhase::Fetch, .. }
        ));
        // Рабочий у врага: подбор, понес в тюрьму.
        world.creatures[worker.0].pose.position = [8.0, 6.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[enemy.0].hauled_by, Some(worker));
        // У места в тюрьме (единственный внутренний тайл (2,2)): вселение.
        // Конверсия захвата рабочим: бессознателен с 0 при длительности
        // умирания 30 с, игровое время вселения 29 с — остаётся 1 с =
        // 30 тактов здоровья плюс десятая часть максимума (10) = 40.
        world.game_time = 29.0;
        world.creatures[worker.0].pose.position = [1.94, 2.07];
        world.tick_hauling();
        world.creatures[worker.0].pose.position = [2.0, 2.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[worker.0].haul_work.is_none());
        let enemy_creature = &world.creatures[enemy.0];
        assert!(enemy_creature.imprisoned);
        assert_eq!(enemy_creature.control_id, OWNER);
        assert_eq!(enemy_creature.owner_id, ENEMY);
        assert_eq!(enemy_creature.pose.position, [1.94, 2.07]);
        assert_eq!(
            enemy_creature.health.map(|health| (health.current, health.maximum)),
            Some((40, 100)),
            "healthLeft=(30-(29-0))*30=30, +max/10=40"
        );
        assert!(enemy_creature.unconscious_since.is_none(), "бессознательность снята");
        assert_eq!(
            enemy_creature.condition,
            super::super::CreatureCondition::Mobile
        );
        // Дальше работает тюремное изменение здоровья (-5/с), а не
        // обратный отсчёт бессознательной смерти.
        world.game_time = 30.0;
        world.tick_health(&kwd, 30.0, 1.0 / 30.0);
        assert_eq!(
            world.creatures[enemy.0].health.map(|health| health.current),
            Some(35)
        );
        assert_ne!(
            world.creatures[enemy.0].condition,
            super::super::CreatureCondition::Dead
        );
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        assert_eq!(world.prison_prisoner_count(room_index), 1);
    }

    #[test]
    fn overcrowding_releases_everyone() {
        let (kwd, mut world) = fixture();
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        // Вместимость 3x3 тюрьмы: 1 внутренний тайл + 1 = 2.
        assert_eq!(world.prison_capacity(room_index), 2);
        let a = WorldCreatureId(1);
        let b = WorldCreatureId(2);
        knock_out(&mut world, a);
        knock_out(&mut world, b);
        world.store_prisoner(&kwd, room_index, a, (2, 2));
        world.store_prisoner(&kwd, room_index, b, (2, 2));
        assert_eq!(world.prison_prisoner_count(room_index), 2);
        // Третий сверх вместимости при 100%: при вселении ничего не
        // происходит (L3) — бросок отложен до такта переполнения.
        let c = world.spawn_creature(&kwd, 2, ENEMY, [8.0, 6.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        knock_out(&mut world, c);
        world.store_prisoner(&kwd, room_index, c, (2, 2));
        assert_eq!(world.prison_prisoner_count(room_index), 3, "бросок не при вселении");
        assert!(world.creatures[a.0].imprisoned);
        // Такт системы переполнения: побег всех.
        world.tick_prisons(&kwd);
        assert_eq!(world.prison_prisoner_count(room_index), 0);
        assert!(!world.creatures[a.0].imprisoned);
        assert_eq!(world.creatures[a.0].control_id, ENEMY);
    }

    #[test]
    fn pickup_frees_full_prison_capacity_and_pending_overcrowding_immediately() {
        let (kwd, mut world) = fixture();
        let room_index = world.rooms.iter().position(|room| room.room_id == 11).unwrap() as u32;
        world.disable_fog_of_war();
        let picked = world.push_test_creature([2.0, 2.0], ENEMY, false, true);
        let capacity = world.prison_capacity(room_index);
        assert!(capacity > 0);
        for _ in 1..capacity {
            let prisoner = world.spawn_creature(&kwd, 2, ENEMY, [2.0, 2.0], 1, crate::world::SpawnKind::Place).unwrap();
            world.store_prisoner(&kwd, room_index, prisoner, (2, 2));
        }
        world.store_prisoner(&kwd, room_index, picked, (2, 2));
        assert!(world.prison_is_full(room_index));

        assert_eq!(world.take_hand_creature_by_id(OWNER, picked), Some(picked));

        assert_eq!(world.prison_prisoner_count(room_index), capacity - 1);
        assert!(!world.prison_is_full(room_index));
        assert!(!world.prisons[&room_index].pending_overcrowding.contains(&picked));
        world.tick_prisons(&kwd);
        assert_eq!(world.prison_prisoner_count(room_index), capacity - 1);
    }

    /// Смерть пленника освобождает место в хранилище сразу
    /// (`processDeath`), а не на следующем такте синхронизации.
    #[test]
    fn death_frees_prison_storage() {
        let (kwd, mut world) = fixture();
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        let prisoner = WorldCreatureId(1);
        knock_out(&mut world, prisoner);
        world.store_prisoner(&kwd, room_index, prisoner, (2, 2));
        assert_eq!(world.prison_prisoner_count(room_index), 1);

        world.process_death(&kwd, prisoner);

        assert_eq!(world.prison_prisoner_count(room_index), 0);
        assert!(world.prisons[&room_index].prisoners.is_empty());
        assert!(world.prisons[&room_index].pending_overcrowding.is_empty());
    }

    /// Пленный сбросом руки (без конверсии рабочего): бессознательный
    /// таймер не убивает его в тюрьме — работает тюремное изменение.
    #[test]
    fn imprisoned_unconscious_skips_dying_countdown() {
        let (kwd, mut world) = fixture();
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        let prisoner = WorldCreatureId(1);
        knock_out(&mut world, prisoner);
        world.game_time = 100.0;
        world.store_prisoner(&kwd, room_index, prisoner, (2, 2));
        // Далеко за длительностью умирания (30 с): смерти нет, здоровье
        // только уменьшилось на тюремные -5 за истёкшую секунду.
        world.game_time = 101.0;
        world.tick_health(&kwd, 101.0, 1.0 / 30.0);
        let creature = &world.creatures[prisoner.0];
        assert_ne!(creature.condition, super::super::CreatureCondition::Dead);
        assert_eq!(creature.health.map(|health| health.current), Some(45));
    }

    /// Перепроверка доставки: тюрьму закрыли, пока рабочий нёс врага —
    /// задача прервана, враг отпущен и остался без сознания.
    #[test]
    fn capture_delivery_aborts_when_prison_closed() {
        let (kwd, mut world) = fixture();
        let worker = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        knock_out(&mut world, enemy);
        let mut rng = JavaRandom::new(7);
        world.assign_diggers(&kwd, vec![(worker, super::super::dig_work::WorkRequest::Enter)], 0.0, &mut rng);
        world.creatures[worker.0].pose.position = [8.0, 6.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[enemy.0].hauled_by, Some(worker));
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        world.set_prison_open(room_index, false);
        world.creatures[worker.0].pose.position = [2.0, 2.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[worker.0].haul_work.is_none());
        assert_eq!(world.creatures[enemy.0].hauled_by, None);
        assert!(!world.creatures[enemy.0].imprisoned);
        assert_eq!(
            world.creatures[enemy.0].condition,
            super::super::CreatureCondition::Unconscious
        );
        assert_eq!(world.prison_prisoner_count(room_index), 0);
    }

    #[test]
    fn rescue_wakes_worker_on_the_spot() {
        let (kwd, mut world) = fixture();
        let worker = WorldCreatureId(0);
        let own_worker = world
            .spawn_creature(&kwd, 1, OWNER, [9.0, 6.0], 1, crate::world::SpawnKind::Place)
            .expect("spawn own worker");
        knock_out(&mut world, own_worker);
        let mut rng = JavaRandom::new(7);
        world.assign_diggers(&kwd, vec![(worker, super::super::dig_work::WorkRequest::Enter)], 0.0, &mut rng);
        // Рабочий у своего: тот просыпается на месте.
        world.creatures[worker.0].pose.position = [9.0, 6.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        assert_eq!(
            world.creatures[own_worker.0].condition,
            super::super::CreatureCondition::Mobile
        );
        assert!(world.creatures[worker.0].haul_work.is_none());
    }

    #[test]
    fn prison_door_bar_click_toggles_open() {
        let (kwd, mut world) = fixture();
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        let (door_bar, tile) = world
            .objects()
            .find_map(|(id, object)| {
                let tile = position_tile([object.position[0], object.position[2]])?;
                (object.object_id == super::super::OBJECT_PRISON_DOORBAR_ID)
                    .then_some((id, tile))
            })
            .expect("prison door bar");
        assert!(world.prison_open(room_index));
        assert!(!world.prison_is_full(room_index));
        // Чужой клик по засову тюрьму не переключает.
        assert!(world.take_hand_object_at_for_player(&kwd, tile, ENEMY).is_none());
        assert!(world.prison_open(room_index));
        // Свой клик: предмет не поднят, тюрьма закрыта и полна.
        assert!(world.take_hand_object_at_for_player(&kwd, tile, OWNER).is_none());
        assert!(world.object(door_bar).is_some());
        assert!(!world.prison_open(room_index));
        assert!(world.prison_is_full(room_index));
        // Второй клик открывает обратно.
        assert!(world.take_hand_object_at_for_player(&kwd, tile, OWNER).is_none());
        assert!(world.prison_open(room_index));
        assert!(!world.prison_is_full(room_index));
    }
}

/// Хранилище пленников одной тюрьмы (`RoomPrisonerControl`).
#[derive(Debug, Clone)]
pub struct PrisonStorage {
    /// `(пленник, тайл хранения)` по порядку вселения.
    pub prisoners: Vec<(WorldCreatureId, Point)>,
    /// `PrisonStatus.open`: новая тюрьма открыта.
    pub open: bool,
    /// Пленники, вселённые с прошлого такта `PrisonOvercrowdingSystem`:
    /// каждый по одному разу бросает на побег в ближайшем такте системы
    /// с итоговым числом лишних (как `getAddedEntities` в Java), а не в
    /// момент вселения.
    pub pending_overcrowding: Vec<WorldCreatureId>,
}

impl Default for PrisonStorage {
    fn default() -> Self {
        Self { prisoners: Vec::new(), open: true, pending_overcrowding: Vec::new() }
    }
}

fn manhattan(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

impl World {
    /// Комната названа «Prison» (как в `drop_room_effect`).
    pub(super) fn is_prison_room(kwd: &KwdFile, room: &super::RoomInstance) -> bool {
        kwd.rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .is_some_and(|definition| definition.name.eq_ignore_ascii_case("Prison"))
    }

    /// `PrisonStatus.open` комнаты (нет записи — открыта, как при
    /// постройке в оригинале).
    pub fn prison_open(&self, room_index: u32) -> bool {
        self.prisons.get(&room_index).is_none_or(|storage| storage.open)
    }

    /// `PrisonController.setOpen`.
    pub fn set_prison_open(&mut self, room_index: u32, open: bool) {
        self.prisons.entry(room_index).or_default().open = open;
    }

    /// Порт `PrisonController.switchFurniture`: клик по засову двери
    /// тюрьмы (`OBJECT_PRISON_DOORBAR_ID`) открывает/закрывает её.
    /// В Java `setOpen` только ставит `PrisonStatus`, событий нет;
    /// владельца комнаты в `switchRoomFurniture` проверяет вызывающий.
    pub(super) fn switch_prison_furniture(&mut self, object: WorldObjectId) -> bool {
        let Some(object_data) = self.object(object) else {
            return false;
        };
        if object_data.object_id != super::OBJECT_PRISON_DOORBAR_ID {
            return false;
        }
        let position = object_data.position;
        let Some(tile) = position_tile([position[0], position[2]]) else {
            return false;
        };
        let Some(room_index) = self.tile(tile.0, tile.1).and_then(|t| t.room_id) else {
            return false;
        };
        let Some(room) = self.rooms.get(room_index as usize) else {
            return false;
        };
        if room.room_id != PRISON_ROOM_ID || room.destroyed {
            return false;
        }
        let open = !self.prison_open(room_index);
        self.set_prison_open(room_index, open);
        true
    }

    /// У комнаты есть хранилище пленников (`PrisonController`).
    pub fn has_prison_storage(&self, room_index: u32) -> bool {
        self.prisons.contains_key(&room_index)
    }

    /// `RoomPrisonerControl.getMaxCapacity`: внутренние тайлы плюс один.
    pub fn prison_capacity(&self, room_index: u32) -> i32 {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return 0;
        };
        let inside = room.inside_coordinates().len() as i32;
        if inside > 0 { inside + 1 } else { 0 }
    }

    pub fn prison_prisoner_count(&self, room_index: u32) -> i32 {
        // Мёртвые (без здоровья) и удалённые место не занимают, даже если
        // запись хранилища по какой-то причине ещё не снята.
        self.prisons
            .get(&room_index)
            .map_or(0, |storage| {
                storage
                    .prisoners
                    .iter()
                    .filter(|(id, _)| {
                        self.creatures
                            .get(id.0)
                            .is_some_and(|creature| !creature.removed && creature.health.is_some())
                    })
                    .count() as i32
            })
    }

    /// `isFullCapacity`: закрытая тюрьма полна всегда.
    pub(super) fn prison_is_full(&self, room_index: u32) -> bool {
        !self.prison_open(room_index)
            || self.prison_prisoner_count(room_index) >= self.prison_capacity(room_index)
    }

    /// Есть ли у хранителя хоть одна тюрьма с местом (`isPrisonCapacityFull` наоборот).
    pub(super) fn any_prison_has_room(&self, kwd: &KwdFile, owner: u8) -> bool {
        self.rooms.iter().enumerate().any(|(index, room)| {
            room.owner_id == owner
                && !room.destroyed
                && Self::is_prison_room(kwd, room)
                && !self.prison_is_full(index as u32)
        })
    }

    /// Место для пленника (`assignClosestRoomTask` для `PRISONER`):
    /// ближайшая тюрьма с местом, случайный свободный внутренний
    /// тайл, достижимый для рабочего; одна попытка на комнату.
    pub(super) fn prison_spot(
        &self,
        kwd: &KwdFile,
        worker: WorldCreatureId,
        owner: u8,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(worker)?;
        let start = position_tile(creature.pose.position)?;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.owner_id != owner
                || room.destroyed
                || !Self::is_prison_room(kwd, room)
                || self.prison_is_full(index as u32)
            {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for index in rooms.into_values() {
            let room = &self.rooms[index as usize];
            let occupied: Vec<Point> = self
                .prisons
                .get(&index)
                .map(|storage| storage.prisoners.iter().map(|(_, tile)| *tile).collect())
                .unwrap_or_default();
            let spots: Vec<Point> = room
                .inside_coordinates()
                .into_iter()
                .filter(|tile| {
                    !occupied.contains(tile) && room_accessible(self, kwd, None, *tile, index)
                })
                .collect();
            if spots.is_empty() {
                continue;
            }
            // Utils.getRandomItem(List) не расходует бросок при одном варианте.
            let chosen = match spots.as_slice() {
                [only] => *only,
                _ => spots[rng.next_int(spots.len() as u32) as usize],
            };
            if pathfinder.is_reachable(start, chosen) {
                return Some((index, chosen));
            }
        }
        None
    }

    /// Вселение пленника (`addItem`): владелец не меняется, контроль —
    /// владелец тюрьмы, существо на тайле хранения. Бросок переполнения
    /// здесь не делается — его отложенно выполняет
    /// `tick_prison_overcrowding` (L3, как отдельный такт в Java).
    /// Это путь сброшенного рукой пленника: конверсии здоровья из
    /// бессознательного состояния, как в `CreatureController.imprison`,
    /// здесь нет.
    pub(super) fn store_prisoner(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        prisoner: WorldCreatureId,
        spot: Point,
    ) {
        self.store_prisoner_inner(kwd, room_index, prisoner, spot, false);
    }

    /// Вселение захваченного рабочим врага (`CreatureController.imprison`
    /// из `CarryEnemyCreatureToPrison.executeTask`): здоровье
    /// бессознательного — оставшееся время умирания в тактах плюс десятая
    /// часть максимального, обрезанное в `[1, max]`; бессознательность
    /// снята, состояние — мобильное (в порту пленник).
    pub(super) fn store_prisoner_worker_capture(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        prisoner: WorldCreatureId,
        spot: Point,
    ) {
        self.store_prisoner_inner(kwd, room_index, prisoner, spot, true);
    }

    fn store_prisoner_inner(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        prisoner: WorldCreatureId,
        spot: Point,
        worker_capture: bool,
    ) {
        let owner = self.rooms[room_index as usize].owner_id;
        // Конверсия `imprison`: только для захвата рабочим и только при
        // имеющемся здоровье (Java выходит без здоровья молча).
        let converted_health = if worker_capture {
            let creature = &self.creatures[prisoner.0];
            creature.health.map(|health| {
                let health_left = match creature.unconscious_since {
                    Some(since) => {
                        let duration =
                            misc_value(kwd, MiscType::CreatureDyingStateDurationSeconds);
                        let time_left = duration - (self.game_time - since);
                        (time_left * f64::from(i32::from(self.logic_ticks_per_second()))) as i32
                    }
                    None => health.current,
                };
                crate::movement::Health {
                    current: (health_left + health.maximum / 10).clamp(1, health.maximum.max(1)),
                    maximum: health.maximum,
                }
            })
        } else {
            None
        };
        {
            let creature = &mut self.creatures[prisoner.0];
            if worker_capture {
                if let Some(health) = converted_health {
                    creature.health = Some(health);
                }
                creature.unconscious_since = None;
                creature.condition = super::CreatureCondition::Mobile;
            }
            creature.imprisoned = true;
            creature.imprisoned_health_check = Some(self.game_time);
            creature.control_id = owner;
            // RoomPrisonerControl.addItem запоминает слот, не меняя Position.
            // При доставке сохраняется последняя позиция от HaulingSystem.
            if !worker_capture {
                creature.pose.position = [f32::from(spot.0), f32::from(spot.1)];
            }
            creature.hauled_by = None;
            creature.stop_navigation();
        }
        let storage = self.prisons.entry(room_index).or_default();
        if !storage.prisoners.iter().any(|(id, _)| *id == prisoner) {
            storage.prisoners.push((prisoner, spot));
            storage.pending_overcrowding.push(prisoner);
        }
    }

    /// `RoomPrisonerControl.releasePrisoners`: все пленники свободны,
    /// контроль возвращается своему владельцу, состояние — IDLE.
    pub(super) fn release_prisoners(&mut self, room_index: u32) {
        let Some(storage) = self.prisons.get_mut(&room_index) else {
            return;
        };
        let prisoners = std::mem::take(&mut storage.prisoners);
        storage.pending_overcrowding.clear();
        for (prisoner, _) in prisoners {
            let Some(creature) = self.creatures.get_mut(prisoner.0) else {
                continue;
            };
            if creature.removed || !creature.imprisoned {
                continue;
            }
            creature.imprisoned = false;
            creature.control_id = creature.owner_id;
            // Java `new CreatureAi(gameTime, IDLE, ...)`: состояние сбрасывается
            // в IDLE, время состояния — текущее игровое.
            creature.ai_state = Some(crate::world::research_work::AiState::Idle);
            creature.state_started_at = self.game_time;
            creature.stop_navigation();
        }
    }

    /// Снятие пленника с хранения (`HealthSystem.processDeath` в Java
    /// удаляет `Stored` вместе с удалением сущности из комнаты):
    /// запись из списка пленников и отложенных бросков переполнения
    /// убирается во всех тюрьмах. Флаг `imprisoned` на трупе не трогаем.
    pub(super) fn remove_prisoner_storage(&mut self, prisoner: WorldCreatureId) {
        for storage in self.prisons.values_mut() {
            storage.prisoners.retain(|(id, _)| *id != prisoner);
            storage.pending_overcrowding.retain(|id| *id != prisoner);
        }
    }

    /// Порт `PrisonOvercrowdingSystem.processTick`: пленники, добавленные
    /// с прошлого такта, по одному бросают на побег с итоговым числом
    /// лишних на момент броска; успех освобождает всю тюрьму.
    pub(super) fn tick_prison_overcrowding(&mut self, kwd: &KwdFile) {
        let pct =
            misc_value(kwd, MiscType::OvercrowdingJailBreakPercentagePerExtraCreature) as i32;
        let room_indices: Vec<u32> = self.prisons.keys().copied().collect();
        for room_index in room_indices {
            let pending = self
                .prisons
                .get_mut(&room_index)
                .map_or_else(Vec::new, |storage| std::mem::take(&mut storage.pending_overcrowding));
            for prisoner in pending {
                let stored = self
                    .prisons
                    .get(&room_index)
                    .is_some_and(|storage| storage.prisoners.iter().any(|(id, _)| *id == prisoner));
                if !stored {
                    continue;
                }
                let extra =
                    self.prison_prisoner_count(room_index) - self.prison_capacity(room_index);
                if extra > 0 && (self.fast_math.next_int(100) as i32) < extra * pct {
                    self.release_prisoners(room_index);
                    break;
                }
            }
        }
    }

    /// Синхронизация хранилищ: пленники, брошенные рукой в тюрьму
    /// (`tortureOrImprisonment`), регистрируются на своём тайле;
    /// мёртвые/удалённые из хранилища убираются; затем — отложенный
    /// такт переполнения.
    pub(super) fn tick_prisons(&mut self, kwd: &KwdFile) {
        for storage in self.prisons.values_mut() {
            storage.prisoners.retain(|(id, _)| {
                self.creatures.get(id.0).is_some_and(|c| !c.removed && c.health.is_some())
            });
            storage.pending_overcrowding.retain(|id| {
                self.creatures
                    .get(id.0)
                    .is_some_and(|c| !c.removed && c.health.is_some())
            });
        }
        let dropped: Vec<(WorldCreatureId, u32, Point)> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| {
                !creature.removed
                    && creature.health.is_some()
                    && creature.imprisoned
                    && creature.hauled_by.is_none()
            })
            .filter_map(|(index, creature)| {
                let tile = position_tile(creature.pose.position)?;
                let room_index = self.tile(tile.0, tile.1)?.room_id?;
                let room = self.rooms.get(room_index as usize)?;
                (Self::is_prison_room(kwd, room) && !room.destroyed)
                    .then_some((WorldCreatureId(index), room_index, tile))
            })
            .collect();
        for (prisoner, room_index, tile) in dropped {
            let stored = self
                .prisons
                .get(&room_index)
                .is_some_and(|storage| storage.prisoners.iter().any(|(id, _)| *id == prisoner));
            if !stored {
                self.store_prisoner(kwd, room_index, prisoner, tile);
            }
        }
        self.tick_prison_overcrowding(kwd);
    }

    /// Снятие тюрьмы (`RoomPrisonerControl.destroy`/`captured` и
    /// `CasinoController.remove`-аналог для комнат): пленники на
    /// свободе, запись хранилища и дискотеки удаляются.
    pub(super) fn remove_prison(&mut self, room_index: u32) {
        self.release_prisoners(room_index);
        self.prisons.remove(&room_index);
    }

    /// Куда несут спасённого (`RescueCreatureTask.getLairLocation`):
    /// своя кровать, иначе ближайшая свободная клетка логова.
    pub(super) fn rescue_lair_spot(
        &self,
        kwd: &KwdFile,
        target: WorldCreatureId,
    ) -> Option<Point> {
        if let Some(tile) = self.lair_location(target) {
            return Some(tile);
        }
        let creature = &self.creatures[target.0];
        let owner = creature.owner_id;
        let from = position_tile(creature.pose.position)?;
        let mut best: Option<(u32, Point)> = None;
        for (index, room) in self.rooms.iter().enumerate() {
            if room.room_id != super::lair::LAIR_ROOM_ID
                || room.owner_id != owner
                || room.destroyed
            {
                continue;
            }
            for tile in self.lair_spots(kwd, index as u32) {
                let score = manhattan(from, tile);
                if best.is_none_or(|(best_score, _)| score < best_score) {
                    best = Some((score, tile));
                }
            }
        }
        best.map(|(_, tile)| tile)
    }
}
