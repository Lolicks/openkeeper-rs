//! Сверка Казино с Java-прогоном `CasinoParityTest` (fixtures/casino.trace):
//! азартный игрок (любимая работа DRINK, золото в руках) играет в Казино
//! (C на карте), первая же секунда игры бьёт джекпот (seed подобран так,
//! что оба генератора — FastMath в Java и общий комнатный в порту — дают
//! 42 на той же секунде: в Java перед броском chooseOnWeight (2 шага
//! nextDouble) и угол места (1 шаг nextFloat), в порту выбор скамьи
//! nextInt(1) и угол (по шагу)). Победитель празднует в `CELEBRATING`,
//! затем танцует в своей дискотеке (`DANCING`). Игрок стоит на тайле
//! скамьи с самого начала: порт считает интервал такта прибытия временем
//! игры (casino.rs `gamble_work_update`), а Java начинает `TaskComponent`
//! со следующего такта после `taskStarted`, поэтому старт с подхода
//! сдвинул бы джекпот на такт в порту. Гнев за просрочку выплаты в
//! поля трассы не входит, срок выплаты в сценарии не наступает.

use std::time::Duration;

use ok_assets::kwd::art::{art_resource_flag, ArtResource, ArtResourceData, ArtResourceType};
use ok_assets::kwd::catalog::{room_flag, Room, TileConstruction};
use ok_assets::kwd::creatures::{animation_type, creature_flag, job_type, Creature, CreatureAttributes, JobPreference};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
use ok_assets::kwd::variables::{MiscType, MiscVariable};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::movement::position_tile;
use ok_game::world::{AiState, CreatureCondition, WorldCreature};
use ok_game::World;

const PLAYERS: [u8; 4] = [1, 2, 3, 4];
const LAND: u8 = 1;
const ROCK: u8 = 3;
const CASINO: u8 = 15;

/// Значение `key` из спецификации типа `k=v,...`.
fn spec_value(spec: &str, key: &str, default: &str) -> String {
    spec.split(',')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == key)
        .map_or_else(|| default.to_string(), |(_, v)| v.to_string())
}

/// Тип существа из `k=v,...`, по умолчанию как в `CasinoParityTest.definition`.
fn definition(creature_id: i16, spec: &str) -> Creature {
    let values: std::collections::HashMap<&str, &str> =
        spec.split(',').filter(|pair| !pair.is_empty()).map(|pair| pair.split_once('=').unwrap()).collect();
    let get = |key: &str, default: &str| values.get(key).copied().unwrap_or(default).to_string();
    let mut flags = creature_flag::NOT_TRAIN_WHEN_IDLE | creature_flag::GENERATE_DEAD_BODY;
    for flag in get("flags", "").split('+') {
        match flag {
            "" => {}
            "flee" => flags |= creature_flag::ALWAYS_FLEE,
            "evil" => flags |= creature_flag::IS_EVIL,
            "good" => flags |= creature_flag::IS_GOOD,
            "horny" => flags |= creature_flag::IS_HORNY,
            "fearless" => flags |= creature_flag::IS_FEARLESS,
            "onlyhorny" => flags |= creature_flag::ONLY_ATTACKABLE_BY_HORNY,
            "nobody" => flags &= !creature_flag::GENERATE_DEAD_BODY,
            "worker" => flags |= creature_flag::IS_WORKER,
            other => panic!("неизвестный флаг {other}"),
        }
    }
    let fight_style = match get("style", "BLITZER").as_str() {
        "NON_FIGHTER" => 0,
        "BLITZER" => 1,
        "BLOCKER" => 2,
        "FLANKER" => 3,
        "SUPPORT" => 4,
        style => panic!("неизвестный стиль {style}"),
    };
    let fps: u32 = get("fps", "25").parse().unwrap();
    let art = |frames: u32, flags: u32, start_af: Option<u8>, end_af: Option<u8>| ArtResource {
        name: "swing".into(),
        flags,
        type_raw: 0,
        r#type: Some(ArtResourceType::AnimatingMesh),
        sometimes_one: 0,
        start_af,
        end_af,
        unknown_n: None,
        data: ArtResourceData::AnimatingMesh { frames, fps, start_dist: 0, end_dist: 0 },
    };
    let mut animations = std::collections::HashMap::new();
    if let Some(dance) = values.get("dance") {
        animations.insert(animation_type::DANCE, Some(art(dance.parse().unwrap(), 0, None, None)));
    }
    let frames: u32 = get("frames", "0").parse().unwrap();
    if frames > 0 {
        let start = values.get("start").map(|v| v.parse::<u8>().unwrap());
        let end = values.get("end").map(|v| v.parse::<u8>().unwrap());
        let mut art_flags = 0;
        if start.is_some() {
            art_flags |= art_resource_flag::HAS_START_ANIMATION;
        }
        if end.is_some() {
            art_flags |= art_resource_flag::HAS_END_ANIMATION;
        }
        if let Some(swipe) = values.get("swipe") {
            art_flags |= art_resource_flag::RANDOM_SWIPE;
            animations.insert(animation_type::SWIPE, Some(art(swipe.parse().unwrap(), 0, None, None)));
        }
        animations.insert(animation_type::MELEE_ATTACK, Some(art(frames, art_flags, start, end)));
    }
    let mut creature = Creature {
        creature_id,
        animations,
        flags,
        fight_style,
        melee_damage: get("dmg", "10").parse().unwrap(),
        melee_range: get("range", "1").parse().unwrap(),
        melee_recharge: get("recharge", "1").parse().unwrap(),
        shot_delay: get("delay", "0.2").parse().unwrap(),
        attributes: CreatureAttributes {
            width: get("width", "0.75").parse().unwrap(),
            hp: get("hp", "100").parse().unwrap(),
            speed: get("speed", "2").parse().unwrap(),
            run_speed: get("run", "3").parse().unwrap(),
            distance_can_see: get("see", "8").parse().unwrap(),
            distance_can_hear: get("hear", "8").parse().unwrap(),
            fear: get("fear", "0").parse().unwrap(),
            threat: get("threat", "0").parse().unwrap(),
            max_gold_held: get("maxgold", "0").parse().unwrap(),
            ..CreatureAttributes::default()
        },
        ..Creature::default()
    };
    if let Some(drink) = values.get("drink") {
        creature.happy_jobs[0] = JobPreference { job_type: job_type::DRINK, chance: drink.parse().unwrap(), ..JobPreference::default() };
    }
    creature
}

