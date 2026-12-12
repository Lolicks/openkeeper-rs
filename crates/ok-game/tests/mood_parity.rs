//! Сверка здоровья существ с Java-прогоном `MoodParityTest` (fixtures/mood.trace):
//! лечение во сне в логове, регенерация на своей земле, урон от недосыпа и
//! потеря сознания на сцене `LairParityTest`; гнев без логова, без еды и без
//! работы, гнев во сне в логове и его предел (`CreatureMoodSystem`).

use std::time::Duration;

use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room, TileConstruction};
use ok_assets::kwd::catalog2::KeeperSpell;
use ok_assets::kwd::creatures::{animation_type, creature_flag, job_type, Creature, CreatureAttributes, JobPreference};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
use ok_assets::kwd::variables::{
    Availability, AvailabilityType, AvailabilityValue, MiscType, MiscVariable, ResearchOrder, ResearchOrderType,
};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::movement::position_tile;
use ok_game::navigation::Point;
use ok_game::researchable::ResearchableType;
use ok_game::world::{AiState, CreatureCondition, LairWork, MoodTask, WorldCreature};
use ok_game::World;

const PLAYERS: [u8; 4] = [1, 2, 3, 4];
const WIDTH: u16 = 9;
const HEIGHT: u16 = 6;
const BED: u8 = 100;
const LAIR_TERRAIN: u8 = 16;
const LIBRARY_TERRAIN: u8 = 15;
/// Террейн инкубатора: на карте его нет, комната лишь известна уровню.
const HATCHERY_TERRAIN: u8 = 17;
/// Террейн портала (3×3).
const PORTAL_TERRAIN: u8 = 18;

