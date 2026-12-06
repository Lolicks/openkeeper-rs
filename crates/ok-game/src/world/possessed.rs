//! Порт `PossessedMovementSystem` и компонента `PossessedMovement`
//! (`toniarts.openkeeper.game.logic`, `game.component`).
//!
//! Вселённое существо рулится не `MovementSystem`, а намерением хранителя:
//! каждый кадр приходят направление, поворот и скорость. Система двигает
//! существо на `direction * speed * tpf` и не даёт войти в непроходимый
//! тайл: если впереди скала, запертая или чужая дверь, существо
//! останавливается за `TILE_WIDTH / 6` до грани тайла (в центре своего).
//! Оси двигаются отдельно, поэтому вдоль препятствия существо скользит.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::KwdFile;

use super::{CreatureAgent, World, WorldCreatureId};
use crate::movement::PlanePoint;
use crate::navigation::get_cost;

/// `WorldUtils.TILE_WIDTH`.
pub const TILE_WIDTH: f32 = 1.0;
/// `PossessedMovementSystem.WALL_APPROACH_GAP`: на сколько существо
/// останавливается раньше грани непроходимого тайла.
pub const WALL_APPROACH_GAP: f32 = TILE_WIDTH / 6.0;

/// Порт компонента `PossessedMovement`: намерение движения вселённого
/// существа, как его задаёт хранитель.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PossessedMovement {
    /// Нормализованное направление на плоскости карты (x, z); ноль — стоять.
    pub direction: PlanePoint,
    pub rotation: f32,
    /// Мировых единиц в секунду.
    pub speed: f32,
}

impl PossessedMovement {
    pub fn new(direction: PlanePoint, rotation: f32, speed: f32) -> Self {
        Self {
            direction,
            rotation,
            speed,
        }
    }
}

impl World {
    /// Порт `CreatureController.setPossessedMovement`: установить намерение
    /// движения. Как `startPossession`, вселение снимает старый маршрут —
    /// `MovementSystem` вселённым существом не управляет (N1).
    pub fn set_possessed_movement(
        &mut self,
        id: WorldCreatureId,
        direction: PlanePoint,
        rotation: f32,
        speed: f32,
    ) -> bool {
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        creature.stop_navigation();
        creature.possessed_movement = Some(PossessedMovement::new(direction, rotation, speed));
        true
    }

    /// `CreatureController.endPossession` / `setPossessedMovement`: снять
    /// намерение движения. `false` — существа нет или вселения не было.
    pub fn clear_possessed_movement(&mut self, id: WorldCreatureId) -> bool {
        self.creatures
            .get_mut(id.0)
            .is_some_and(|creature| creature.possessed_movement.take().is_some())
    }

    /// Текущее намерение движения вселённого существа.
    pub fn possessed_movement(&self, id: WorldCreatureId) -> Option<PossessedMovement> {
        self.creatures
            .get(id.0)
            .and_then(|creature| creature.possessed_movement)
    }

    /// `Party` component для правил партии (N14): `party_id` = `None` —
    /// вне партии; `is_leader` учитывается только внутри партии.
    pub fn set_creature_party(
        &mut self,
        id: WorldCreatureId,
        party_id: Option<u32>,
        is_leader: bool,
    ) -> bool {
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        creature.party_id = party_id;
        creature.is_leader = is_leader && party_id.is_some();
        true
    }

    /// Порт `PossessedMovementSystem.processTick`.
    ///
    /// TODO(N1): `LevelSimulation::step` должен вызывать
    /// `world.tick_possessed(kwd, tpf);` в фазе `Steering` сразу после
    /// `world.tick_creature_steering(kwd, tpf);` — в Java `MovementSystem` и
    /// `PossessedMovementSystem` идут подряд в одном `GameLogicManager` с
    /// частотой 60 Гц.
    pub fn tick_possessed(&mut self, kwd: &KwdFile, tpf: f32) {
        for index in 0..self.creatures.len() {
            let Some(movement) = self.creatures[index].possessed_movement else {
                continue;
            };
            // Java удаляет сущность из `EntitySet` при смерти.
            if self.creatures[index].removed {
                continue;
            }
            let agent = self.creature_agent(kwd, &self.creatures[index]);
            let mut position = self.creatures[index].pose.position;
            if movement.direction != [0.0, 0.0] {
                let x = position[0] + movement.direction[0] * movement.speed * tpf;
                let z = position[1] + movement.direction[1] * movement.speed * tpf;
                // `newPosition.x` ограничивается первым, второй вызов видит
                // уже ограниченный x — так существо скользит вдоль стены.
                position[0] = limit_approach(self, kwd, &agent, position[0], position[1], x, true);
                position[1] = limit_approach(self, kwd, &agent, position[0], position[1], z, false);
            }
            if position != self.creatures[index].pose.position
                || movement.rotation != self.creatures[index].pose.rotation
            {
                let creature = &mut self.creatures[index];
                creature.pose.position = position;
                creature.pose.rotation = movement.rotation;
            }
        }
    }
}

