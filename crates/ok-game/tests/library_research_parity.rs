//! Общий сценарий с настоящими контроллерами библиотеки и задачей Java.

use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room, TileConstruction};
use ok_assets::kwd::catalog2::{Door, KeeperSpell, Trap};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{ObjectThing, Thing};
use ok_assets::kwd::variables::{
    Availability, AvailabilityType, AvailabilityValue, ResearchOrder, ResearchOrderType,
};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};
use ok_game::researchable::{ResearchableEntity, ResearchableType};
use ok_game::world::{library::LibraryItem, ResearchTick, WorldObjectId};
use ok_game::World;

const LEFT: (u16, u16) = (2, 2);
const RIGHT: (u16, u16) = (3, 2);
const PLAYERS: [u8; 4] = [1, 2, 3, 4];

fn availability(
    kind: AvailabilityType,
    player_id: u16,
    type_id: i32,
    value: AvailabilityValue,
) -> Availability {
    Availability {
        r#type: kind as u16,
        player_id,
        type_id,
        value: value as i32,
    }
}

fn level() -> KwdFile {
    let library = Room {
        room_id: 6,
        terrain_id: 15,
        flags: room_flag::BUILDABLE
            | room_flag::HAS_WALLS
            | room_flag::SPECIAL_TILES
            | room_flag::SPECIAL_WALLS,
        tile_construction: TileConstruction::Normal,
        objects: [64, 0, 0, 58, 0, 0, 0, 0],
        ..Room::default()
    };
    let tiles = (0..5)
        .flat_map(|y| {
            (0..6).map(move |x| {
                let (terrain_id, player_id) = if (1..=4).contains(&x) && (1..=3).contains(&y) {
                    (15, 3)
                } else if (1..=4).contains(&x) && y == 0 {
                    (2, 2)
                } else {
                    (1, 2)
                };
                Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }
            })
        })
        .collect();
    let mut kwd = KwdFile {
        map: Some(GameMap {
            width: 6,
            height: 5,
            tiles,
        }),
        terrain_tiles: Some(
            [
                (1, 0),
                (2, terrain_flag::SOLID | terrain_flag::ALLOW_ROOM_WALLS),
                (15, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
            .into_iter()
            .map(|(terrain_id, flags)| {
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
        rooms: Some(
            [
                (6, library.clone()),
                (
                    9,
                    Room {
                        room_id: 9,
                        ..Room::default()
                    },
                ),
            ]
            .into(),
        ),
        rooms_by_terrain_id: Some([(15, library)].into()),
        objects: Some(
            [
                (4, object_flag::OBJECT_TYPE_SPELL_BOOK),
                (117, object_flag::OBJECT_TYPE_SPECIAL),
                (118, object_flag::OBJECT_TYPE_SPECIAL),
                (119, object_flag::OBJECT_TYPE_SPECIAL),
            ]
            .into_iter()
            .map(|(object_id, flags)| {
                (
                    object_id,
                    GameObject {
                        object_id,
                        flags,
                        ..GameObject::default()
                    },
                )
            })
            .collect(),
        ),
        keeper_spells: Some(
            [(
                8,
                KeeperSpell {
                    keeper_spell_id: 8,
                    bonus_r_time: 1,
                    ..KeeperSpell::default()
                },
            )]
            .into(),
        ),
        things: Some(
            [
                (4, 2, 2, 2, 8),
                (117, 2, 3, 2, 0),
                (118, 2, 4, 2, 0),
                (119, 2, 3, 2, 0),
            ]
            .into_iter()
            .map(|(object_id, player_id, pos_x, pos_y, keeper_spell_id)| {
                Thing::Object(ObjectThing {
                    object_id,
                    player_id,
                    pos_x,
                    pos_y,
                    keeper_spell_id,
                    ..ObjectThing::default()
                })
            })
            .collect(),
        ),
        ..KwdFile::default()
    };
    kwd.vars.availabilities = vec![availability(
        AvailabilityType::Room,
        0,
        6,
        AvailabilityValue::UnavailableRoom,
    )];
    kwd.vars.research_order = vec![ResearchOrder {
        r#type: ResearchOrderType::Spell as i32,
        type_id: 8,
        research_points: 3,
    }];
    kwd
}

fn item(world: &World, player: u8, kind: ResearchableType, id: i16) -> Option<&ResearchableEntity> {
    world
        .keeper(player)
        .unwrap()
        .available_researchable(kind, id)
}

fn state(entity: Option<&ResearchableEntity>) -> String {
    entity.map_or_else(
        || "-".into(),
        |entity| {
            format!(
                "{}:{}:{}:{}:{}",
                entity.researchable_type().unwrap(),
                entity.id(),
                entity.research(),
                entity.is_discovered(),
                entity.is_upgraded(),
            )
        },
    )
}

fn spell(world: &World, player: u8) -> String {
    state(item(world, player, ResearchableType::Spell, 8))
}

fn target(world: &World, player: u8) -> String {
    state(world.keeper(player).unwrap().current_research())
}

fn owned_rule(world: &World) -> String {
    let owned = |player| {
        item(world, player, ResearchableType::Room, 6)
            .is_some_and(ResearchableEntity::is_discovered)
    };
    format!("{},{}", owned(3), owned(4))
}

fn position(world: &World, id: WorldObjectId) -> String {
    let object = world.object(id).unwrap();
    let [x, y, z] = object.position;
    format!("{}:({x:.4},{y:.4},{z:.4})", object.owner_id)
}

fn book(tick: ResearchTick) -> WorldObjectId {
    let ResearchTick::Stored(book) = tick else {
        panic!("expected stored book, got {tick:?}")
    };
    book
}

#[test]
fn matches_library_research_trace() {
    let kwd = level();
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    let room_index = world.tile(LEFT.0, LEFT.1).unwrap().room_id.unwrap();
    let find = |object_id| {
        world
            .objects()
            .find(|(_, object)| object.object_id == object_id)
            .unwrap()
            .0
    };
    let (loose, a, b, c) = (find(4), find(117), find(118), find(119));
    let right_shelf = world
        .objects()
        .find(|(_, object)| object.object_id == 64 && object.position[0] == 3.)
        .unwrap()
        .0;
    let capacity = |world: &World| {
        let storage = world.library(room_index).unwrap();
        format!(
            "{}/{} workers={}",
            storage.used_capacity(),
            storage.max_capacity(),
            storage.researcher_capacity()
        )
    };
    let mut trace = vec![];
    let storage = world.library(room_index).unwrap();
    let shelves = storage
        .shelf_tiles()
        .map(|(x, y)| format!("{x},{y}"))
        .collect::<Vec<_>>()
        .join(" ");
    let owner = world.rooms[room_index as usize].owner_id;
    trace.push(format!("library {owner} {shelves} {}", capacity(&world)));
    world.tick_stored_books();
    trace.push(format!(
        "start {} {} owned={}",
        target(&world, 3),
        target(&world, 4),
        owned_rule(&world)
    ));
    assert_eq!(
        world.object(loose).unwrap().library_item,
        Some(LibraryItem::SpellBook {
            kind: ResearchableType::Spell,
            id: 8
        })
    );
    trace.push(format!("loose {}", position(&world, loose)));

    assert!(world.store_library_item(room_index, a, Some(LEFT)));
    trace.push(format!("left {} {}", position(&world, a), capacity(&world)));
    assert!(world.store_library_item(room_index, b, Some((4, 2)))); // не шкаф, выбирается ближайший
    trace.push(format!(
        "right {} {}",
        position(&world, b),
        capacity(&world)
    ));
    assert!(world.store_library_item(room_index, c, Some(LEFT)));
    trace.push(format!(
        "preferred {} {} {}",
        position(&world, a),
        position(&world, c),
        capacity(&world)
    ));
    assert_eq!(
        world.tick_library_research(RIGHT, 4, 8),
        ResearchTick::InvalidLibrary
    );
    assert_eq!(
        world.tick_library_research(RIGHT, 3, 1),
        ResearchTick::Progress
    );
    trace.push(format!("progress {}", target(&world, 3)));
    let first = book(world.tick_library_research(RIGHT, 3, 2));
    trace.push(format!(
        "first {} {} next={} {}",
        position(&world, b),
        position(&world, first),
        target(&world, 3),
        capacity(&world)
    ));

    world.tick_stored_books();
    trace.push(format!("discover {}", spell(&world, 3)));
    let object_count = world.objects().count();
    for (label, points) in [("wait", 3), ("retry", 2)] {
        assert_eq!(
            world.tick_library_research(RIGHT, 3, points),
            ResearchTick::WaitingForShelf
        );
        assert_eq!(world.objects().count(), object_count);
        trace.push(format!(
            "{label} {} {}",
            target(&world, 3),
            capacity(&world)
        ));
    }
    assert!(world.store_library_item(room_index, a, Some(RIGHT))); // повтор не двигает объект
    assert!(!world.store_library_item(room_index, loose, None)); // обе полки заполнены
    assert!(world.release_library_item(room_index, c));
    assert!(!world.release_library_item(room_index, c));
    trace.push(format!(
        "released {} {} {}",
        position(&world, c),
        position(&world, a),
        capacity(&world)
    ));
    let second = book(world.tick_library_research(RIGHT, 3, 1));
    trace.push(format!(
        "second {} {} next={} {}",
        position(&world, second),
        spell(&world, 3),
        target(&world, 3),
        capacity(&world)
    ));
    assert_eq!(
        world.tick_library_research(RIGHT, 3, 1),
        ResearchTick::NoTarget
    );
    world.tick_stored_books();
    trace.push(format!("upgrade {}", spell(&world, 3)));

    world.change_room_owner(&kwd, LEFT.0, LEFT.1, 4);
    trace.push(format!(
        "capture {} {} {} owned={}",
        position(&world, first),
        position(&world, a),
        position(&world, c),
        owned_rule(&world)
    ));
    trace.push(format!(
        "before-transfer {} {}",
        spell(&world, 3),
        spell(&world, 4)
    ));
    world.tick_stored_books();
    trace.push(format!(
        "transfer {} {} next={}",
        spell(&world, 3),
        spell(&world, 4),
        target(&world, 4)
    ));

    assert!(world.remove_library_shelf(room_index, RIGHT));
    assert!(world.object(right_shelf).is_none());
    assert_eq!(world.tile(RIGHT.0, RIGHT.1).unwrap().owner_id, 4);
    trace.push(format!(
        "shelf-removed {} {} {} {}",
        position(&world, first),
        position(&world, b),
        spell(&world, 4),
        capacity(&world)
    ));
    world.tick_stored_books();
    trace.push(format!("downgrade {}", spell(&world, 4)));
    assert!(world.release_library_item(room_index, second));
    trace.push(format!(
        "book-released {} {} {}",
        position(&world, second),
        position(&world, a),
        capacity(&world)
    ));
    world.tick_stored_books();
    trace.push(format!("forget {}", spell(&world, 4)));

    assert!(world.store_library_item(room_index, loose, Some(RIGHT))); // устаревшая полка → ближайшая свободная
    trace.push(format!(
        "editor-book {} {}",
        position(&world, loose),
        capacity(&world)
    ));
    assert!(world.release_library_item(room_index, loose));
    world.tick_stored_books();
    trace.push(format!(
        "transient {} {}",
        spell(&world, 4),
        capacity(&world)
    ));
    assert!(world.store_library_item(room_index, loose, None));
    world.tick_stored_books();
    trace.push(format!("editor-discover {}", spell(&world, 4)));
    assert!(world.remove_library_shelf(room_index, LEFT));
    world.tick_stored_books();
    trace.push(format!(
        "no-shelves {} {}",
        spell(&world, 4),
        capacity(&world)
    ));

    let expected: Vec<&str> = include_str!("fixtures/library_research.trace").lines().collect();
    assert_eq!(trace.iter().map(String::as_str).collect::<Vec<_>>(), expected);
}

#[test]
fn initial_availability_respects_catalog_and_record_order() {
    use AvailabilityType::{
        Door as DoorType, Room as RoomType, Spell as SpellType, Trap as TrapType,
    };
    use AvailabilityValue::{Available, Researchable, Unavailable, UnavailableRoom};
    use ResearchableType::{Door as DoorKind, Room as RoomKind, Spell, Trap as TrapKind};

    let mut kwd = level();
    kwd.keeper_spells.as_mut().unwrap().insert(
        9,
        KeeperSpell {
            keeper_spell_id: 9,
            ..KeeperSpell::default()
        },
    );
    kwd.doors = Some([(1, Door::default())].into());
    kwd.traps = Some([(5, Trap::default())].into());
    kwd.vars.availabilities.extend([
        availability(SpellType, 0, 8, Unavailable),
        availability(SpellType, 3, 8, Researchable),
        availability(SpellType, 3, 9, Available),
        availability(SpellType, 3, 9, Researchable),
        availability(DoorType, 0, 1, Researchable),
        availability(TrapType, 3, 5, Available),
        availability(RoomType, 0, 9, Available), // не BUILDABLE
        availability(RoomType, 3, 6, Available), // отменяет правило владения
        availability(RoomType, 4, 6, UnavailableRoom),
    ]);
    kwd.vars.research_order.insert(
        0,
        ResearchOrder {
            r#type: ResearchOrderType::Door as i32,
            type_id: 1,
            research_points: 7,
        },
    );
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    assert_eq!(world.research_target_cost(3), Some(7));
    assert_eq!(target(&world, 3), "DOOR:1:0:false:false");
    assert!(!item(&world, 3, Spell, 8).unwrap().is_discovered());
    assert!(!item(&world, 3, Spell, 9).unwrap().is_discovered());
    assert!(item(&world, 4, Spell, 8).is_none());
    assert!(item(&world, 4, Spell, 9).is_none());
    assert!(!item(&world, 4, DoorKind, 1).unwrap().is_discovered());
    assert!(item(&world, 3, TrapKind, 5).unwrap().is_discovered());
    assert!(item(&world, 4, TrapKind, 5).is_none());
    assert!(item(&world, 3, RoomKind, 9).is_none());
    assert_eq!(owned_rule(&world), "true,false");

    let first = book(world.tick_library_research(LEFT, 3, 7));
    assert_eq!(
        world.object(first).unwrap().library_item,
        Some(LibraryItem::SpellBook {
            kind: DoorKind,
            id: 1
        })
    );
    assert!(!item(&world, 3, DoorKind, 1).unwrap().is_discovered());
    world.tick_stored_books();
    assert!(item(&world, 3, DoorKind, 1).unwrap().is_discovered());

    world.change_room_owner(&kwd, LEFT.0, LEFT.1, 4);
    assert_eq!(owned_rule(&world), "true,true");
    world.change_room_owner(&kwd, LEFT.0, LEFT.1, 2);
    assert_eq!(owned_rule(&world), "true,false");
    assert_eq!(
        world.tick_library_research(LEFT, 2, 7),
        ResearchTick::NoTarget
    );
    assert_eq!(world.research_target_cost(1), None);
    world.tick_stored_books();
    assert!(!item(&world, 3, DoorKind, 1).unwrap().is_discovered());
    assert!(!item(&world, 2, DoorKind, 1).unwrap().is_discovered());
}
