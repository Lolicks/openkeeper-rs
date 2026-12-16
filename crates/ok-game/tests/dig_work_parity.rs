use std::time::Duration;

use ok_assets::kwd::art::{art_resource_flag, ArtResource, ArtResourceData, ArtResourceType};
use ok_assets::kwd::creatures::{animation_type, creature_flag, Creature, CreatureAttributes};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};
use ok_assets::kwd::variables::{MiscType, MiscVariable};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::movement::position_tile;
use ok_game::navigation::Point;
use ok_game::tile_selection::{TileRect, TileSelection};
use ok_game::World;

const OWNER: u8 = 3;
const HZ: u16 = 4;

fn fixture(map: &str, placements: &str) -> KwdFile {
    let worker = Creature {
        creature_id: 1,
        flags: creature_flag::IS_WORKER | creature_flag::IS_EVIL,
        attributes: CreatureAttributes {
            hp: 100,
            speed: 2.0,
            max_gold_held: 12,
            ..Default::default()
        },
        animations: [(
            animation_type::MELEE_ATTACK,
            Some(ArtResource {
                name: "dig-fixture".into(),
                flags: art_resource_flag::HAS_START_ANIMATION | art_resource_flag::HAS_END_ANIMATION,
                type_raw: 0,
                r#type: Some(ArtResourceType::AnimatingMesh),
                sometimes_one: 0,
                start_af: Some(5),
                end_af: Some(5),
                unknown_n: None,
                data: ArtResourceData::AnimatingMesh {
                    frames: 15,
                    fps: 20,
                    start_dist: 0,
                    end_dist: 0,
                },
            }),
        )]
        .into(),
        ..Default::default()
    };
    let rows: Vec<_> = map.split('/').collect();
    let width = rows[0].len();
    let taggable = terrain_flag::SOLID | terrain_flag::TAGGABLE;
    let mut kwd = KwdFile {
        level: Some(LevelInfo { ticks_per_sec: HZ, ..Default::default() }),
        map: Some(GameMap {
            width: width as u32,
            height: rows.len() as u32,
            tiles: rows.iter().flat_map(|row| {
                assert_eq!(row.len(), width);
                row.bytes().map(|code| Tile {
                    terrain_id: 1 + b"#.dgG".iter().position(|&key| key == code).unwrap() as u8,
                    player_id: 2,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            }).collect(),
        }),
        terrain_tiles: Some([
            (1, 20, 0, terrain_flag::SOLID | terrain_flag::IMPENETRABLE),
            (2, 20, 0, 0),
            (3, 9, 0, taggable),
            (4, 10, 21, taggable),
            (5, 10, 1, taggable | terrain_flag::IMPENETRABLE),
        ].map(|(terrain_id, health, gold_value, flags)| (terrain_id, Terrain {
            terrain_id,
            flags,
            starting_health: health,
            max_health: health,
            gold_value,
            destroyed_type_terrain_id: 2,
            max_health_type_terrain_id: terrain_id,
            ..Default::default()
        })).into()),
        creatures: Some([(1, worker)].into()),
        things: Some(placements.split(';').map(|spec| {
            let mut f = spec.split(',');
            Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    pos_x: f.next().unwrap().parse().unwrap(),
                    pos_y: f.next().unwrap().parse().unwrap(),
                    gold_held: f.next().unwrap().parse().unwrap(),
                    creature_id: 1,
                    level: 1,
                    initial_health: 100,
                    ..Default::default()
                },
                ..Default::default()
            })
        }).collect()),
        ..Default::default()
    };
    for (kind, value) in [
        (MiscType::DigRockHealth, -20),
        (MiscType::MineGoldHealth, -20),
        (MiscType::GoldMinedFromGems, 9),
        (MiscType::MaxGoldPileOutsideTreasury, 3),
    ] {
        kwd.vars.variables.insert(kind.value(), MiscVariable::with_raw(kind.value(), value, 0, 0));
    }
    kwd
}

fn parse_point(s: &str) -> Point {
    let (x, y) = s.split_once(',').unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

fn point((x, y): Point) -> String {
    format!("{x},{y}")
}

fn replay(fields: &[&str]) -> String {
    let kwd = fixture(fields[1], fields[2]);
    let mut world = World::new(&kwd, &[OWNER]).unwrap();
    let mut simulation = LevelSimulation::new(&world, 14);
    let orders: Vec<_> = fields[3].split(';').map(|s| {
        let split = s.find(['+', '-']).unwrap();
        let select = s.as_bytes()[split] == b'+';
        let (x, y) = parse_point(&s[split + 1..]);
        let p = (i32::from(x), i32::from(y));
        (s[..split].parse::<u64>().unwrap(), TileSelection {
            tiles: TileRect::between(p, p),
            select,
            player_id: OWNER,
        })
    }).collect();
    let watched: Vec<_> = fields[5].split(';').map(parse_point).collect();
    let mut transitions = Vec::new();
    let mut previous = String::new();
    for expected_tick in 1..=fields[4].parse::<u64>().unwrap() {
        for &(tick, order) in &orders {
            if tick == expected_tick {
                simulation.queue_tile_selection(order);
            }
        }
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(expected_tick * 250), |tick, world| {
            assert_eq!(tick, expected_tick);
            let mut workers: Vec<_> = world.creatures().map(|(_, c)| {
                let work = c.dig_work().map_or_else(|| "-".into(), |work| {
                    let started = if work.elapsed.is_some() { "*" } else { "" };
                    format!("{}{started}", point(work.tile))
                });
                let route = c.navigation().map_or_else(String::new, |nav| format!(">{}", point(nav.target)));
                format!("{work}{route}:{}", c.gold)
            }).collect();
            workers.sort(); // Interchangeable workers can tie in Java's HashMap.
            let tiles: Vec<_> = watched.iter().map(|&(x, y)| {
                let t = world.tile(x, y).unwrap();
                format!("{}:{}:{}:{}", t.terrain_id, t.health, t.gold, u8::from(t.is_selected(OWNER)))
            }).collect();
            let mut piles: Vec<_> = world.objects().filter_map(|(_, object)| {
                let gold = object.loose_gold?;
                let tile = position_tile([object.position[0], object.position[2]]).unwrap();
                Some(format!("{}:{gold}", point(tile)))
            }).collect();
            piles.sort();
            let piles = if piles.is_empty() { "-".into() } else { piles.join("/") };
            let state = format!("{} {} {piles}", workers.join("/"), tiles.join("/"));
            if state != previous {
                transitions.push(format!("{tick} {state}"));
                previous = state;
            }
        });
    }
    transitions.join(";")
}