fn fixture(fields: &[&str]) -> KwdFile {
    let rows: Vec<&[u8]> = fields[2].split('/').map(str::as_bytes).collect();
    let (width, height) = (rows[0].len(), rows.len());
    let misc: Vec<i32> = fields[7].split(',').map(|v| v.parse().unwrap()).collect();
    // Казино (C): комната владельца 3; мебель пола — один вид объекта 32,
    // переключатель выплат заменяет первую деталь, остаётся одна скамья.
    let casino = Room {
        room_id: 15,
        name: "Casino".into(),
        terrain_id: CASINO,
        tile_construction: TileConstruction::Normal,
        flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE | room_flag::SPECIAL_TILES,
        objects: [32, 0, 0, 0, 0, 0, 0, 0],
        ..Room::default()
    };
    let type_specs: Vec<&str> = fields[6].split(';').collect();
    let mut kwd = KwdFile {
        level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
        map: Some(GameMap {
            width: width as u32,
            height: height as u32,
            tiles: rows
                .iter()
                .flat_map(|row| {
                    row.iter().map(|&c| Tile {
                        terrain_id: match c {
                            b'#' => ROCK,
                            b'C' => CASINO,
                            _ => LAND,
                        },
                        player_id: match c {
                            b'.' | b'C' => 3,
                            b',' => 4,
                            _ => 1,
                        },
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                })
                .collect(),
        }),
        terrain_tiles: Some(
            [
                (LAND, terrain_flag::OWNABLE),
                (ROCK, terrain_flag::SOLID),
                (CASINO, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
            .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
            .into(),
        ),
        rooms: Some([(15, casino.clone())].into()),
        rooms_by_terrain_id: Some([(CASINO, casino)].into()),
        creatures: Some(
            type_specs.iter().enumerate().map(|(i, spec)| ((i + 1) as i16, definition((i + 1) as i16, spec))).collect(),
        ),
        things: Some(
            fields[4]
                .split(';')
                .map(|start| {
                    let parts: Vec<&str> = start.split(':').collect();
                    let (x, y) = parts[1].split_once(',').unwrap();
                    let peaceful = parts.last() == Some(&"p");
                    let dying = parts.last() == Some(&"d");
                    let initial_health = parts
                        .get(3)
                        .filter(|hp| hp.bytes().all(|b| b.is_ascii_digit()))
                        .map_or(100, |hp| hp.parse().unwrap());
                    let mut flags = if peaceful { 0 } else { thing_creature_flag::WILL_FIGHT };
                    if dying {
                        flags |= thing_creature_flag::START_AS_DYING;
                    }
                    let creature_id: i16 = parts[2].parse().unwrap();
                    Thing::KeeperCreature(KeeperCreature {
                        player_id: parts[0].parse().unwrap(),
                        base: CreatureThing {
                            creature_id,
                            pos_x: x.parse().unwrap(),
                            pos_y: y.parse().unwrap(),
                            level: 1,
                            initial_health,
                            flags,
                            gold_held: spec_value(type_specs[(creature_id - 1) as usize], "goldheld", "0").parse().unwrap(),
                            ..CreatureThing::default()
                        },
                        ..KeeperCreature::default()
                    })
                })
                .collect(),
        ),
        ..KwdFile::default()
    };
    for (kind, value) in [
        (MiscType::CreatureCriticalHealthPercentageOfMax, misc[0]),
        (MiscType::ImpIdleDelayBeforeReevaluationSeconds, misc[1]),
        (MiscType::CreatureDyingStateDurationSeconds, misc[2]),
        (MiscType::BackOffMinimumDurationSeconds, misc[3]),
        (MiscType::BackOffMaximumDurationSeconds, misc[4]),
        (MiscType::GamblingModifyCreatureMoneySmilesPerSecond, misc[5]),
        (MiscType::GamblingModifyCreatureMoneyMoneyPerSecond, misc[6]),
        (MiscType::GamblingModifyCreatureAngerSmilesPerSecond, misc[7]),
        (MiscType::GamblingModifyCreatureAngerMoneyPerSecond, misc[8]),
        (MiscType::GamblingCreatureJackpotChanceSmilesPerSecond, misc[9]),
        (MiscType::GamblingCreatureJackpotChanceMoneyPerSecond, misc[10]),
        (MiscType::GamblingJackpotBasicAmount, misc[11]),
        (MiscType::GamblingJackpotPayTimeLimit, misc[12]),
        (MiscType::GamblingJackpotPayTimeLimitMissedAngerPercentageModifier, misc[13]),
        (MiscType::MaxGoldPileOutsideTreasury, 5000),
        // Трасса снята на Java-наборе без DeathSystem: труп не исчезает.
        (MiscType::DeadBodyDiesAfterSeconds, 100_000),
    ] {
        let variable_id = kind.value();
        kwd.vars.variables.insert(variable_id, MiscVariable { variable_id, value: value as f32, ..MiscVariable::default() });
    }
    kwd
}

/// Тайл, состояние (DEAD у трупа, UNCONSCIOUS без сознания), t<номер цели атаки>, hp<здоровье>, ~<цель пути> и
/// b<проверки страха>, когда у существа уже есть `BackOff`.
fn describe(world: &World, c: &WorldCreature) -> String {
    let (x, y) = position_tile(c.pose.position).unwrap();
    let state = match c.ai_state() {
        _ if c.condition == CreatureCondition::Dead => "DEAD",
        _ if c.condition == CreatureCondition::Unconscious => "UNCONSCIOUS",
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
        Some(AiState::Stunned) => "STUNNED",
        Some(AiState::Chicken) => "CHICKEN",
        Some(AiState::Celebrating) => "CELEBRATING",
        Some(AiState::Dancing) => "DANCING",
        Some(AiState::HeroRecuperating) => "HERO_RECUPERATING",
        Some(AiState::CastSpell) => "CAST_SPELL",
        Some(AiState::Follow) => "FOLLOW",
        Some(AiState::CombatPit) => "COMBAT_PIT",
        Some(AiState::EnteringDungeon) => "ENTERING_DUNGEON",
        Some(AiState::Wander) => "WANDER",
        None => "null",
    };
    let target = c.attack_target().map_or_else(
        || "-".into(),
        |target| world.creatures().position(|(id, _)| id == target).unwrap().to_string(),
    );
    let hp = c.health.map_or_else(|| "-".into(), |health| health.current.to_string());
    let nav = c.navigation().map_or_else(|| "-".into(), |nav| format!("~{},{}", nav.target.0, nav.target.1));
    let back_off = c.back_off().map_or_else(String::new, |b| format!(":b{}", b.over_threat_checks));
    format!("{x},{y}:{state}:t{target}:hp{hp}:{nav}{back_off}")
}

fn replay(fields: &[&str]) -> String {
    let kwd = fixture(fields);
    let ticks: u64 = fields[3].parse().unwrap();
    let seed: i64 = fields[1].parse().unwrap();
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    world.set_fast_math_seed(seed);
    let mut simulation = LevelSimulation::new(&world, seed);
    let mut events = Vec::new();
    let mut descriptions: Vec<String> = Vec::new();
    // Ровно `ticks` тактов логики: конец отрезка — на такте, а не после него
    let elapsed = Duration::from_nanos(ticks * 1_000_000_000 / 30);
    simulation.advance_to(&mut world, &kwd, elapsed, |tick, world| {
        if tick > ticks {
            return;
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

#[test]
fn gambler_hits_jackpot_celebrates_and_dances_like_java() {
    let mut differences = Vec::new();
    let mut checked = 0;
    for line in include_str!("fixtures/casino.trace")
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#') && s.starts_with("casino-"))
    {
        let fields: Vec<_> = line.split('|').collect();
        let actual = replay(&fields);
        checked += 1;
        if actual != fields[5] {
            differences.push(format!("{} | {actual}", fields[0]));
        }
    }
    assert!(checked > 0, "нет сценариев casino-");
    assert!(differences.is_empty(), "Casino trace mismatches (Rust transitions)\n{}", differences.join("\n"));
}
