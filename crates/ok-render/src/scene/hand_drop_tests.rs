use super::*;
use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
use ok_assets::kwd::terrain::Terrain;
use ok_assets::kwd::things::{CreatureThing, KeeperCreature};
use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};
use ok_game::world::{GameEventType, World};
use std::collections::BTreeMap;

fn fixture(wall: bool) -> (KwdFile, World, Hand, WorldCreatureId) {
    let kwd = KwdFile {
        map: Some(GameMap {
            width: 4,
            height: 4,
            tiles: (0..16)
                .map(|i| Tile {
                    terrain_id: if i == 5 && wall { 2 } else { 1 },
                    player_id: LOCAL_PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
                .collect(),
        }),
        terrain_tiles: Some(BTreeMap::from([
            (
                1,
                Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    ..Terrain::default()
                },
            ),
            (
                2,
                Terrain {
                    terrain_id: 2,
                    flags: terrain_flag::SOLID,
                    ..Terrain::default()
                },
            ),
        ])),
        creatures: Some(BTreeMap::from([(
            1,
            Creature {
                creature_id: 1,
                flags: creature_flag::CAN_BE_PICKED_UP,
                attributes: CreatureAttributes {
                    hp: 100,
                    ..CreatureAttributes::default()
                },
                ..Creature::default()
            },
        )])),
        things: Some(vec![Thing::KeeperCreature(KeeperCreature {
            player_id: LOCAL_PLAYER,
            base: CreatureThing {
                creature_id: 1,
                initial_health: 100,
                level: 1,
                ..CreatureThing::default()
            },
            ..KeeperCreature::default()
        })]),
        ..KwdFile::default()
    };
    let mut world = World::new(&kwd, &[LOCAL_PLAYER]).unwrap();
    let creature = world.take_hand_creature_at((0, 0), LOCAL_PLAYER).unwrap();
    let mut object = world.hand_gold_object(11, 100);
    object.object_id = 50;
    object.loose_gold = None;
    object.loose_gold_max = None;
    let mut hand = Hand::default();
    assert!(hand.push(HandItem::Object(object), 2));
    assert!(hand.push(HandItem::Creature(creature), 2));
    world.take_game_events();
    (kwd, world, hand, creature)
}

fn pick(world: &World, origin: [f32; 3], direction: [f32; 3]) -> Option<tile_picker::Pick> {
    tile_picker::pick(origin, direction, |p| world.is_block(p))
}

#[test]
fn hand_drop_real_picker_preserves_two_distinct_points_on_one_tile() {
    let (kwd, mut world, mut hand, creature) = fixture(false);
    let creature_hit = pick(&world, [1.125, 3.0, 1.25], [0.25, -2.0, -0.125]).unwrap();
    let object_hit = pick(&world, [1.375, 3.0, 0.75], [-0.25, -2.0, 0.125]).unwrap();
    assert_eq!(creature_hit.tile, (1, 1));
    assert_eq!(object_hit.tile, (1, 1));
    assert_eq!(creature_hit.position, [1.375, 1.125]);
    assert_eq!(object_hit.position, [1.125, 0.875]);

    assert_eq!(
        drop_pointed_hand_item(&mut world, &mut hand, Some(creature_hit), LOCAL_PLAYER),
        Some(HandDrop::Ordinary),
    );
    assert!(!world.creature_is_hand_carried(creature));
    let dropped = world.creature(creature).unwrap();
    assert!(dropped.is_falling());
    assert_eq!(dropped.position(), [1.375, 1.5, 1.125]);
    assert!(matches!(hand.top(), Some(HandItem::Object(o)) if o.object_id == 50));
    world.tick_creature_fall(&kwd, 0.05);
    let next_pos = world.creature(creature).unwrap().position();
    assert_eq!([next_pos[0], next_pos[2]], creature_hit.position);
    let events = world.take_game_events();
    let event = events.iter().find(|e| e.event_type == GameEventType::Dropped).unwrap();
    assert_eq!(event.tile, Some((1, 1)));
    assert_eq!(event.position, Some([1.375, FLOOR_HEIGHT, 1.125]));

    assert_eq!(
        drop_pointed_hand_item(&mut world, &mut hand, Some(object_hit), LOCAL_PLAYER),
        Some(HandDrop::Ordinary),
    );
    assert!(hand.is_empty());
    let dropped = world.objects().find(|(_, o)| o.object_id == 50).unwrap().1;
    assert_eq!(dropped.position, [1.125, FLOOR_HEIGHT, 0.875]);
    let events = world.take_game_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tile, Some((1, 1)));
    assert_eq!(events[0].position, Some([1.125, FLOOR_HEIGHT, 0.875]));
}

