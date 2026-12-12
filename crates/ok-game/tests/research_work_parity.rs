use std::time::Duration;

use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room, TileConstruction};
use ok_assets::kwd::catalog2::KeeperSpell;
use ok_assets::kwd::creatures::{
    animation_type, job_type, Creature, CreatureAttributes, JobPreference,
};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{CreatureThing, KeeperCreature, ObjectThing, Thing};
use ok_assets::kwd::variables::{ResearchOrder, ResearchOrderType};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::navigation::{JavaRandom, Point};
use ok_game::researchable::ResearchableType;
use ok_game::world::AiState;
use ok_game::World;

const TICK: f32 = 1.0 / 30.0;
const PLAYERS: [u8; 4] = [1, 2, 3, 4];

fn mesh(name: &str, frames: u32) -> Option<ArtResource> {
    Some(ArtResource {
        name: name.into(),
        flags: 0,
        type_raw: 0,
        r#type: Some(ArtResourceType::AnimatingMesh),
        sometimes_one: 0,
        start_af: None,
        end_af: None,
        unknown_n: None,
        data: ArtResourceData::AnimatingMesh {
            frames,
            fps: 25,
            start_dist: 0,
            end_dist: 0,
        },
    })
}

fn fixture(
    wall: bool,
    cost: i32,
    frames: u32,
    placements: &str,
    sight: f32,
    piles: Option<&str>,
    hunger: Option<&str>,
) -> KwdFile {
    // Голод: «сколько кур,раз в сколько секунд,кадров еды»; затем куры хранителя x,z
    let mut hunger_specs = hunger.map(|spec| spec.split(';'));
    let need: Option<Vec<&str>> = hunger_specs
        .as_mut()
        .map(|specs| specs.next().unwrap().split(',').collect());
    let chickens: Vec<&str> = hunger_specs.into_iter().flatten().collect();
    let library = Room {
        room_id: 6,
        terrain_id: 15,
        tile_construction: TileConstruction::Normal,
        flags: room_flag::BUILDABLE
            | room_flag::HAS_WALLS
            | room_flag::SPECIAL_TILES
            | room_flag::SPECIAL_WALLS,
        objects: [64, 0, 0, if wall { 58 } else { 0 }, 0, 0, 0, 0],
        ..Room::default()
    };
    let mut creature = Creature {
        creature_id: 1,
        attributes: CreatureAttributes {
            width: 0.75,
            hp: 100,
            speed: 2.0,
            research_per_second: 80,
            distance_can_see: sight,
            // Кучи золота в сценарии: исследователи носят до 100
            max_gold_held: if piles.is_some() { 100 } else { 0 },
            hunger_fill: need.as_ref().map_or(0, |need| need[0].parse().unwrap()),
            hunger_rate: need.as_ref().map_or(0.0, |need| need[1].parse().unwrap()),
            ..CreatureAttributes::default()
        },
        ..Creature::default()
    };
    creature.happy_jobs[0] = JobPreference {
        job_type: job_type::RESEARCH,
        chance: 100,
        ..JobPreference::default()
    };
    if frames > 0 {
        creature
            .animations
            .insert(animation_type::RESEARCHING, mesh("research-fixture", frames));
    }
    let eating_frames: u32 = need.as_ref().map_or(0, |need| need[2].parse().unwrap());
    if eating_frames > 0 {
        creature
            .animations
            .insert(animation_type::EATING, mesh("eating-fixture", eating_frames));
    }
    let mut kwd = KwdFile {
        level: Some(LevelInfo {
            ticks_per_sec: 30,
            ..LevelInfo::default()
        }),
        map: Some(GameMap {
            width: 7,
            height: 6,
            tiles: (0..6)
                .flat_map(|z| {
                    (0..7).map(move |x| Tile {
                        terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&z) {
                            15
                        } else if wall && (1..=3).contains(&x) && z == 0 {
                            2
                        } else if x == 0 || z == 0 || x == 6 || z == 5 {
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
                (2, terrain_flag::SOLID | terrain_flag::ALLOW_ROOM_WALLS),
                (3, terrain_flag::SOLID),
                (15, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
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
            .into(),
        ),
        rooms: Some([(6, library.clone())].into()),
        rooms_by_terrain_id: Some([(15, library)].into()),
        objects: Some(
            [
                (1, 0.0, object_flag::OBJECT_TYPE_GOLD),
                (4, 0.0, object_flag::OBJECT_TYPE_SPELL_BOOK),
                (58, 0.0, 0),
                (9, 0.0, object_flag::OBJECT_TYPE_FOOD),
                (58, 0.0, 0),
                (64, 0.5, 0),
            ]
            .map(|(object_id, width, flags)| {
                (
                    object_id,
                    GameObject {
                        object_id,
                        width,
                        flags,
                        // Курица смертна: без Health её не съесть
                        hp: if object_id == 9 { 10 } else { 0 },
                        ..GameObject::default()
                    },
                )
            })
            .into(),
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
        creatures: Some([(1, creature), (2, bystander())].into()),
        things: Some(
            placements
                .split(';')
                .map(|start| {
                    let neutral = start.strip_prefix('n');
                    let (x, z) = neutral.unwrap_or(start).split_once(',').unwrap();
                    let base = CreatureThing {
                        creature_id: if neutral.is_some() { 2 } else { 1 },
                        pos_x: x.parse().unwrap(),
                        pos_y: z.parse().unwrap(),
                        level: 1,
                        initial_health: 100,
                        ..CreatureThing::default()
                    };
                    match neutral {
                        Some(_) => Thing::NeutralCreature(base),
                        None => Thing::KeeperCreature(KeeperCreature {
                            player_id: 3,
                            base,
                            ..KeeperCreature::default()
                        }),
                    }
                })
                .chain(piles.into_iter().flat_map(|piles| piles.split(';')).map(|spec| {
                    let (tile, amount) = spec.split_once(':').unwrap();
                    let (x, z) = tile.split_once(',').unwrap();
                    Thing::Object(ObjectThing {
                        object_id: 1,
                        pos_x: x.parse().unwrap(),
                        pos_y: z.parse().unwrap(),
                        money_amount: amount.parse().unwrap(),
                        player_id: 2, // NEUTRAL_PLAYER_ID
                        ..ObjectThing::default()
                    })
                }))
                .chain(chickens.iter().map(|spec| {
                    let (x, z) = spec.split_once(',').unwrap();
                    Thing::Object(ObjectThing {
                        object_id: 9,
                        pos_x: x.parse().unwrap(),
                        pos_y: z.parse().unwrap(),
                        player_id: 3,
                        ..ObjectThing::default()
                    })
                }))
                .collect(),
        ),
        ..KwdFile::default()
    };
    kwd.vars.research_order = vec![ResearchOrder {
        r#type: ResearchOrderType::Spell as i32,
        type_id: 8,
        research_points: cost,
    }];
    kwd
}

/// Существо без профессий: нейтральный, которого может встретить исследователь.
fn bystander() -> Creature {
    Creature {
        creature_id: 2,
        attributes: CreatureAttributes {
            width: 0.75,
            hp: 100,
            speed: 2.0,
            ..CreatureAttributes::default()
        },
        ..Creature::default()
    }
}

fn point((x, z): Point) -> String {
    format!("{x},{z}")
}

fn replay(fields: &[&str]) -> String {
    let kwd = fixture(
        fields[2] == "wall",
        fields[3].parse().unwrap(),
        fields[4].parse().unwrap(),
        fields[5],
        fields.get(7).map_or(0.0, |sight| sight.parse().unwrap()),
        fields.get(8).copied().filter(|piles| !piles.is_empty()),
        fields.get(9).copied(),
    );
    let hunger = fields.len() > 9;
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    let mut simulation = LevelSimulation::new(&world, fields[1].parse().unwrap());
    let mut events = vec![format!(
        "rate={}",
        world.creatures().next().unwrap().1.research_per_tick
    )];
    let room = world.tile(2, 2).unwrap().room_id.unwrap();
    let mut previous = String::new();
    simulation.advance_to(&mut world, &kwd, Duration::from_secs(11), |tick, world| {
        let jobs = world
            .creatures()
            .map(|(_, c)| {
                if let Some(eat) = c.eat_work() {
                    let tile = format!("eat:{}", point(eat.tile));
                    if !eat.started && c.navigation().is_none() {
                        return tile;
                    }
                    // Съеденная другим курица ещё числится на тайле, но точного места у неё уже нет
                    let exact = world.object(eat.food).map_or_else(
                        || "@-".into(),
                        |food| format!("@{:.4},{:.4}", food.position[0], food.position[2]),
                    );
                    let phase = if eat.started { "work" } else { "walk" };
                    return format!("{tile}{exact}>{}:{phase}", point(eat.tile));
                }
                let Some(job) = c.research_work() else {
                    // Блуждание без задачи: цель пути
                    return c.navigation().map_or_else(|| "-".into(), |nav| format!("~{}", point(nav.target)));
                };
                let tile = point(job.furniture_tile);
                let phase = if job.elapsed.is_some() {
                    "work"
                } else if c.navigation().is_some() {
                    "walk"
                } else {
                    return tile;
                };
                format!(
                    "{tile}@{:.4},{:.4}>{}:{}",
                    job.position[0],
                    job.position[1],
                    point(job.face),
                    phase
                )
            })
            .collect::<Vec<_>>()
            .join("/");
        let keeper = world.keeper(3).unwrap();
        let known = keeper
            .available_researchable(ResearchableType::Spell, 8)
            .unwrap();
        let spell = if known.is_upgraded() {
            2
        } else {
            u8::from(known.is_discovered())
        };
        let books = world.library(room).unwrap().used_capacity();
        let mut state = format!("{jobs} books={books} spell={spell}");
        if fields[5].contains('n') {
            let owners: Vec<_> = world.creatures().map(|(_, c)| c.owner_id.to_string()).collect();
            state += &format!(" owners={}", owners.join(","));
        }
        if fields.len() > 8 && !fields[8].is_empty() {
            let gold: Vec<_> = world.creatures().map(|(_, c)| c.gold.to_string()).collect();
            let mut piles: Vec<_> = world
                .objects()
                .filter_map(|(_, o)| {
                    let amount = o.loose_gold?;
                    Some(format!("{}:{amount}", point(ok_game::movement::position_tile([o.position[0], o.position[2]])?)))
                })
                .collect();
            piles.sort();
            let piles = if piles.is_empty() { "-".into() } else { piles.join("/") };
            state += &format!(" gold={} piles={piles}", gold.join(","));
        }
        if hunger {
            let states: Vec<_> = world
                .creatures()
                .map(|(_, c)| match c.ai_state() {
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
                })
                .collect();
            let needs: Vec<_> = world
                .creatures()
                .map(|(_, c)| c.hunger().map_or_else(|| "-".into(), |h| h.amount_needed.to_string()))
                .collect();
            let mut food: Vec<_> = world
                .objects()
                .filter(|&(id, _)| world.is_food(&kwd, id))
                .filter_map(|(_, o)| ok_game::movement::position_tile([o.position[0], o.position[2]]).map(point))
                .collect();
            food.sort();
            let food = if food.is_empty() { "-".into() } else { food.join("/") };
            state += &format!(" ai={} hunger={} food={food}", states.join(","), needs.join(","));
        }
        if state != previous {
            let points = keeper
                .current_research()
                .map_or_else(|| "-".into(), |target| target.research().to_string());
            events.push(format!("{tick} {state} points={points}"));
            previous = state;
        }
    });
    events.join(";")
}

#[test]
fn creatures_find_reserve_walk_and_research_like_java() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/research_work.trace")
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let fields: Vec<_> = line.split('|').collect();
        let actual = replay(&fields);
        if actual != fields[6] {
            differences.push(format!("{} | {actual}", fields[0]));
        }
    }
    assert!(
        differences.is_empty(),
        "Assigned research trace mismatches (Rust transitions)\n{}",
        differences.join("\n")
    );
}

#[test]
fn ownership_change_invalidates_research_before_another_tick_of_work() {
    let kwd = fixture(false, 500, 0, "2,2", 0.0, None, None);
    let mut world = World::new(&kwd, &PLAYERS).unwrap();
    let mut rng = JavaRandom::new(18);
    for tick in 1..=60 {
        world.tick_research_logic(&kwd, f64::from(tick) / 30.0, TICK, &mut rng);
        world.tick_creature_steering(&kwd, 1.0 / 60.0);
        world.tick_creature_steering(&kwd, 1.0 / 60.0);
    }
    let current = |world: &World| {
        world
            .keeper(3)
            .unwrap()
            .current_research()
            .unwrap()
            .research()
    };
    let before = current(&world);
    assert!(before > 0);
    world.change_room_owner(&kwd, 2, 2, 4);
    world.tick_research_logic(&kwd, 61.0 / 30.0, TICK, &mut rng);
    let c = world.creatures().next().unwrap().1;
    // `unassingCurrentTask` не трогает Navigation: начатый подход к месту
    // доходит до конца уже без задачи, как в Java.
    assert!(c.research_work().is_none());
    assert_eq!(current(&world), before);
}
