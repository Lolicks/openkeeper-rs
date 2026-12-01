use ok_assets::kwd::catalog::{Room, TileConstruction};
use ok_assets::kwd::catalog2::Door;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{DoorThing, Thing};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};
use ok_game::movement::{RoutePlan, RouteRequest};
use ok_game::navigation::{get_cost, JavaRandom, Navigable, NavigationAgent, PathFinder, Point};
use ok_game::world::WorldDoorId;
use ok_game::World;

#[derive(Clone, Copy)]
struct Mover {
    movement: Navigable,
    partial: bool,
}

impl NavigationAgent for Mover {
    fn movement(&self) -> Navigable {
        self.movement
    }

    fn can_break_door(&self, world: &World, id: WorldDoorId) -> bool {
        self.movement.can_break_doors
            || (self.partial && world.door(id).is_some_and(|door| door.point == (2, 7)))
    }
}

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
            if matches!(c, 'D' | 'L' | 'B' | 'C' | 'R' | 'U') {
                doors.push(Thing::Door(DoorThing {
                    pos_x: x as i32,
                    pos_y: y as i32,
                    door_id: if c == 'R' { 2 } else { 1 },
                    player_id: if c == 'U' { 4 } else { 3 },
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
                        starting_health: 1,
                        max_health: 1,
                        destroyed_type_terrain_id: 1,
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
        doors: Some(
            [
                (1, Door::default()),
                (
                    2,
                    Door {
                        flags: 0x0040,
                        ..Door::default()
                    },
                ),
            ]
            .into(),
        ),
        things: Some(doors),
        ..KwdFile::default()
    };
    let mut world = World::new(&kwd, &[2, 3, 4]).unwrap();
    let mut rng = JavaRandom::new(0);
    let display = |(x, y): Point| format!("{x},{y}");
    for line in lines {
        let fields: Vec<_> = line.split_whitespace().collect();
        let number = |i: usize| fields[i].parse::<u16>().unwrap();
        let start = (number(2), number(3));
        let end = || (number(4), number(5));
        let movement = Navigable {
            owner_id: if matches!(fields[1], "enemy" | "breaker" | "partial") {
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
        let mover = Mover {
            movement,
            partial: fields[1] == "partial",
        };
        let finder = PathFinder::new(&world, &kwd, mover);
        let id = world.doors_at(start).next().map(|(id, _)| id);
        let actual = match fields[0] {
            "path" => finder.find_path(start, end()).map(|path| {
                path.points
                    .into_iter()
                    .map(display)
                    .collect::<Vec<_>>()
                    .join(";")
            }),
            "plan" => {
                let goal = end();
                let position = [f32::from(start.0) + 0.25, f32::from(start.1) + 0.125];
                let work = [f32::from(goal.0) - 0.25, f32::from(goal.1) + 0.125];
                match finder.plan_movement(
                    position,
                    RouteRequest {
                        target: goal,
                        face: None,
                        work_position: Some(work),
                    },
                ) {
                    RoutePlan::Unreachable => None,
                    RoutePlan::AttackDoor(id) => {
                        Some(format!("door:{}", display(world.door(id).unwrap().point)))
                    }
                    RoutePlan::Navigate(route) => Some(format!(
                        "{}/{}/{}",
                        display(route.target),
                        route.face.map_or_else(|| "-".to_owned(), display),
                        route
                            .waypoints
                            .iter()
                            .map(|[x, z]| format!("{x:.3},{z:.3}"))
                            .collect::<Vec<_>>()
                            .join(";")
                    )),
                }
            }
            "step" => get_cost(&world, &kwd, &mover, Some(start), end(), true)
                .map(|cost| format!("{cost:.1}")),
            "reach" => Some(finder.is_reachable(start, end()).to_string()),
            "random" | "random-room" => {
                rng = JavaRandom::new(fields[5].parse().unwrap());
                if fields[0] == "random" {
                    finder.find_random_accessible_tile(start, number(4), &mut rng)
                } else {
                    finder.find_random_tile_in_room(start, number(4), &mut rng)
                }
                .map(display)
            }
            "draw" => Some(rng.next_int(u32::from(number(4))).to_string()),
            "tick" => {
                world.begin_navigation_tick();
                None
            }
            "door" => Some(id.is_some().to_string()),
            "build" => Some(world.build_door(id.unwrap()).to_string()),
            "toggle" => Some(
                world
                    .toggle_door_lock(id.unwrap(), movement.owner_id)
                    .to_string(),
            ),
            "dig" => {
                world.apply_terrain_damage(&kwd, start.0, start.1, 1);
                None
            }
            "sell" => {
                let sold = id
                    .filter(|&id| world.door(id).unwrap().owner_id == movement.owner_id)
                    .is_some_and(|id| world.remove_door(id));
                Some(sold.to_string())
            }
            action => panic!("unknown action {action}"),
        };
        assert_eq!(actual.as_deref().unwrap_or("-"), fields[6], "{line}");
    }
}