#[test]
fn hand_drop_missing_invalid_or_blocked_hit_does_not_consume_top() {
    let (_, mut world, mut hand, creature) = fixture(true);
    let wall = pick(&world, [3.0, 3.0, 1.125], [-1.0, -1.0, 0.0]).unwrap();
    assert_eq!(wall.tile, (1, 1));
    assert_eq!(wall.position, [1.5, 1.125]);
    // Rounding the hit instead of taking the picked tile would accept the drop.
    assert_eq!(ok_game::movement::position_tile(wall.position), Some((2, 1)));
    let outside = pick(&world, [3.625, 3.0, 1.125], [0.0, -1.0, 0.0]).unwrap();
    assert_eq!(outside.tile, (4, 1));
    let absent = pick(&world, [1.0, 3.0, 1.0], [0.25, 0.0, 0.0]);
    assert!(absent.is_none());
    let before = world.creature(creature).unwrap().position();
    for hit in [
        absent,
        Some(wall),
        Some(outside),
        Some(tile_picker::Pick { tile: (0, 0), position: [1.25, 0.0] }),
        Some(tile_picker::Pick { tile: (0, 0), position: [f32::NAN, 0.0] }),
        Some(tile_picker::Pick { tile: (0, 0), position: [0.0, f32::INFINITY] }),
    ] {
        assert_eq!(drop_pointed_hand_item(&mut world, &mut hand, hit, LOCAL_PLAYER), None);
        assert!(matches!(hand.items.as_slice(),
            [HandItem::Creature(id), HandItem::Object(o)] if *id == creature && o.object_id == 50));
        assert!(world.creature_is_hand_carried(creature));
        assert_eq!(world.creature(creature).unwrap().position(), before);
        assert_eq!(world.objects().count(), 0);
        assert!(world.take_game_events().is_empty());
    }

    let edge = pick(&world, [-0.25, 3.0, 1.125], [0.0, -1.0, 0.0]).unwrap();
    assert_eq!(edge.tile, (0, 1)); // continuous negative X still fits tile zero
    assert_eq!(edge.position, [-0.25, 1.125]);
    assert_eq!(
        drop_pointed_hand_item(&mut world, &mut hand, Some(edge), LOCAL_PLAYER),
        Some(HandDrop::Ordinary),
    );
    assert_eq!(world.creature(creature).unwrap().position(), [-0.25, 1.5, 1.125]);
    world.take_game_events();

    // Now an ordinary object is on top. The same wall remains invalid.
    assert_eq!(
        drop_pointed_hand_item(&mut world, &mut hand, Some(wall), LOCAL_PLAYER),
        None,
    );
    assert!(matches!(hand.top(), Some(HandItem::Object(o)) if o.object_id == 50));
    assert_eq!(world.objects().count(), 0);
    assert!(world.take_game_events().is_empty());
}

#[test]
fn hand_drop_near_half_boundary_preserves_the_picker_tile() {
    let (_, mut world, mut hand, _) = fixture(false);
    let x = f32::from_bits(0.5f32.to_bits() - 1);
    let hit = pick(&world, [x, 3.0, 1.125], [0.0, -1.0, 0.0]).unwrap();
    // The picker's float +0.5f, like Java TilePicker, rounds up at this ULP.
    // WorldUtils.vectorToPoint/position_tile uses mathematical Math.round.
    assert_eq!(hit.tile, (1, 1));
    assert_eq!(ok_game::movement::position_tile(hit.position), Some((0, 1)));
    assert_eq!(
        drop_pointed_hand_item(&mut world, &mut hand, Some(hit), LOCAL_PLAYER),
        Some(HandDrop::Ordinary),
    );
    let event = world.take_game_events().pop().unwrap();
    assert_eq!(event.tile, Some((1, 1)));
    assert_eq!(event.position, Some([x, FLOOR_HEIGHT, 1.125]));
}
