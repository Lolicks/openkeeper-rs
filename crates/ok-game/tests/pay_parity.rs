//! Сверка дня выплаты и жалованья с Java-прогоном `PayParityTest` (fixtures/pay.trace).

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
use ok_game::world::{AiState, WorldCreature};
use ok_game::World;

const PLAYERS: [u8; 4] = [1, 2, 3, 4];
const WIDTH: u16 = 9;
const HEIGHT: u16 = 6;
const TREASURY_TERRAIN: u8 = 14;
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

/// Сокровищницы `x,y,w,h;...` или `-`.
fn treasuries(field: &str) -> Vec<[u16; 4]> {
    if field == "-" {
        return Vec::new();
    }
    field
        .split(';')
        .map(|area| {
            let rect: Vec<u16> = area.split(',').map(|v| v.parse().unwrap()).collect();
            [rect[0], rect[1], rect[2], rect[3]]
        })
        .collect()
}

/// Скорость гнева из поля настроения: без жалованья (0), без работы (1).
fn anger(fields: &[&str], index: usize) -> i16 {
    fields.get(9).and_then(|spec| spec.split(',').nth(index)).map_or(0, |v| v.parse().unwrap())
}

fn research(fields: &[&str]) -> bool {
    fields.get(8).is_some_and(|points| !points.is_empty())
}