#[test]
fn matches_dig_work() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/dig_work.trace").lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split('|').collect();
        let actual = replay(&fields);
        if actual != fields[6] {
            differences.push(format!("{} | {actual}", fields[0]));
        }
    }
    assert!(differences.is_empty(), "Dig work trace mismatches (Rust transitions):\n{}", differences.join("\n"));
}

/// Стена не обгоняет пол: `CLAIM_WALL` всегда позже всех не-стен —
/// булев класс до очков (`TaskWorkerPriorityComparator.java:36-43`).
/// Стена в одном тайле от рабочего (очки 1 + 176) против захвата пола в
/// 81 тайле (81 + 100): прежде очки сравнивались раньше класса, и стена
/// на 76+ тайлов ближе обгоняла пол.
///
/// Строка в `fixtures/dig_work.trace` требует прогона Java-пробы
/// (`DigWorkParityTest`, Java 25 + jME); в этой среде Java нет, поэтому
/// сценарий закреплён детерминированным тестом. Ожидаемое поведение —
/// из портированного компаратора и Java-координат, эталонную трассу
/// добавит финальный паритетный прогон (Deliverable G).
#[test]
fn claim_wall_never_overtakes_floor_claim() {
    let open = ".".repeat(82);
    let map = [
        "#".repeat(84),
        format!("#{open}#"),
        format!("#{open}#"),
        format!("#{open}#"),
        "#".repeat(84),
    ]
    .join("/");
    let mut kwd = fixture(&map, "1,1,0");
    // Соседи-тайлы владельца (OWNABLE, не скала): опора для стены (2,1)
    // и захвата (82,1) — `has_adjacent_owned_path` смотрит только на
    // собственные не-скальные OWNABLE-тайлы.
    for &(x, y) in [(1u16, 1u16), (81, 1)].as_slice() {
        let tile = &mut kwd.map.as_mut().unwrap().tiles[(y as usize) * 84 + x as usize];
        tile.player_id = OWNER;
        tile.terrain_id = 9;
    }
    // Укрепляемая скала в тайле от рабочего: нейтральная, не до полного
    // здоровья, укрепляется в terrain 7 (как в Java `isClaimableWall`).
    // Земля захвата в 81 тайле: нейтральный пол, конверсия в terrain 9.
    let terrains = kwd.terrain_tiles.as_mut().unwrap();
    for (id, flags, health, max_health_type) in [
        (6u8, terrain_flag::SOLID | terrain_flag::TAGGABLE, 25u16, 7u8),
        (7, terrain_flag::SOLID | terrain_flag::OWNABLE, 100, 7),
        (8, terrain_flag::TAGGABLE, 50, 9),
        (9, terrain_flag::OWNABLE, 50, 9),
    ] {
        terrains.insert(
            id,
            Terrain {
                terrain_id: id,
                flags,
                starting_health: health,
                max_health: health,
                destroyed_type_terrain_id: 2,
                max_health_type_terrain_id: max_health_type,
                ..Default::default()
            },
        );
    }
    kwd.map.as_mut().unwrap().tiles[84 + 2].terrain_id = 6;
    kwd.map.as_mut().unwrap().tiles[84 + 82].terrain_id = 8;

    let mut world = World::new(&kwd, &[OWNER]).unwrap();
    let mut simulation = LevelSimulation::new(&world, 14);
    // Задачи создаются событием смены тайла (`onTilesChange`): снятие
    // метки с немеченого taggable-тайла даёт обновление без новых меток.
    for tile in ["2,1", "82,1"] {
        let (x, y) = parse_point(tile);
        simulation.queue_tile_selection(TileSelection {
            tiles: TileRect::between((i32::from(x), i32::from(y)), (i32::from(x), i32::from(y))),
            select: false,
            player_id: OWNER,
        });
    }
    let mut chosen = None;
    let mut wall_seen = false;
    for expected_tick in 1..=4 {
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(expected_tick * 250), |_, world| {
            for (_, creature) in world.creatures() {
                if let Some(work) = creature.dig_work() {
                    if work.tile == parse_point("2,1") {
                        wall_seen = true;
                    }
                    chosen.get_or_insert(work.tile);
                }
            }
        });
    }
    assert_eq!(chosen, Some(parse_point("82,1")));
    assert!(!wall_seen, "worker took the claim wall task");
}

