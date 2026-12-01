use ok_assets::kwd::catalog2::Door;
use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{
    thing_creature_flag, thing_creature_flag2, CreatureThing, DeadBody, DoorThing, GoodCreature,
    KeeperCreature, Thing,
};
use ok_assets::kwd::variables::{CreatureStats, PlayerAlliance};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};
use ok_game::movement::{position_tile, RouteRequest};
use ok_game::world::{CreatureCondition, CreatureOrder, WorldCreatureId};
use ok_game::World;

fn setup() -> KwdFile {
    let base = CreatureThing {
        pos_y: 1,
        pos_z: 99, // The editor's z is ignored in the original.
        creature_id: 1,
        level: 2,
        initial_health: 80,
        gold_held: 75,
        flags: thing_creature_flag::WILL_FIGHT,
        trigger_id: 123,
        ..CreatureThing::default()
    };
    let mut kwd = KwdFile {
        map: Some(GameMap {
            width: 8,
            height: 3,
            tiles: (0..24)
                .map(|i| Tile {
                    terrain_id: match i {
                        13 => 3,
                        14 => 4,
                        8..=15 => 1,
                        _ => 2,
                    },
                    player_id: if i == 11 { 4 } else { 3 },
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
                .collect(),
        }),
        terrain_tiles: Some(
            [
                terrain_flag::OWNABLE,
                terrain_flag::SOLID,
                terrain_flag::WATER,
                terrain_flag::LAVA,
            ]
            .into_iter()
            .enumerate()
            .map(|(i, flags)| {
                let terrain_id = i as u8 + 1;
                (
                    terrain_id,
                    Terrain {
                        terrain_id,
                        flags,
                        ..Terrain::default()
                    },
                )
            })
            .collect(),
        ),
        doors: Some(
            [(
                1,
                Door {
                    health: 100,
                    ..Door::default()
                },
            )]
            .into(),
        ),
        creatures: Some(
            [(
                1,
                Creature {
                    creature_id: 1,
                    fight_style: 1,
                    attributes: CreatureAttributes {
                        hp: 100,
                        max_gold_held: 64,
                        research_per_second: 80,
                        speed: 1.0,
                        ..CreatureAttributes::default()
                    },
                    ..Creature::default()
                },
            )]
            .into(),
        ),
        things: Some(vec![
            Thing::KeeperCreature(KeeperCreature {
                base,
                player_id: 3,
                ..KeeperCreature::default()
            }),
            Thing::KeeperCreature(KeeperCreature {
                base,
                player_id: 7,
                ..KeeperCreature::default()
            }),
            Thing::NeutralCreature(CreatureThing {
                pos_x: 2,
                flags: thing_creature_flag::START_AS_DYING,
                ..base
            }),
            Thing::GoodCreature(GoodCreature {
                base: CreatureThing {
                    pos_x: 1,
                    flags: thing_creature_flag::START_AS_DYING,
                    ..base
                },
                flags2: thing_creature_flag2::DIES_INSTANTLY,
                ..GoodCreature::default()
            }),
            Thing::DeadBody(DeadBody {
                pos_x: 4,
                pos_y: 1,
                player_id: 4,
                creature_id: 1,
                ..DeadBody::default()
            }),
            Thing::Door(DoorThing {
                pos_x: 3,
                pos_y: 1,
                door_id: 1,
                player_id: 4,
                ..DoorThing::default()
            }),
        ]),
        ..KwdFile::default()
    };
    kwd.vars.creature_statistics.insert(
        2,
        [(1, 125), (6, 150), (17, 150)]
            .into_iter()
            .map(|(stat_id, value)| {
                (
                    stat_id,
                    CreatureStats {
                        stat_id,
                        level: 2,
                        value,
                    },
                )
            })
            .collect(),
    );
    kwd
}

fn keeper(world: &World) -> WorldCreatureId {
    world.creatures().find(|(_, c)| c.owner_id == 3).unwrap().0
}

#[test]
fn initializes_placed_mobility_and_stats_from_the_level() {
    let kwd = setup();
    let world = World::new(&kwd, &[1, 2, 3, 4]).unwrap();
    let creatures: Vec<_> = world.creatures().map(|(_, c)| c).collect();
    assert_eq!(
        creatures.iter().map(|c| c.owner_id).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert_eq!(creatures[0].condition, CreatureCondition::Dead);
    assert!(creatures[0].health.is_none());
    assert_eq!(creatures[1].condition, CreatureCondition::Unconscious);
    assert_eq!(creatures[1].health.unwrap().current, 20);
    assert!(creatures[1].peaceful);
    let c = creatures[2];
    assert_eq!(c.position(), [0.0, 1.0, 1.0]);
    assert_eq!(c.condition, CreatureCondition::Mobile);
    assert_eq!(c.health.unwrap().maximum, 125);
    assert_eq!(c.health.unwrap().current, 100);
    assert_eq!(c.gold, 72);
    assert_eq!(c.level, 2);
    assert_eq!(c.trigger_id, Some(123));
    assert_eq!(c.research_per_tick, 3);
    assert_eq!(c.base_speed(), 1.0);
    assert_eq!(creatures[3].condition, CreatureCondition::Dead);
}

#[test]
fn reaches_an_off_center_work_point_then_stops_before_enemy_door() {
    let kwd = setup();
    let mut world = World::new(&kwd, &[1, 2, 3, 4]).unwrap();
    let id = keeper(&world);
    assert_eq!(
        world.navigate_creature_to_work(&kwd, id, [1.0, 1.0], Some([1.25, 1.0]), None, 0.0),
        CreatureOrder::Moving
    );
    assert_eq!(
        world.creature(id).unwrap().navigation().unwrap().waypoints,
        [[0.0, 1.0], [1.25, 1.0]]
    );
    for _ in 0..180 {
        world.tick_creature_steering(&kwd, 1.0 / 60.0);
    }
    assert!(world.creature(id).unwrap().navigation().is_none());
    assert!((world.creature(id).unwrap().position()[0] - 1.25).abs() < 0.15);
    assert_eq!(
        world.navigate_creature_to_work(&kwd, id, [1.0, 1.0], Some([1.25, 1.0]), None, 3.0),
        CreatureOrder::AtWorkPosition
    );

    let request = RouteRequest {
        target: (4, 1),
        face: None,
        work_position: None,
    };
    assert_eq!(
        world.navigate_creature(&kwd, id, request, 3.0),
        CreatureOrder::Moving
    );
    let route = world.creature(id).unwrap().navigation().unwrap();
    assert_eq!(route.target, (2, 1));
    assert_eq!(route.face, Some((3, 1)));
    for _ in 0..180 {
        world.tick_creature_steering(&kwd, 1.0 / 60.0);
        assert!(world.creature(id).unwrap().position()[0] < 2.5);
    }
    let door = world.doors_at((3, 1)).next().unwrap().0;
    assert_eq!(
        world.navigate_creature(&kwd, id, request, 6.0),
        CreatureOrder::AttackDoor(door)
    );
    assert!(world.creature(id).unwrap().navigation().is_none());
}

#[test]
fn allied_door_is_not_broken_and_failed_task_waits_for_five_game_seconds() {
    let mut kwd = setup();
    kwd.vars.player_alliances.push(PlayerAlliance {
        player_id_one: 4,
        player_id_two: 3,
        unknown1: 0,
    });
    let mut world = World::new(&kwd, &[1, 2, 3, 4]).unwrap();
    let id = keeper(&world);
    let dest = [4.0, 1.0];
    assert_eq!(
        world.navigate_creature_to_work(&kwd, id, dest, None, None, 2.0),
        CreatureOrder::Unreachable
    );
    let door = world.doors_at((3, 1)).next().unwrap().0;
    assert!(world.remove_door(door));
    assert_eq!(
        world.navigate_creature_to_work(&kwd, id, dest, None, None, 6.999),
        CreatureOrder::WaitingForRetry
    );
    assert_eq!(
        world.navigate_creature_to_work(&kwd, id, [1.0, 1.0], None, None, 6.999),
        CreatureOrder::Moving
    );
    assert_eq!(
        world.navigate_creature_to_work(&kwd, id, dest, None, None, 7.0),
        CreatureOrder::Moving
    );
}

#[test]
fn converts_tile_coordinates_like_java_math_round() {
    assert_eq!(position_tile([1.5, -0.5]), Some((2, 0)));
    assert_eq!(position_tile([0.499_999_97, 1.49]), Some((0, 1)));
    assert_eq!(position_tile([-0.51, 3.0]), None);
}
