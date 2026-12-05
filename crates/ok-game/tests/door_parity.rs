//! Двери: `Health`, `Regeneration` из каталога, урон и разрушение
//! (`DoorsController.setBuilt`, `HealthSystem`, `DeathSystem`), плюс удар
//! существа по двери (`CreatureController.attackDoor`).

use std::time::Duration;

use ok_assets::kwd::catalog2::Door;
use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, DoorThing, KeeperCreature, Thing};
use ok_assets::kwd::variables::{MiscType, MiscVariable};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::movement::RouteRequest;
use ok_game::world::{CreatureOrder, WorldDoorId};
use ok_game::World;

const IS_BARRICADE: u32 = 0x0040;

fn base_kwd(width: u32, height: u32) -> KwdFile {
    KwdFile {
        level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
        map: Some(GameMap {
            width,
            height,
            tiles: (0..width * height)
                .map(|i| Tile {
                    terrain_id: 1,
                    player_id: if i % width == 1 { 4 } else { 3 },
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
                .collect(),
        }),
        terrain_tiles: Some(
            [(1, terrain_flag::OWNABLE)]
                .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
                .into(),
        ),
        ..KwdFile::default()
    }
}

fn door_definition(health: u16, health_gain: u16) -> Door {
    Door {
        health,
        health_gain,
        flags: IS_BARRICADE,
        ..Door::default()
    }
}

/// `DEAD_BODY_DIES_AFTER_SECONDS` как в боевом наборе: разрушенная дверь
/// остаётся до конца прогона, чтобы её состояние можно было проверить.
fn keep_destroyed(kwd: &mut KwdFile) {
    let variable_id = MiscType::DeadBodyDiesAfterSeconds.value();
    kwd.vars
        .variables
        .insert(variable_id, MiscVariable { variable_id, value: 100_000.0, ..MiscVariable::default() });
}

fn advance(world: &mut World, kwd: &KwdFile, seconds: f64) {
    let mut simulation = LevelSimulation::new(world, 0);
    simulation.advance_to(world, kwd, Duration::from_nanos((seconds * 1e9) as u64), |_, _| {});
}

fn own_door() -> (KwdFile, World, WorldDoorId) {
    let mut kwd = base_kwd(4, 1);
    keep_destroyed(&mut kwd);
    kwd.doors = Some([(1, door_definition(100, 5))].into());
    // Тайл (1, 0) принадлежит владельцу двери (4).
    kwd.map.as_mut().unwrap().tiles[1].player_id = 4;
    kwd.things = Some(vec![Thing::Door(DoorThing {
        pos_x: 1,
        pos_y: 0,
        door_id: 1,
        player_id: 4,
        ..DoorThing::default()
    })]);
    let world = World::new(&kwd, &[1, 2, 3, 4]).unwrap();
    let door = world.doors_at((1, 0)).next().unwrap().0;
    (kwd, world, door)
}

#[test]
fn built_door_has_catalog_health_and_regenerates_once_per_second_on_own_land() {
    let (kwd, mut world, door) = own_door();
    assert_eq!(world.door(door).unwrap().health.unwrap().maximum, 100);
    assert_eq!(world.door(door).unwrap().health_gain, 5);

    assert!(world.damage_door(door, 40));
    advance(&mut world, &kwd, 1.2);
    // 100 - 40, затем +5 ровно раз в секунду.
    assert_eq!(world.door(door).unwrap().health.unwrap().current, 65);
}

#[test]
fn door_does_not_regenerate_on_foreign_land_the_timer_resets() {
    let (kwd, mut world, door) = own_door();
    world.tile_mut(1, 0).unwrap().owner_id = 3;
    assert!(world.damage_door(door, 40));
    advance(&mut world, &kwd, 1.2);
    assert_eq!(world.door(door).unwrap().health.unwrap().current, 60);
}

#[test]
fn blueprint_has_no_health_until_built() {
    let mut kwd = base_kwd(4, 1);
    kwd.doors = Some([(1, door_definition(100, 5))].into());
    kwd.map.as_mut().unwrap().tiles[1].player_id = 4;
    kwd.things = Some(vec![Thing::Door(DoorThing {
        pos_x: 1,
        pos_y: 0,
        door_id: 1,
        player_id: 4,
        flag: 2,
        ..DoorThing::default()
    })]);
    let mut world = World::new(&kwd, &[1, 2, 3, 4]).unwrap();
    let door = world.doors_at((1, 0)).next().unwrap().0;
    assert!(world.door(door).unwrap().health.is_none());
    assert_eq!(world.blocking_door((1, 0), 3), None);
    assert!(world.build_door(door));
    assert_eq!(world.door(door).unwrap().health.unwrap().current, 100);
    assert_eq!(world.door(door).unwrap().health.unwrap().maximum, 100);
}

#[test]
fn damage_to_zero_stops_blocking_and_waits_for_death_system() {
    let (kwd, mut world, door) = own_door();
    assert_eq!(world.blocking_door((1, 0), 3), Some(door));
    assert!(world.damage_door(door, 1000));
    advance(&mut world, &kwd, 0.05);
    assert_eq!(world.door(door).unwrap().health.unwrap().current, 0);
    // Разрушенная дверь не блокирует путь, но ещё ждёт удаления.
    assert_eq!(world.blocking_door((1, 0), 3), None);
    assert!(world.door(door).is_some());
}

fn creature_door_setup() -> (KwdFile, World, WorldDoorId) {
    let mut kwd = base_kwd(3, 1);
    keep_destroyed(&mut kwd);
    kwd.doors = Some([(1, door_definition(100, 0))].into());
    kwd.map.as_mut().unwrap().tiles[1].player_id = 4;
    kwd.creatures = Some(
        [(
            1,
            Creature {
                creature_id: 1,
                fight_style: 1,
                melee_damage: 10,
                melee_range: 1.0,
                melee_recharge: 1.0,
                attributes: CreatureAttributes { hp: 100, speed: 1.0, ..CreatureAttributes::default() },
                ..Creature::default()
            },
        )]
        .into(),
    );
    kwd.things = Some(vec![
        Thing::KeeperCreature(KeeperCreature {
            player_id: 3,
            base: CreatureThing {
                pos_x: 0,
                pos_y: 0,
                creature_id: 1,
                level: 1,
                initial_health: 100,
                flags: thing_creature_flag::WILL_FIGHT,
                ..CreatureThing::default()
            },
            ..KeeperCreature::default()
        }),
        Thing::Door(DoorThing {
            pos_x: 1,
            pos_y: 0,
            door_id: 1,
            player_id: 4,
            ..DoorThing::default()
        }),
    ]);
    let mut world = World::new(&kwd, &[1, 2, 3, 4]).unwrap();
    let door = world.doors_at((1, 0)).next().unwrap().0;
    // Проход до цели лежит через дверь.
    let creature = world.creatures().find(|(_, c)| c.owner_id == 3).unwrap().0;
    let request = RouteRequest { target: (2, 0), face: None, work_position: None };
    assert_eq!(world.navigate_creature(&kwd, creature, request, 0.0), CreatureOrder::AttackDoor(door));
    (kwd, world, door)
}

#[test]
fn creature_melee_hit_lowers_door_health() {
    let (kwd, mut world, door) = creature_door_setup();
    let creature = world.creatures().find(|(_, c)| c.owner_id == 3).unwrap().0;
    let damage = world.creature(creature).unwrap().melee().damage;
    assert!(damage > 0);
    // Удар ещё не применён: урон копится в `Damage`, как в Java.
    assert_eq!(world.door(door).unwrap().health.unwrap().current, 100);
    advance(&mut world, &kwd, 0.05);
    assert_eq!(world.door(door).unwrap().health.unwrap().current, 100 - damage);
}
