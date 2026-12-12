//! Сверка логова и сна с Java-прогоном `LairParityTest` (fixtures/lair.trace).

use std::time::Duration;

use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room, TileConstruction};
use ok_assets::kwd::catalog2::KeeperSpell;
use ok_assets::kwd::creatures::{animation_type, job_type, Creature, CreatureAttributes, JobPreference};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
use ok_assets::kwd::variables::{MiscType, MiscVariable, ResearchOrder, ResearchOrderType};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::movement::position_tile;
use ok_game::navigation::Point;
use ok_game::researchable::ResearchableType;
use ok_game::world::{AiState, LairWork, WorldCreature};
use ok_game::World;

const PLAYERS: [u8; 4] = [1, 2, 3, 4];
const WIDTH: u16 = 9;
const HEIGHT: u16 = 6;
const BED: u8 = 100;
const LAIR_TERRAIN: u8 = 16;
const LIBRARY_TERRAIN: u8 = 15;

fn mesh(frames: u32) -> Option<ArtResource> {
    Some(ArtResource {
        name: "research-fixture".into(),
        flags: 0,
        type_raw: 0,
        r#type: Some(ArtResourceType::AnimatingMesh),
        sometimes_one: 0,
        start_af: None,
        end_af: None,
        unknown_n: None,
        data: ArtResourceData::AnimatingMesh { frames, fps: 25, start_dist: 0, end_dist: 0 },
    })
}

/// Существо без профессий и кровати: нейтральный, которого может встретить существо хранителя.
fn bystander() -> Creature {
    Creature {
        creature_id: 2,
        attributes: CreatureAttributes { width: 0.75, hp: 100, speed: 2.0, ..CreatureAttributes::default() },
        ..Creature::default()
    }
}

