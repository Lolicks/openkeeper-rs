use ok_assets::kwd::catalog::{Room, TileConstruction};
use ok_assets::kwd::catalog2::Door;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{DoorThing, Thing};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};
use ok_game::navigation::{get_cost, Navigable, PathFinder, Point};
use ok_game::World;

#[test]
fn matches_navigation_trace() {
    let room_types = [
        ('P', 15, "Portal", TileConstruction::ThreeByThree),
        (
            'H',
            16,
            "Dungeon Heart",
            TileConstruction::FiveByFiveRotated,
        ),
        ('I', 17, "Prison", TileConstruction::DoubleQuad),
        ('F', 18, "Combat Pit", TileConstruction::DoubleQuad),
        ('Q', 19, "Double Quad", TileConstruction::DoubleQuad),
    ];
    let mut lines = include_str!("fixtures/navigation.trace").lines();
    let rows: Vec<_> = lines.by_ref().take_while(|line| !line.is_empty()).collect();
    let mut doors = Vec::new();
    let mut tiles = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        for (x, c) in row.chars().enumerate() {
            if matches!(c, 'D' | 'L' | 'B' | 'C') {
                doors.push(Thing::Door(DoorThing {
                    pos_x: x as i32,
                    pos_y: y as i32,
                    door_id: 1,
                    player_id: 3,
                    flag: match c {
                        'L' => 1,
                        'B' => 2,
                        _ => 0,
                    },
                    ..DoorThing::default()
                }));
            }
            tiles.push(Tile {
                terrain_id: match c {
                    '#' => 2,
                    '~' => 3,
                    '=' => 4,
                    _ => room_types.iter().find(|r| r.0 == c).map_or(1, |r| r.1),
                },
                player_id: 3,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            });
        }
    }
    let kwd = KwdFile {
        map: Some(GameMap {
            width: rows[0].len() as u32,
            height: rows.len() as u32,
            tiles,
        }),
        terrain_tiles: Some(
            [
                (1, terrain_flag::OWNABLE),
                (2, terrain_flag::SOLID),
                (3, terrain_flag::WATER),
                (4, terrain_flag::LAVA),
            ]
            .into_iter()
            .chain(
                room_types
                    .iter()
                    .map(|r| (r.1, terrain_flag::OWNABLE | terrain_flag::ROOM)),
            )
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
        rooms_by_terrain_id: Some(
            room_types
                .into_iter()
                .map(|(_, terrain_id, name, tile_construction)| {
                    (
                        terrain_id,
                        Room {
                            room_id: terrain_id,
                            terrain_id,
                            name: name.to_owned(),
                            tile_construction,
                            ..Room::default()
                        },
                    )
                })
                .collect(),
        ),
        doors: Some([(1, Door::default())].into()),
        things: Some(doors),
        ..KwdFile::default()
    };
    let world = World::new(&kwd, &[2, 3, 4]).unwrap();
    let display = |(x, y): Point| format!("{x},{y}");
    for line in lines {
        let fields: Vec<_> = line.split_whitespace().collect();
        let number = |i: usize| fields[i].parse::<u16>().unwrap();
        let (start, end) = ((number(2), number(3)), (number(4), number(5)));
        let mover = Navigable {
            owner_id: if matches!(fields[1], "enemy" | "breaker") {
                4
            } else {
                3
            },
            can_move_diagonally: fields[1] == "flyer",
            can_fly: fields[1] == "flyer",
            can_walk_on_water: fields[1] == "swimmer",
            can_walk_on_lava: fields[1] == "lava",
            can_break_doors: fields[1] == "breaker",
        };
        let finder = PathFinder::new(&world, &kwd, mover);
        let actual = match fields[0] {
            "path" => finder.find_path(start, end).map(|path| {
                path.points
                    .into_iter()
                    .map(display)
                    .collect::<Vec<_>>()
                    .join(";")
            }),
            "step" => get_cost(&world, &kwd, &mover, Some(start), end, true)
                .map(|cost| format!("{cost:.1}")),
            "reach" => Some(finder.is_reachable(start, end).to_string()),
            "random" => finder
                .find_random_accessible_tile(start, end.0, &mut || 0)
                .map(display),
            action => panic!("unknown action {action}"),
        };
        assert_eq!(actual.as_deref().unwrap_or("-"), fields[6], "{line}");
    }
}