fn fixture(fields: &[&str]) -> KwdFile {
    let areas = treasuries(fields[2]);
    let values: Vec<i32> = fields[3].split(',').map(|v| v.parse().unwrap()).collect();
    let research = research(fields);

    // Сокровищница: по названию её и узнаёт `canStoreGold`
    let treasury = Room {
        room_id: 1,
        name: "Treasury".into(),
        terrain_id: TREASURY_TERRAIN,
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
        attributes: CreatureAttributes {
            width: 0.75,
            hp: 100,
            speed: 2.0,
            research_per_second: 80,
            pay: values[0] as u16,
            max_gold_held: values[1] as u16,
            // Гнев без жалованья[ и без работы]: только в сценариях настроения
            anger_no_pay: anger(fields, 0),
            anger_no_work: anger(fields, 1),
            ..CreatureAttributes::default()
        },
        ..Creature::default()
    };
    creature.happy_jobs[0] = JobPreference { job_type: job_type::RESEARCH, chance: 100, ..JobPreference::default() };
    creature.animations.insert(animation_type::RESEARCHING, mesh(30));

    let in_treasury =
        move |x: u16, z: u16| areas.iter().any(|&[x0, z0, w, h]| (x0..x0 + w).contains(&x) && (z0..z0 + h).contains(&z));
    let mut kwd = KwdFile {
        level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
        map: Some(GameMap {
            width: u32::from(WIDTH),
            height: u32::from(HEIGHT),
            tiles: (0..HEIGHT)
                .flat_map(|z| {
                    let in_treasury = in_treasury.clone();
                    (0..WIDTH).map(move |x| Tile {
                        terrain_id: if in_treasury(x, z) {
                            TREASURY_TERRAIN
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
                (TREASURY_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (LIBRARY_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
            .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
            .into(),
        ),
        rooms: Some([(1, treasury.clone()), (6, library.clone())].into()),
        rooms_by_terrain_id: Some([(TREASURY_TERRAIN, treasury), (LIBRARY_TERRAIN, library)].into()),
        objects: Some(
            [(1, 0.0, object_flag::OBJECT_TYPE_GOLD), (4, 0.0, object_flag::OBJECT_TYPE_SPELL_BOOK), (64, 0.5, 0)]
                .map(|(object_id, width, flags)| {
                    (object_id, GameObject { object_id, width, flags, ..GameObject::default() })
                })
                .into(),
        ),
        keeper_spells: Some([(8, KeeperSpell { keeper_spell_id: 8, bonus_r_time: 1, ..KeeperSpell::default() })].into()),
        creatures: Some([(1, creature)].into()),
        things: Some(
            fields[5]
                .split(';')
                .map(|start| {
                    let (x, z) = start.split_once(',').unwrap();
                    let base = CreatureThing {
                        creature_id: 1,
                        pos_x: x.parse().unwrap(),
                        pos_y: z.parse().unwrap(),
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    };
                    Thing::KeeperCreature(KeeperCreature { player_id: 3, base, ..KeeperCreature::default() })
                })
                .collect(),
        ),
        ..KwdFile::default()
    };
    kwd.vars.research_order = vec![ResearchOrder {
        r#type: ResearchOrderType::Spell as i32,
        type_id: 8,
        research_points: if research { fields[8].parse().unwrap() } else { 1000 },
    }];
    for (kind, value) in [
        (MiscType::TimeBeforeFirstPayDaySeconds, values[2]),
        (MiscType::PayDayFrequencySeconds, values[3]),
        (MiscType::DelayBeforePayReevaluationSeconds, values[4]),
        (MiscType::MaxGoldPerTreasuryTile, values[5]),
    ] {
        let id = kind.value();
        kwd.vars.variables.insert(id, MiscVariable { variable_id: id, value: value as f32, ..MiscVariable::default() });
    }
    kwd
}

fn point((x, z): Point) -> String {
    format!("{x},{z}")
}

fn tile_of(position: [f32; 2]) -> String {
    point(position_tile(position).unwrap())
}

/// Тайл, состояние, долг unpaid/attempts/nextAttemptTime (- без него),
/// задача ТИП:<место>@<рабочая позиция>:walk|work или ~<цель блуждания>, затем $<золото>,
/// а со сценарием настроения ещё :m<счётчики гнева по причинам> (- без настроения).
fn describe(c: &WorldCreature, moody: bool) -> String {
    let job = if let Some(task) = c.research_work() {
        let mut job = format!("RESEARCH:{}", point(task.furniture_tile));
        if task.elapsed.is_some() || c.navigation().is_some() {
            let phase = if task.elapsed.is_some() { "work" } else { "walk" };
            job += &format!("@{:.4},{:.4}:{phase}", task.position[0], task.position[1]);
        }
        job
    } else if let Some(work) = c.pay_work() {
        let mut job = format!("COLLECT_PAY:{}", point(work.tile));
        if work.started || c.navigation().is_some() {
            let phase = if work.started { "work" } else { "walk" };
            job += &match work.work_position {
                Some([x, z]) => format!("@{x:.4},{z:.4}:{phase}"),
                None => format!("@-:{phase}"),
            };
        }
        job
    } else {
        c.navigation().map_or_else(|| "-".into(), |nav| format!("~{}", point(nav.target)))
    };
    let state = match c.ai_state() {
        Some(AiState::Idle) => "IDLE",
        Some(AiState::Work) => "WORK",
        Some(AiState::Eating) => "EATING",
        Some(AiState::Sleeping) => "SLEEPING",
        Some(AiState::Fight) => "FIGHT",
        Some(AiState::Flee) => "FLEE",
        Some(AiState::BackOff) => "BACK_OFF",
        Some(AiState::MeleeAttack) => "MELEE_ATTACK",
        Some(AiState::TellingOff) => "TELLING_OFF",
        Some(AiState::CallToArms) => "CALL_TO_ARMS",
Some(AiState::CallToArms) => "CALL_TO_ARMS",
        Some(AiState::Stunned) => "STUNNED",
Some(AiState::Stunned) => "STUNNED",
        Some(AiState::Chicken) => "CHICKEN",
        Some(AiState::Celebrating) => "CELEBRATING",
        Some(AiState::Dancing) => "DANCING",
        Some(AiState::HeroRecuperating) => "HERO_RECUPERATING",
        Some(AiState::CastSpell) => "CAST_SPELL",
        Some(AiState::Follow) => "FOLLOW",
        Some(AiState::CombatPit) => "COMBAT_PIT",
        Some(AiState::EnteringDungeon) => "ENTERING_DUNGEON",
        None => "-",
    };
    let owed = c.creature_pay().map_or_else(
        || "-".into(),
        |pay| format!("{}/{}/{:.4}", pay.unpaid, pay.attempts, pay.next_attempt_time),
    );
    let mut description = format!("{}:{state}:{owed}:{job}:${}", tile_of(c.pose.position), c.gold);
    if moody {
        let mood = c.mood().map_or_else(
            || "-".into(),
            |mood| mood.counters.map(|counter| counter.to_string()).join(","),
        );
        description += &format!(":m{mood}");
    }
    description
}

fn replay(fields: &[&str]) -> String {
    let kwd = fixture(fields);
    let ticks: u64 = fields[4].parse().unwrap();
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    let library_room = research(fields).then(|| world.tile(2, 2).unwrap().room_id.unwrap());
    if let Some(deposits) = fields.get(7).filter(|d| !d.is_empty()) {
        for deposit in deposits.split(';') {
            let (sum, at) = match deposit.split_once('@') {
                Some((sum, at)) => {
                    let (x, z) = at.split_once(',').unwrap();
                    (sum, Some((x.parse().unwrap(), z.parse().unwrap())))
                }
                None => (deposit, None),
            };
            world.add_gold(&kwd, 3, at, sum.parse().unwrap());
        }
    }
    let pay = world.creatures().next().unwrap().1.pay();
    let mut events = vec![format!("max={} pay={pay}", world.gold_max(3))];
    let mut simulation = LevelSimulation::new(&world, fields[1].parse().unwrap());
    let mut previous = String::new();
    let mut descriptions: Vec<String> = Vec::new();
    // Ровно `ticks` тактов логики: конец отрезка — на такте, а не после него
    let elapsed = Duration::from_nanos(ticks * 1_000_000_000 / 30);
    simulation.advance_to(&mut world, &kwd, elapsed, |tick, world| {
        if tick > ticks {
            return;
        }
        let mut state = format!("gold={} paydays={}", world.keeper(3).unwrap().gold(), world.pay_days(3));
        if world.treasuries().next().is_some() {
            let caps: Vec<_> = world.treasuries().map(|(_, t)| t.used_capacity().to_string()).collect();
            let mut piles: Vec<_> = world.treasuries().flat_map(|(_, t)| t.piles()).collect();
            piles.sort_by_key(|&((x, z), _)| (z, x));
            let piles: Vec<_> = piles.into_iter().map(|(tile, gold)| format!("{}:{gold}", point(tile))).collect();
            state += &format!(" cap={} piles={}", caps.join(","), piles.join("/"));
        }
        if let Some(room) = library_room {
            let known = world.keeper(3).unwrap().available_researchable(ResearchableType::Spell, 8).unwrap();
            let spell = if known.is_upgraded() { 2 } else { u8::from(known.is_discovered()) };
            state += &format!(" books={} spell={spell}", world.library(room).unwrap().used_capacity());
        }
        if state != previous {
            events.push(format!("{tick} {state}"));
            previous = state;
        }
        for (i, (_, c)) in world.creatures().enumerate() {
            let description = describe(c, fields.len() > 9);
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
    for line in include_str!("fixtures/pay.trace")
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
    assert!(differences.is_empty(), "Pay trace mismatches (Rust transitions)\n{}", differences.join("\n"));
}

#[test]
fn keepers_pay_their_creatures_like_java() {
    check("payday-");
}

#[test]
fn creatures_collect_pay_from_the_treasury_like_java() {
    check("collect-");
}

#[test]
fn unpaid_creatures_get_angry_like_java() {
    check("anger-pay-");
}