/// `Math.round` одного `f32`, как `WorldUtils.vectorToPoint`.
fn tile_coord(value: f32) -> i32 {
    (f64::from(value) + 0.5).floor() as i32
}

/// `PossessedMovementSystem.limitApproach`: ограничить движение по одной оси.
///
/// Если тайл впереди непроходим по тем же правилам, что и при поиске пути
/// (`getCost`: твёрдый тайл, двери, вода/лава), возвращается значение,
/// при котором существо останавливается `WALL_APPROACH_GAP` раньше грани
/// тайла. Иначе возвращается `to_value` без изменений.
fn limit_approach(
    world: &World,
    kwd: &KwdFile,
    agent: &CreatureAgent,
    from_x: f32,
    from_z: f32,
    to_value: f32,
    is_x: bool,
) -> f32 {
    let from_value = if is_x { from_x } else { from_z };
    if to_value == from_value {
        return to_value;
    }

    let from_point = (tile_coord(from_x), tile_coord(from_z));
    let direction: i32 = if to_value > from_value { 1 } else { -1 };
    let ahead_point = if is_x {
        (from_point.0 + direction, from_point.1)
    } else {
        (from_point.0, from_point.1 + direction)
    };
    // Порт `IMapController.getMapData().getTile(Point)`: вне карты — `None`.
    let from_tile = u16::try_from(from_point.0)
        .ok()
        .zip(u16::try_from(from_point.1).ok());
    let ahead_tile = u16::try_from(ahead_point.0)
        .ok()
        .zip(u16::try_from(ahead_point.1).ok());
    let blocked = ahead_tile
        .is_none_or(|ahead| get_cost(world, kwd, agent, from_tile, ahead, true).is_none());
    if !blocked {
        return to_value;
    }

    let from_tile_coord = if is_x { from_point.0 } else { from_point.1 };
    let direction = direction as f32;
    let wall_face =
        from_tile_coord as f32 * TILE_WIDTH + direction * (TILE_WIDTH / 2.0);
    let limit = wall_face - direction * WALL_APPROACH_GAP;
    if direction > 0.0 {
        to_value.min(limit)
    } else {
        to_value.max(limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog2::Door;
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{DoorThing, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};

    use crate::navigation::{NavigationAgent, PathFinder};

    const OWNER: u8 = 3;
    const ENEMY: u8 = 4;
    const LAND: u8 = 1;
    const ROCK: u8 = 2;

    /// Ровная карта; `rock` — непроходимые тайлы.
    fn flat_world(width: u16, height: u16, rock: &[(u16, u16)]) -> (KwdFile, World) {
        let tiles = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| Tile {
                    terrain_id: if rock.contains(&(x, y)) { ROCK } else { LAND },
                    player_id: OWNER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            })
            .collect();
        let terrains = [
            (
                LAND,
                Terrain {
                    terrain_id: LAND,
                    flags: terrain_flag::OWNABLE,
                    ..Terrain::default()
                },
            ),
            (
                ROCK,
                Terrain {
                    terrain_id: ROCK,
                    flags: terrain_flag::SOLID,
                    ..Terrain::default()
                },
            ),
        ]
        .into_iter()
        .collect();
        let kwd = KwdFile {
            map: Some(GameMap {
                width: u32::from(width),
                height: u32::from(height),
                tiles,
            }),
            terrain_tiles: Some(terrains),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    /// N1: `direction * speed * tpf`; поворот берётся из компонента.
    #[test]
    fn possessed_moves_direction_times_speed_and_rotation() {
        let (kwd, mut world) = flat_world(4, 3, &[]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.5, 2.0));

        world.tick_possessed(&kwd, 0.25);

        let creature = world.creature(id).expect("creature");
        assert!((creature.pose.position[0] - 1.5).abs() < 1e-6);
        assert_eq!(creature.pose.position[1], 1.0);
        assert_eq!(creature.pose.rotation, 0.5);
    }

    /// N1: `limitApproach` не пускает в скалу и останавливает за
    /// `TILE_WIDTH / 6` до её грани, а не вплотную.
    #[test]
    fn possessed_stops_short_of_wall() {
        let (kwd, mut world) = flat_world(4, 3, &[(2, 1)]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.0, 10.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        let expected = 1.5 - WALL_APPROACH_GAP;
        assert!(
            (creature.pose.position[0] - expected).abs() < 1e-6,
            "x={}",
            creature.pose.position[0]
        );
        assert_eq!(creature.pose.position[1], 1.0);
    }

    /// N1: при диагональном движении заблокированная ось ограничивается,
    /// а вторая продолжает движение — существо скользит вдоль стены.
    #[test]
    fn possessed_slides_along_wall() {
        let (kwd, mut world) = flat_world(4, 4, &[(2, 1)]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 1.0], 0.0, 2.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        let expected_x = 1.5 - WALL_APPROACH_GAP;
        assert!(
            (creature.pose.position[0] - expected_x).abs() < 1e-6,
            "x={}",
            creature.pose.position[0]
        );
        assert!(
            (creature.pose.position[1] - 2.0).abs() < 1e-6,
            "z={}",
            creature.pose.position[1]
        );
    }

    /// Запертая чужая дверь впереди тоже непроходима для обычного существа.
    #[test]
    fn possessed_stops_short_of_blocking_door() {
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 4,
                height: 1,
                tiles: (0..4)
                    .map(|x| Tile {
                        terrain_id: LAND,
                        // Дверь стоит на своей земле, но принадлежит врагу.
                        player_id: if x == 2 { ENEMY } else { OWNER },
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    LAND,
                    Terrain {
                        terrain_id: LAND,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            doors: Some(
                [(
                    1,
                    Door {
                        // IS_BARRICADE: стены не нужны.
                        flags: 0x0040,
                        health: 100,
                        ..Door::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::Door(DoorThing {
                pos_x: 2,
                pos_y: 0,
                door_id: 1,
                player_id: ENEMY,
                flag: 1, // LOCKED
                ..DoorThing::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        let id = world.push_test_creature([1.0, 0.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.0, 10.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        let expected = 1.5 - WALL_APPROACH_GAP;
        assert!(
            (creature.pose.position[0] - expected).abs() < 1e-6,
            "x={}",
            creature.pose.position[0]
        );
    }

    /// Нулевое направление не двигает существо, но обновляет поворот.
    #[test]
    fn possessed_zero_direction_only_rotates() {
        let (kwd, mut world) = flat_world(3, 3, &[]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [0.0, 0.0], 1.25, 4.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        assert_eq!(creature.pose.position, [1.0, 1.0]);
        assert_eq!(creature.pose.rotation, 1.25);
    }

    /// `clear_possessed_movement` снимает компонент, движение прекращается.
    #[test]
    fn clear_possessed_movement_stops_steering() {
        let (kwd, mut world) = flat_world(4, 3, &[]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.0, 2.0));
        assert!(world.possessed_movement(id).is_some());
        assert!(world.clear_possessed_movement(id));
        assert!(world.possessed_movement(id).is_none());
        assert!(!world.clear_possessed_movement(id));

        world.tick_possessed(&kwd, 0.5);

        assert_eq!(
            world.creature(id).expect("creature").pose.position,
            [1.0, 1.0]
        );
    }

    /// N14: ведомый в партии не ломает вражескую дверь — ни в стоимости
    /// пути, ни напрямую; лидер ломает.
    #[test]
    fn party_follower_cannot_break_door_but_leader_can() {
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 5,
                height: 1,
                tiles: (0..5)
                    .map(|x| Tile {
                        terrain_id: LAND,
                        player_id: if x == 2 { ENEMY } else { OWNER },
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    LAND,
                    Terrain {
                        terrain_id: LAND,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            doors: Some(
                [(
                    1,
                    Door {
                        flags: 0x0040,
                        health: 100,
                        ..Door::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::Door(DoorThing {
                pos_x: 2,
                pos_y: 0,
                door_id: 1,
                player_id: ENEMY,
                flag: 1,
                ..DoorThing::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        let id = world.push_test_creature([0.0, 0.0], OWNER, false, false);
        world.creatures[id.0].fighter = true;
        let door = world.doors_at((2, 0)).next().expect("door").0;

        // Вне партии существо ломает вражескую дверь.
        let solo = world.creature_agent(&kwd, world.creature(id).expect("creature"));
        assert!(solo.can_break_door(&world, door));

        // Ведомый — нет, и путь через дверь недостижим.
        assert!(world.set_creature_party(id, Some(7), false));
        let follower = world.creature_agent(&kwd, world.creature(id).expect("creature"));
        assert!(follower.is_party_follower());
        assert!(!follower.can_break_door(&world, door));
        assert!(PathFinder::new(&world, &kwd, follower)
            .find_path((0, 0), (4, 0))
            .is_none());

        // Лидер ломает дверь и проходит.
        assert!(world.set_creature_party(id, Some(7), true));
        let leader = world.creature_agent(&kwd, world.creature(id).expect("creature"));
        assert!(!leader.is_party_follower());
        assert!(leader.can_break_door(&world, door));
        assert!(PathFinder::new(&world, &kwd, leader)
            .find_path((0, 0), (4, 0))
            .is_some());
    }
}