/// Список работ настроения `ТИП:шанс,...` (- пусто), дополненный NONE до `N`.
fn jobs<const N: usize>(spec: &str) -> [JobPreference; N] {
    let mut jobs = [JobPreference::default(); N];
    let given: Vec<&str> = if spec == "-" { Vec::new() } else { spec.split(',').collect() };
    for (job, given) in jobs.iter_mut().zip(given) {
        let (name, chance) = given.split_once(':').unwrap();
        let job_type = match name {
            "RESEARCH" => job_type::RESEARCH,
            "LEAVE" => job_type::LEAVE,
            "SULK" => job_type::SULK,
            "REBEL" => job_type::REBEL,
            "EXPLORE" => job_type::EXPLORE,
            "TRAIN" => job_type::TRAIN,
            "DRINK" => job_type::DRINK,
            _ => panic!("неизвестная работа {name}"),
        };
        *job = JobPreference { job_type, chance: chance.parse().unwrap(), ..JobPreference::default() };
    }
    jobs
}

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
    // Лечение в логове в секунду, урон от недосыпа в секунду, регенерация на своей земле, оставляет труп
    let health: Vec<i32> = fields[7].split(',').map(|v| v.parse().unwrap()).collect();
    // Гнев без логова, без еды, без работы, порог недовольства %, гнев в логове в секунду,
    // инкубатор (- нет в уровне, k известен, h доступен), сытость от курицы, скорость голода[, horny]
    let mood: Option<Vec<&str>> = fields.get(8).map(|spec| spec.split(',').collect());
    // Работы недовольства/ярости/портал (середина x,y,владелец или -)
    let mood_jobs: Option<Vec<&str>> = fields.get(9).map(|spec| spec.split('/').collect());
    let portal: Option<(u16, u16, u8)> = mood_jobs.as_ref().filter(|jobs| jobs[2] != "-").map(|jobs| {
        let v: Vec<u16> = jobs[2].split(',').map(|v| v.parse().unwrap()).collect();
        (v[0], v[1], v[2] as u8)
    });
    // Библиотека на 1..3,1..3 для любимой работы RESEARCH: четвёртая часть «lib»
    let research = mood_jobs.as_ref().is_some_and(|jobs| jobs.get(3) == Some(&"lib"));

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
            own_land_health_increase: health[2] as i16,
            ..CreatureAttributes::default()
        },
        flags: if health[3] != 0 { creature_flag::GENERATE_DEAD_BODY } else { 0 },
        ..Creature::default()
    };
    let mut hatchery = None;
    if let Some(mood) = &mood {
        let attributes = &mut creature.attributes;
        attributes.anger_no_lair = mood[0].parse().unwrap();
        attributes.anger_no_food = mood[1].parse().unwrap();
        attributes.anger_no_work = mood[2].parse().unwrap();
        attributes.unhappy_threshold = mood[3].parse().unwrap();
        attributes.hunger_fill = mood[6].parse().unwrap();
        attributes.hunger_rate = mood[7].parse().unwrap();
        if mood.get(8) == Some(&"horny") {
            creature.flags |= creature_flag::IS_HORNY;
        }
        if mood[5] != "-" {
            hatchery = Some(Room {
                room_id: 4,
                terrain_id: HATCHERY_TERRAIN,
                tile_construction: TileConstruction::Normal,
                flags: room_flag::PLACEABLE_ON_LAND
                    | room_flag::HAS_WALLS
                    | room_flag::BUILDABLE
                    | room_flag::SPECIAL_WALLS
                    | room_flag::HAS_FLAME,
                ..Room::default()
            });
        }
    }
    if let Some(mood_jobs) = &mood_jobs {
        creature.unhappy_jobs = jobs(mood_jobs[0]);
        creature.angry_jobs = jobs(mood_jobs[1]);
    }
    let portal_room = Room {
        room_id: 12,
        terrain_id: PORTAL_TERRAIN,
        tile_construction: TileConstruction::ThreeByThree,
        flags: room_flag::PLACEABLE_ON_LAND,
        ..Room::default()
    };
    let in_portal = move |x: u16, z: u16| {
        portal.filter(|&(px, pz, _)| x.abs_diff(px) <= 1 && z.abs_diff(pz) <= 1).map(|(_, _, owner)| owner)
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
                        terrain_id: if in_portal(x, z).is_some() {
                            PORTAL_TERRAIN
                        } else if in_lair(x, z) {
                            LAIR_TERRAIN
                        } else if research && (1..=3).contains(&x) && (1..=3).contains(&z) {
                            LIBRARY_TERRAIN
                        } else if x == 0 || z == 0 || x == WIDTH - 1 || z == HEIGHT - 1 {
                            // Край карты, как в настоящих уровнях, — скала
                            3
                        } else {
                            1
                        },
                        player_id: in_portal(x, z).unwrap_or(3),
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
                (PORTAL_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
            .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
            .into(),
        ),
        rooms: Some(
            [(2, lair.clone()), (6, library.clone()), (12, portal_room.clone())]
                .into_iter()
                .chain(hatchery.clone().map(|room| (4, room)))
                .collect(),
        ),
        rooms_by_terrain_id: Some(
            [(LAIR_TERRAIN, lair), (LIBRARY_TERRAIN, library), (PORTAL_TERRAIN, portal_room)]
                .into_iter()
                .chain(hatchery.map(|room| (HATCHERY_TERRAIN, room)))
                .collect(),
        ),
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
        research_points: 1000,
    }];
    if mood.as_ref().is_some_and(|mood| mood[5] == "h") {
        kwd.vars.availabilities.push(Availability {
            r#type: AvailabilityType::Room as u16,
            player_id: 3,
            type_id: 4,
            value: AvailabilityValue::Available as i32,
        });
    }
    let lair_anger = mood.as_ref().map_or(0, |mood| mood[4].parse().unwrap());
    for (kind, value) in [
        (MiscType::CreatureSleepsWhenBelowPercentHealth, values[4]),
        (MiscType::ModifyAngerOfCreatureInLairPerSecond, lair_anger),
        (MiscType::ModifyHealthOfCreatureInLairPerSecond, health[0]),
        (MiscType::CannotSleepModifyCreatureHealthPerSecond, health[1]),
        // Без сознания существо не умирает за время сцены (отсчёт в Rust не перенесён)
        (MiscType::CreatureDyingStateDurationSeconds, 1000),
    ] {
        let variable_id = kind.value();
        kwd.vars.variables.insert(variable_id, MiscVariable { variable_id, value: value as f32, ..MiscVariable::default() });
    }
    kwd
}

fn point((x, z): Point) -> String {
    format!("{x},{z}")
}

fn tile_of(position: [f32; 2]) -> String {
    point(position_tile(position).unwrap())
}

