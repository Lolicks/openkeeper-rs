//! Сверка инкубатора и кур с трассой HatcheryParityTest (Java).

use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room, TileConstruction};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::variables::{MiscType, MiscVariable};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::movement::position_tile;
use ok_game::navigation::{JavaRandom, Point};
use ok_game::level_simulation::LevelSimulation;
use ok_game::world::{Chicken, ChickenState, WorldObjectId};
use ok_game::World;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

const PLAYERS: [u8; 4] = [1, 2, 3, 4];
const WIDTH: u16 = 9;
const HEIGHT: u16 = 8;
const OBJECT_EGG_ID: u8 = 47;

/// Анимация с частотой 30 кадров/с, как у кур и яиц в Objects.kwd.
fn animation(name: &str, frames: u32) -> ArtResource {
    ArtResource {
        name: name.into(),
        flags: 0,
        type_raw: 0,
        r#type: Some(ArtResourceType::AnimatingMesh),
        sometimes_one: 0,
        start_af: None,
        end_af: None,
        unknown_n: None,
        data: ArtResourceData::AnimatingMesh { frames, fps: 30, start_dist: 0, end_dist: 0 },
    }
}

/// Карта 9x8 с краем из скалы и инкубатором `x0,y0,w,h`; курица, яйцо и
/// курятник — с настоящими значениями из Objects.kwd/Rooms.kwd.
fn fixture(rect: &str, settings: &str) -> KwdFile {
    let rect: Vec<u16> = rect.split(',').map(|v| v.parse().unwrap()).collect();
    let (x0, y0, w, h) = (rect[0], rect[1], rect[2], rect[3]);
    let settings: Vec<i32> = settings.split(',').map(|v| v.parse().unwrap()).collect();
    let hatchery = Room {
        room_id: 4,
        terrain_id: 15,
        tile_construction: TileConstruction::Normal,
        flags: room_flag::PLACEABLE_ON_LAND
            | room_flag::HAS_WALLS
            | room_flag::BUILDABLE
            | room_flag::SPECIAL_WALLS
            | room_flag::HAS_FLAME,
        objects: [35, 0, 0, 0, 0, 0, 0, 0],
        ..Room::default()
    };
    let chicken = GameObject {
        object_id: 9,
        flags: object_flag::OBJECT_TYPE_FOOD | object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM,
        hp: 1000,
        speed: 0.25,
        mesh_resource: Some(animation("Chicken-Walk", 12)),
        additional_resources: vec![
            animation("Chicken-Eat", 45),
            animation("Chicken-Scared", 11),
            animation("Chicken-Idle", 1),
        ],
        ..GameObject::default()
    };
    let egg = GameObject {
        object_id: OBJECT_EGG_ID,
        flags: object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM,
        hp: 128,
        speed: 0.25,
        mesh_resource: Some(animation("Egg-Hatch_Start", 45)),
        additional_resources: vec![animation("Egg-Hatch_End", 16)],
        ..GameObject::default()
    };
    let coop = GameObject { object_id: 35, ..GameObject::default() };
    let mut kwd = KwdFile {
        level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
        map: Some(GameMap {
            width: u32::from(WIDTH),
            height: u32::from(HEIGHT),
            tiles: (0..HEIGHT)
                .flat_map(|y| {
                    (0..WIDTH).map(move |x| Tile {
                        terrain_id: if (x0..x0 + w).contains(&x) && (y0..y0 + h).contains(&y) {
                            15
                        } else if x == 0 || y == 0 || x == WIDTH - 1 || y == HEIGHT - 1 {
                            3
                        } else {
                            1
                        },
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                })
                .collect(),
        }),
        terrain_tiles: Some(
            [
                (1, terrain_flag::OWNABLE),
                (3, terrain_flag::SOLID),
                (15, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
            .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
            .into(),
        ),
        rooms: Some([(4, hatchery.clone())].into()),
        rooms_by_terrain_id: Some([(15, hatchery)].into()),
        objects: Some([(9, chicken), (OBJECT_EGG_ID, egg), (35, coop)].into()),
        ..KwdFile::default()
    };
    for (misc, value) in [
        (MiscType::ChickenGenerationTimePerHatchery, settings[0]),
        (MiscType::MaxFreeRangeChickensPerPlayer, settings[1]),
    ] {
        kwd.vars.variables.insert(misc.value(), MiscVariable::with_raw(misc.value(), value, 0, 0));
    }
    kwd
}

fn point((x, z): Point) -> String {
    format!("{x},{z}")
}

fn tile(position: [f32; 3]) -> Point {
    position_tile([position[0], position[2]]).unwrap()
}

/// Описание птицы как в Java: вид, тайл, `Stored`/`Decay`, состояние,
/// точное место клевания и цель `Navigation`.
fn bird(world: &World, id: WorldObjectId, chicken: &Chicken) -> String {
    let object = world.object(id).unwrap();
    let kind = if object.object_id == OBJECT_EGG_ID { "e" } else { "c" };
    let flags = format!(
        "{}{}",
        if chicken.stored_in.is_some() { "s" } else { "" },
        if chicken.decay_start.is_some() { "d" } else { "" }
    );
    let state = match chicken.state {
        ChickenState::HatchingStart => "HS",
        ChickenState::HatchingEnd => "HE",
        ChickenState::Wandering => "W",
        ChickenState::Pecking => "P",
    };
    let exact = if chicken.state == ChickenState::Pecking {
        format!("@{:.4},{:.4}", object.position[0], object.position[2])
    } else {
        String::new()
    };
    let target = chicken.navigation.as_ref().map_or(String::new(), |route| format!(">{}", point(route.target)));
    format!("{kind}{}{flags}:{state}{exact}{target}", point(tile(object.position)))
}

/// Запись изменений после такта логики: инкубатор, затем каждая птица по
/// порядку первого появления (`-` — птицы больше нет).
#[derive(Default)]
struct Recorder {
    events: Vec<String>,
    previous: String,
    ordinals: HashMap<WorldObjectId, usize>,
    descriptions: BTreeMap<WorldObjectId, String>,
}

impl Recorder {
    fn record(&mut self, tick: u64, world: &World, room: u32) {
        let hatchery = world.hatchery(room).unwrap();
        let state = format!("cap={} last={:.8}", hatchery.used_capacity, hatchery.last_spawn_time);
        if state != self.previous {
            self.events.push(format!("{tick} {state}"));
            self.previous = state;
        }
        let mut alive = Vec::new();
        for (id, chicken) in world.chickens() {
            alive.push(id);
            let next = self.ordinals.len();
            let ordinal = *self.ordinals.entry(id).or_insert(next);
            let description = bird(world, id, chicken);
            if self.descriptions.insert(id, description.clone()).as_ref() != Some(&description) {
                self.events.push(format!("{tick} #{ordinal}={description}"));
            }
        }
        let gone: Vec<_> = self.descriptions.keys().copied().filter(|id| !alive.contains(id)).collect();
        for id in gone {
            self.descriptions.remove(&id);
            self.events.push(format!("{tick} #{}=-", self.ordinals[&id]));
        }
    }
}

fn replay(fields: &[&str]) -> String {
    let kwd = fixture(fields[2], fields[3]);
    let ticks: u64 = fields[4].parse().unwrap();
    let seed: i64 = fields[1].parse().unwrap();
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    let start: Vec<u16> = fields[2].split(',').take(2).map(|v| v.parse().unwrap()).collect();
    let room = world.tile(start[0], start[1]).unwrap().room_id.unwrap();
    let hatchery = world.hatchery(room).unwrap();
    let coops: Vec<_> = hatchery.coops.iter().map(|&id| point(tile(world.object(id).unwrap().position))).collect();
    let mut recorder = Recorder::default();
    recorder.events.push(format!("coops={} max={}", coops.join("/"), world.rooms[room as usize].coordinates.len()));
    if fields[5].contains("ai") {
        // Весь такт уровня: логика 30 Гц, затем два шага руления по 1/60 с
        let mut simulation = LevelSimulation::new(&world, seed);
        let elapsed = Duration::from_nanos(ticks * 1_000_000_000 / 30);
        simulation.advance_to(&mut world, &kwd, elapsed, |tick, world| recorder.record(tick, world, room));
    } else {
        let mut rng = JavaRandom::new(seed);
        for tick in 1..=ticks {
            world.tick_chicken_spawn(&kwd, tick as f64 / 30.0, 1.0 / 30.0, &mut rng);
            recorder.record(tick, &world, room);
        }
    }
    let end: Vec<_> = world
        .chickens()
        .map(|(id, _)| {
            let position = world.object(id).unwrap().position;
            format!("{:.4},{:.4}", position[0], position[2])
        })
        .collect();
    recorder.events.push(format!("end={}", end.join("/")));
    recorder.events.join(";")
}

#[test]
fn hatchery_spawns_eggs_like_java() {
    let mut differences = Vec::new();
    let mut scenarios = 0;
    for line in include_str!("fixtures/hatchery.trace").lines().filter(|s| !s.is_empty() && !s.starts_with('#')) {
        let fields: Vec<_> = line.split('|').collect();
        scenarios += 1;
        let actual = replay(&fields);
        if actual != fields[6] {
            differences.push(format!("{} | {actual}", fields[0]));
        }
    }
    assert!(scenarios > 0);
    assert!(differences.is_empty(), "Hatchery trace mismatches (Rust transitions)\n{}", differences.join("\n"));
}