fn fixture(fields: &[&str]) -> KwdFile {
    let rect: Vec<u16> = fields[2].split(',').map(|v| v.parse().unwrap()).collect();
    let (x0, z0, w, h) = (rect[0], rect[1], rect[2], rect[3]);
    let values: Vec<i32> = fields[3].split(',').map(|v| v.parse().unwrap()).collect();
    let research = fields.get(7).is_some_and(|points| !points.is_empty());
    let sight: f32 = fields.get(8).map_or(0.0, |sight| sight.parse().unwrap());

    // Логово, как в Rooms.kwd, без мебели: кровати ставят сами существа
    let lair = Room {
        room_id: 2,
        terrain_id: LAIR_TERRAIN,
        tile_construction: TileConstruction::Normal,
        flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
        ..Room::default()
    };
    let library = Room {
        room_id: 6,
        terrain_id: LIBRARY_TERRAIN,
        tile_construction: TileConstruction::Normal,
        flags: room_flag::BUILDABLE | room_flag::HAS_WALLS | room_flag::SPECIAL_TILES | room_flag::SPECIAL_WALLS,
        objects: [64, 0, 0, 0, 0, 0, 0, 0],
        ..Room::default()
    };
    let mut creature = Creature {
        creature_id: 1,
        lair_object_id: values[2] as u8,
        attributes: CreatureAttributes {
            width: 0.75,
            hp: 100,
            speed: 2.0,
            research_per_second: 80,
            time_awake: values[0] as u32,
            time_sleep: values[1] as u32,
            distance_can_see: sight,
            ..CreatureAttributes::default()
        },
        ..Creature::default()
    };
    creature.happy_jobs[0] = JobPreference { job_type: job_type::RESEARCH, chance: 100, ..JobPreference::default() };
    creature.animations.insert(animation_type::RESEARCHING, mesh(30));

    let in_lair = move |x: u16, z: u16| (x0..x0 + w).contains(&x) && (z0..z0 + h).contains(&z);
    let mut kwd = KwdFile {
        level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
        map: Some(GameMap {
            width: u32::from(WIDTH),
            height: u32::from(HEIGHT),
            tiles: (0..HEIGHT)
                .flat_map(|z| {
                    (0..WIDTH).map(move |x| Tile {
                        terrain_id: if in_lair(x, z) {
                            LAIR_TERRAIN
                        } else if research && (1..=3).contains(&x) && (1..=3).contains(&z) {
                            LIBRARY_TERRAIN
                        } else if x == 0 || z == 0 || x == WIDTH - 1 || z == HEIGHT - 1 {
                            // Край карты, как в настоящих уровнях, — скала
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
                (LIBRARY_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (LAIR_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
            .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
            .into(),
        ),
        rooms: Some([(2, lair.clone()), (6, library.clone())].into()),
        rooms_by_terrain_id: Some([(LAIR_TERRAIN, lair), (LIBRARY_TERRAIN, library)].into()),
        objects: Some(
            [(4, 0.0, object_flag::OBJECT_TYPE_SPELL_BOOK), (64, 0.5, 0), (BED, 0.0, 0)]
                .map(|(object_id, width, flags)| {
                    (object_id, GameObject { object_id, width, flags, ..GameObject::default() })
                })
                .into(),
        ),
        keeper_spells: Some([(8, KeeperSpell { keeper_spell_id: 8, bonus_r_time: 1, ..KeeperSpell::default() })].into()),
        creatures: Some([(1, creature), (2, bystander())].into()),
        things: Some(
            fields[5]
                .split(';')
                .map(|start| {
                    let neutral = start.strip_prefix('n');
                    let (x, z) = neutral.unwrap_or(start).split_once(',').unwrap();
                    let base = CreatureThing {
                        creature_id: if neutral.is_some() { 2 } else { 1 },
                        pos_x: x.parse().unwrap(),
                        pos_y: z.parse().unwrap(),
                        level: 1,
                        initial_health: if neutral.is_some() { 100 } else { values[3] },
                        flags: if neutral.is_some() { 0 } else { thing_creature_flag::WILL_FIGHT },
                        ..CreatureThing::default()
                    };
                    match neutral {
                        Some(_) => Thing::NeutralCreature(base),
                        None => Thing::KeeperCreature(KeeperCreature { player_id: 3, base, ..KeeperCreature::default() }),
                    }
                })
                .collect(),
        ),
        ..KwdFile::default()
    };
    kwd.vars.research_order = vec![ResearchOrder {
        r#type: ResearchOrderType::Spell as i32,
        type_id: 8,
        research_points: if research { fields[7].parse().unwrap() } else { 1000 },
    }];
    let sleeps_below = MiscType::CreatureSleepsWhenBelowPercentHealth.value();
    kwd.vars.variables.insert(
        sleeps_below,
        MiscVariable { variable_id: sleeps_below, value: values[4] as f32, ..MiscVariable::default() },
    );
    kwd
}

fn point((x, z): Point) -> String {
    format!("{x},{z}")
}

fn tile_of(position: [f32; 2]) -> String {
    point(position_tile(position).unwrap())
}

/// Тайл, состояние, потребность во сне, задача ТИП:<место>@<рабочая позиция>:walk|work
/// или ~<цель блуждания>, затем L<тайл кровати> (x, если кровати уже нет).
fn describe(world: &World, c: &WorldCreature) -> String {
    let job = if let Some(task) = c.research_work() {
        let mut job = format!("RESEARCH:{}", point(task.furniture_tile));
        if task.elapsed.is_some() || c.navigation().is_some() {
            let phase = if task.elapsed.is_some() { "work" } else { "walk" };
            job += &format!("@{:.4},{:.4}:{phase}", task.position[0], task.position[1]);
        }
        job
    } else if let Some(eat) = c.eat_work() {
        format!("GO_TO_EAT:{}", point(eat.tile))
    } else if let Some(work) = c.lair_work() {
        let kind = match work {
            LairWork::Claim { .. } => "CLAIM_LAIR",
            LairWork::Sleep { .. } => "GO_TO_SLEEP",
        };
        let tile = work.tile();
        let mut job = format!("{kind}:{}", point(tile));
        if work.started() || c.navigation().is_some() {
            let phase = if work.started() { "work" } else { "walk" };
            job += &format!("@{:.4},{:.4}:{phase}", f32::from(tile.0), f32::from(tile.1));
        }
        job
    } else {
        c.navigation().map_or_else(|| "-".into(), |nav| format!("~{}", point(nav.target)))
    };
    let lair = match c.sleep().and_then(|sleep| sleep.lair) {
        None => "-".into(),
        Some(bed) => world
            .object(bed)
            .map_or_else(|| "x".into(), |bed| tile_of([bed.position[0], bed.position[2]])),
    };
    let state = match c.ai_state() {
        Some(AiState::Idle) => "IDLE".into(),
        Some(AiState::Work) => "WORK".into(),
        Some(AiState::Eating) => "EATING".into(),
        Some(AiState::Sleeping) => format!(
            "SLEEPING@{:.4},{:.4},{:.4}",
            c.pose.position[0], c.pose.position[1], c.pose.rotation
        ),
        Some(AiState::Fight) => "FIGHT".into(),
        Some(AiState::Flee) => "FLEE".into(),
        Some(AiState::BackOff) => "BACK_OFF".into(),
        Some(AiState::MeleeAttack) => "MELEE_ATTACK".into(),
        Some(AiState::TellingOff) => "TELLING_OFF".into(),
        Some(AiState::CallToArms) => "CALL_TO_ARMS".into(),
Some(AiState::CallToArms) => "CALL_TO_ARMS".into(),
        Some(AiState::Stunned) => "STUNNED".into(),
Some(AiState::Stunned) => "STUNNED".into(),
        Some(AiState::Chicken) => "CHICKEN".into(),
        Some(AiState::Celebrating) => "CELEBRATING".into(),
        Some(AiState::Dancing) => "DANCING".into(),
        Some(AiState::HeroRecuperating) => "HERO_RECUPERATING".into(),
        Some(AiState::CastSpell) => "CAST_SPELL".into(),
        Some(AiState::Follow) => "FOLLOW".into(),
        Some(AiState::CombatPit) => "COMBAT_PIT".into(),
        Some(AiState::EnteringDungeon) => "ENTERING_DUNGEON".into(),
        None => "-".into(),
    };
    let need = c.sleep().map_or_else(|| "-".into(), |sleep| sleep.sleep_need.to_string());
    format!("{}:{state}:{need}:{job}:L{lair}", tile_of(c.pose.position))
}

fn replay(fields: &[&str]) -> String {
    let kwd = fixture(fields);
    let ticks: u64 = fields[4].parse().unwrap();
    let research = fields.get(7).is_some_and(|points| !points.is_empty());
    let neutrals = fields[5].contains('n');
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    let rect: Vec<u16> = fields[2].split(',').map(|v| v.parse().unwrap()).collect();
    let lair_room = world.tile(rect[0], rect[1]).unwrap().room_id.unwrap();
    let library_room = research.then(|| world.tile(2, 2).unwrap().room_id.unwrap());
    let mut events = vec![format!("max={}", world.lair(lair_room).unwrap().max_capacity())];
    let mut simulation = LevelSimulation::new(&world, fields[1].parse().unwrap());
    let mut previous = String::new();
    let mut descriptions: Vec<String> = Vec::new();
    // Ровно `ticks` тактов логики: конец отрезка — на такте, а не после него
    let elapsed = Duration::from_nanos(ticks * 1_000_000_000 / 30);
    simulation.advance_to(&mut world, &kwd, elapsed, |tick, world| {
        if tick > ticks {
            return;
        }
        let beds: Vec<_> = world
            .objects()
            .filter(|(_, o)| o.object_id == BED)
            .map(|(_, o)| format!("{}@{:.4}", tile_of([o.position[0], o.position[2]]), o.rotation))
            .collect();
        let mut state =
            format!("cap={} lairs={}", world.lair(lair_room).unwrap().used_capacity(), beds.join("/"));
        if let Some(room) = library_room {
            let known = world.keeper(3).unwrap().available_researchable(ResearchableType::Spell, 8).unwrap();
            let spell = if known.is_upgraded() { 2 } else { u8::from(known.is_discovered()) };
            state += &format!(" books={} spell={spell}", world.library(room).unwrap().used_capacity());
        }
        if neutrals {
            let owners: Vec<_> = world.creatures().map(|(_, c)| c.owner_id.to_string()).collect();
            state += &format!(" owners={}", owners.join(","));
        }
        if state != previous {
            events.push(format!("{tick} {state}"));
            previous = state;
        }
        for (i, (_, c)) in world.creatures().enumerate() {
            let description = describe(world, c);
            if descriptions.get(i) != Some(&description) {
                events.push(format!("{tick} @{i}={description}"));
                if i < descriptions.len() {
                    descriptions[i] = description;
                } else {
                    descriptions.push(description);
                }
            }
        }
    });
    events.join(";")
}

fn check(prefix: &str) {
    let mut differences = Vec::new();
    let mut checked = 0;
    for line in include_str!("fixtures/lair.trace")
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#') && s.starts_with(prefix))
    {
        let fields: Vec<_> = line.split('|').collect();
        let actual = replay(&fields);
        checked += 1;
        if actual != fields[6] {
            differences.push(format!("{} | {actual}", fields[0]));
        }
    }
    assert!(checked > 0, "нет сценариев {prefix}");
    assert!(differences.is_empty(), "Lair trace mismatches (Rust transitions)\n{}", differences.join("\n"));
}

#[test]
fn creatures_claim_lairs_like_java() {
    check("claim-");
}

#[test]
fn creatures_tire_and_sleep_like_java() {
    check("sleep-");
}