/// Тайл, состояние, потребность во сне, задача ТИП:<место>@<рабочая позиция>:walk|work
/// или ~<цель блуждания>, затем L<тайл кровати> (x, если кровати уже нет), затем hp<здоровье>;
/// со сценарием настроения ещё :f<нехватка сытости>:m<счётчики гнева по причинам>.
fn describe(world: &World, c: &WorldCreature, moody: bool, mood_jobs: bool) -> String {
    let job = if let Some(task) = c.research_work() {
        let mut job = format!("RESEARCH:{}", point(task.furniture_tile));
        if task.elapsed.is_some() || c.navigation().is_some() {
            let phase = if task.elapsed.is_some() { "work" } else { "walk" };
            job += &format!("@{:.4},{:.4}:{phase}", task.position[0], task.position[1]);
        }
        job
    } else if let Some(work) = c.mood_work() {
        let mut job = format!("{}:{}", work.name(), point(work.tile));
        if work.started || c.navigation().is_some() {
            let phase = if work.started { "work" } else { "walk" };
            let exact = work.work_position();
            job += &format!("@{:.4},{:.4}:{phase}", exact[0], exact[1]);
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
        _ if c.condition == CreatureCondition::Unconscious => "UNCONSCIOUS".into(),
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
    let hp = c.health.map_or_else(|| "-".into(), |health| health.current.to_string());
    let mut description = format!("{}:{state}:{need}:{job}:L{lair}:hp{hp}", tile_of(c.pose.position));
    if moody {
        let food = c.hunger().map_or_else(|| "-".into(), |hunger| hunger.amount_needed.to_string());
        let mood = c.mood().map_or_else(
            || "-".into(),
            |mood| mood.counters.map(|counter| counter.to_string()).join(","),
        );
        description += &format!(":f{food}:m{mood}");
    }
    if mood_jobs {
        // Падающее существо помечено :fall, дующееся за работой показывает поворот
        if c.is_falling() {
            description += ":fall";
        }
        if c.mood_work().is_some_and(|work| work.task == MoodTask::Sulk && work.started) {
            description += &format!(":r{:.4}", c.pose.rotation);
        }
    }
    description
}

fn replay(fields: &[&str]) -> String {
    let kwd = fixture(fields);
    let ticks: u64 = fields[4].parse().unwrap();
    let research = fields.get(9).is_some_and(|jobs| jobs.split('/').nth(3) == Some("lib"));
    let neutrals = fields[5].contains('n');
    let moody = fields.len() > 8;
    let mood_jobs = fields.len() > 9;
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    if mood_jobs {
        world.set_fast_math_seed(fields[1].parse().unwrap());
    }
    let rect: Vec<u16> = fields[2].split(',').map(|v| v.parse().unwrap()).collect();
    let lair_room = world.tile(rect[0], rect[1]).unwrap().room_id.unwrap();
    let library_room = research.then(|| world.tile(2, 2).unwrap().room_id.unwrap());
    let mut events = vec![format!("max={}", world.lair(lair_room).unwrap().max_capacity())];
    // Java `MoodParityTest` не тикал `CreatureFallSystem`: существо с `Leave`
    // остаётся помеченным `:fall` до конца прогона, без удаления из мира.
    let mut simulation = LevelSimulation::without_falls(&world, fields[1].parse().unwrap());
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
        if neutrals || mood_jobs {
            let owners: Vec<_> = world.creatures().map(|(_, c)| c.owner_id.to_string()).collect();
            state += &format!(" owners={}", owners.join(","));
        }
        if state != previous {
            events.push(format!("{tick} {state}"));
            previous = state;
        }
        for (i, (_, c)) in world.creatures().enumerate() {
            let description = describe(world, c, moody, mood_jobs);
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
    for line in include_str!("fixtures/mood.trace")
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
    assert!(differences.is_empty(), "Mood trace mismatches (Rust transitions)\n{}", differences.join("\n"));
}

#[test]
fn creatures_heal_like_java() {
    check("heal-");
}

#[test]
fn tired_creatures_lose_health_like_java() {
    check("tired-");
}

#[test]
fn creatures_get_angry_like_java() {
    check("anger-");
}

#[test]
fn unhappy_creatures_take_mood_jobs_like_java() {
    check("mjob-");
}
