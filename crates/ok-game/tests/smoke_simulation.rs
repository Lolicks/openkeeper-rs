//! Сквозной дымовой прогон симуляции уровня на синтетическом мире.
//!
//! Реальных DK2-ассетов в CI нет (см. `.github/workflows/build.yml`:
//! только checkout/toolchain/cache, ни секретов, ни скачивания DK2),
//! поэтому мир собирается в коде по образцу остальных parity-фикстур:
//! карта с комнатами, существами разных типов и компьютерным
//! хранителем, затем [`LevelSimulation`] тикает полную игровую логику
//! (`tick_level_logic` + руление) на 180 секунд игрового времени.
//! Условие прогона — не паника, не зависание и отсутствие невозможных
//! состояний существ; семантические трассы здесь не сверяются (это
//! делают `*_parity.rs`).

use std::collections::BTreeSet;
use std::time::Duration;

use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
use ok_assets::kwd::catalog::{object_flag, room_flag, Ai, GameObject, Player, Room, TileConstruction};
use ok_assets::kwd::catalog2::{
    creature_spell_flag, CreatureSpell as CatalogSpell, KeeperSpell, Shot, ShotCollideType,
    ShotDamageType, ShotProcessType,
};
use ok_assets::kwd::creatures::{
    animation_type, creature_flag, job_type, Creature, CreatureAttributes, CreatureSpellSlot,
    JobPreference,
};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::things::{
    thing_creature_flag, CreatureThing, DeadBody, GoodCreature, HeroParty, KeeperCreature, Thing,
};
use ok_assets::kwd::variables::{
    Availability, AvailabilityType, AvailabilityValue, MiscType, MiscVariable, ResearchOrder,
    ResearchOrderType,
};
use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::movement::position_tile;
use ok_game::world::CreatureCondition;
use ok_game::World;

const SEED: i64 = 0x5EED;
const WIDTH: u16 = 36;
const HEIGHT: u16 = 22;
const TICKS_PER_SEC: u64 = 30;
/// 180 секунд игрового времени при 30 Гц — 5400 тактов логики.
const LOGIC_TICKS: u64 = 180 * TICKS_PER_SEC;

const LAND: u8 = 1;
const ROCK: u8 = 3;
const T_TREASURY: u8 = 20;
const T_LAIR: u8 = 21;
const T_PORTAL: u8 = 22;
const T_LIBRARY: u8 = 23;
const T_TRAINING: u8 = 24;
const T_PRISON: u8 = 25;
const T_TEMPLE: u8 = 26;
const T_GRAVEYARD: u8 = 27;
const T_CASINO: u8 = 28;
const T_HEART: u8 = 29;

/// Каталожные id комнат (Java `KeeperAiSystem.ROOM_*`).
const ROOM_TREASURY: u8 = 1;
const ROOM_LAIR: u8 = 2;
const ROOM_PORTAL: u8 = 3;
const ROOM_LIBRARY: u8 = 6;
const ROOM_TRAINING: u8 = 7;
const ROOM_PRISON: u8 = 11;
const ROOM_TEMPLE: u8 = 13;
const ROOM_GRAVEYARD: u8 = 14;
const ROOM_CASINO: u8 = 15;
const ROOM_HEART: u8 = 5;

const ATTACK_SPELL: u8 = 10;
const HEAL_SPELL: u8 = 20;
const ALT_HEAL: u8 = 2;

fn mesh(frames: u32) -> Option<ArtResource> {
    Some(ArtResource {
        name: "smoke-fixture".into(),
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

fn job(job_type: u32, chance: u8) -> JobPreference {
    JobPreference { job_type, chance, ..JobPreference::default() }
}

fn base_attributes(hp: u16) -> CreatureAttributes {
    CreatureAttributes {
        width: 0.75,
        height: 0.75,
        hp,
        speed: 2.0,
        run_speed: 3.0,
        distance_can_see: 8.0,
        distance_can_hear: 8.0,
        exp_for_next_level: 100,
        exp_per_second: 1,
        exp_per_second_training: 10,
        ..CreatureAttributes::default()
    }
}

/// Тип 1 — рабочий-исследователь: библиотека, храм, жалованье, труп для склепа.
fn worker() -> Creature {
    let mut creature = Creature {
        creature_id: 1,
        lair_object_id: 100,
        flags: creature_flag::IS_WORKER | creature_flag::GENERATE_DEAD_BODY,
        happy_jobs: [job(job_type::RESEARCH, 100), job(job_type::PRAY, 50), JobPreference::default()],
        attributes: CreatureAttributes {
            research_per_second: 80,
            pay: 10,
            max_gold_held: 1000,
            mana_gen_prayer: 12,
            decompose_value: 5,
            ..base_attributes(100)
        },
        ..Creature::default()
    };
    creature.animations.insert(animation_type::RESEARCHING, mesh(30));
    creature.animations.insert(animation_type::PRAYING, mesh(30));
    creature
}

/// Тип 2 — боец: тренировка и казино (танец), нейтральный противник.
fn fighter() -> Creature {
    let mut creature = Creature {
        creature_id: 2,
        flags: creature_flag::GENERATE_DEAD_BODY | creature_flag::NOT_TRAIN_WHEN_IDLE,
        fight_style: 1, // BLITZER
        melee_damage: 10,
        melee_range: 1.0,
        melee_recharge: 1.0,
        happy_jobs: [job(job_type::TRAIN, 100), JobPreference::default(), JobPreference::default()],
        attributes: CreatureAttributes { pay: 10, max_gold_held: 1000, ..base_attributes(100) },
        ..Creature::default()
    };
    creature.animations.insert(animation_type::MELEE_ATTACK, mesh(10));
    creature.animations.insert(animation_type::TRAINING, mesh(10));
    creature.animations.insert(animation_type::DANCE, mesh(10));
    creature
}

/// Тип 3 — заклинатель поддержки: лечение с 1 уровня, атака с 3-го.
fn caster() -> Creature {
    let mut creature = Creature {
        creature_id: 3,
        flags: creature_flag::GENERATE_DEAD_BODY,
        fight_style: 4, // SUPPORT
        melee_damage: 5,
        melee_range: 1.0,
        melee_recharge: 1.0,
        spells: vec![
            CreatureSpellSlot {
                creature_spell_id: HEAL_SPELL,
                level_available: 1,
                ..CreatureSpellSlot::default()
            },
            CreatureSpellSlot {
                creature_spell_id: ATTACK_SPELL,
                level_available: 3,
                shot_delay: 0.5,
                ..CreatureSpellSlot::default()
            },
        ],
        happy_jobs: [job(job_type::RESEARCH, 100), JobPreference::default(), JobPreference::default()],
        attributes: CreatureAttributes {
            research_per_second: 80,
            distance_can_see: 10.0,
            distance_can_hear: 10.0,
            ..base_attributes(100)
        },
        ..Creature::default()
    };
    creature.animations.insert(animation_type::RESEARCHING, mesh(30));
    creature.animations.insert(animation_type::MELEE_ATTACK, mesh(10));
    creature
}

/// Тип 4 — герой (игрок 1): крепкий, без мирных работ.
fn hero() -> Creature {
    let mut creature = Creature {
        creature_id: 4,
        flags: creature_flag::IS_GOOD | creature_flag::GENERATE_DEAD_BODY,
        fight_style: 1,
        melee_damage: 15,
        melee_range: 1.0,
        melee_recharge: 1.0,
        attributes: base_attributes(200),
        ..Creature::default()
    };
    creature.animations.insert(animation_type::MELEE_ATTACK, mesh(10));
    creature
}

/// Тип 5 — вампир, которого поднимает кладбище.
fn vampire() -> Creature {
    Creature {
        creature_id: 5,
        flags: creature_flag::CAN_BE_RESURECTED,
        fight_style: 1,
        melee_damage: 10,
        melee_range: 1.0,
        melee_recharge: 1.0,
        attributes: base_attributes(100),
        ..Creature::default()
    }
}

fn room(
    room_id: u8,
    name: &str,
    terrain_id: u8,
    tile_construction: TileConstruction,
    flags: u32,
    objects: [u8; 8],
) -> Room {
    Room {
        room_id,
        name: name.into(),
        terrain_id,
        tile_construction,
        flags,
        objects,
        ..Room::default()
    }
}

fn keeper_creature(player_id: u8, creature_id: i16, x: i32, z: i32, level: u8) -> Thing {
    Thing::KeeperCreature(KeeperCreature {
        player_id,
        base: CreatureThing {
            creature_id,
            pos_x: x,
            pos_y: z,
            level,
            initial_health: 100,
            flags: thing_creature_flag::WILL_FIGHT,
            ..CreatureThing::default()
        },
        ..KeeperCreature::default()
    })
}

fn fixture() -> KwdFile {
    // Прямоугольники комнат (включительно): (x0, z0, x1, z1).
    let rects: [(u16, u16, u16, u16, u8); 10] = [
        (1, 1, 4, 4, T_TREASURY),
        (6, 1, 9, 4, T_LAIR),
        (11, 1, 14, 4, T_LIBRARY),
        (16, 1, 19, 4, T_TRAINING),
        (21, 1, 23, 3, T_PORTAL),
        (28, 1, 32, 5, T_HEART),
        (1, 6, 4, 9, T_TEMPLE),
        (6, 6, 9, 9, T_CASINO),
        (11, 6, 14, 9, T_PRISON),
        (16, 6, 19, 9, T_GRAVEYARD),
    ];
    let terrain_of = |x: u16, z: u16| {
        if x == 0 || z == 0 || x == WIDTH - 1 || z == HEIGHT - 1 {
            ROCK
        } else if let Some(&(_, _, _, _, terrain)) =
            rects.iter().find(|&&(x0, z0, x1, z1, _)| (x0..=x1).contains(&x) && (z0..=z1).contains(&z))
        {
            terrain
        } else {
            LAND
        }
    };
    let owner_of = |x: u16, z: u16| {
        if terrain_of(x, z) == ROCK {
            0
        } else if (26..=34).contains(&x) && (1..=7).contains(&z) {
            4 // земля компьютерного хранителя вокруг его Сердца
        } else if (26..=34).contains(&x) && (14..=20).contains(&z) {
            1 // угол героя
        } else {
            3
        }
    };

    let rooms = [
        room(ROOM_TREASURY, "Treasury", T_TREASURY, TileConstruction::Normal,
             room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE, [0; 8]),
        room(ROOM_LAIR, "Lair", T_LAIR, TileConstruction::Normal,
             room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE, [0; 8]),
        room(ROOM_PORTAL, "Portal", T_PORTAL, TileConstruction::ThreeByThree,
             room_flag::PLACEABLE_ON_LAND, [0; 8]),
        room(ROOM_LIBRARY, "Library", T_LIBRARY, TileConstruction::Normal,
             room_flag::BUILDABLE | room_flag::HAS_WALLS | room_flag::SPECIAL_TILES | room_flag::SPECIAL_WALLS,
             [64, 0, 0, 0, 0, 0, 0, 0]),
        room(ROOM_TRAINING, "Training Room", T_TRAINING, TileConstruction::Normal,
             room_flag::BUILDABLE | room_flag::SPECIAL_TILES, [30, 0, 0, 0, 0, 0, 0, 0]),
        room(ROOM_TEMPLE, "Temple", T_TEMPLE, TileConstruction::DoubleQuad,
             room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE, [0; 8]),
        room(ROOM_CASINO, "Casino", T_CASINO, TileConstruction::Normal,
             room_flag::BUILDABLE | room_flag::SPECIAL_TILES, [32, 0, 0, 0, 0, 0, 0, 0]),
        room(ROOM_PRISON, "Prison", T_PRISON, TileConstruction::Normal,
             room_flag::BUILDABLE | room_flag::SPECIAL_TILES, [0; 8]),
        Room { created_creature_id: 5, ..room(ROOM_GRAVEYARD, "Graveyard", T_GRAVEYARD, TileConstruction::Normal,
             room_flag::BUILDABLE | room_flag::SPECIAL_TILES, [0; 8]) },
        room(ROOM_HEART, "Dungeon Heart", T_HEART, TileConstruction::FiveByFiveRotated,
             room_flag::SPECIAL_TILES, [0; 8]),
    ];

    let attack_spell = CatalogSpell {
        creature_spell_id: ATTACK_SPELL,
        range: 6.0,
        flags: creature_spell_flag::IS_ATTACKING,
        combat_points: 5,
        recharge_time: 8.0,
        shot_type_id: 1,
        shot_data1: 15,
        ..CatalogSpell::default()
    };
    let heal_spell = CatalogSpell {
        creature_spell_id: HEAL_SPELL,
        range: 6.0,
        flags: creature_spell_flag::CREATURE | creature_spell_flag::CAST_ON_OTHERS,
        recharge_time: 4.0,
        shot_type_id: 2,
        shot_data1: 30,
        alternative_shot: ALT_HEAL,
        ..CatalogSpell::default()
    };
    let attack_shot = Shot {
        shot_id: 1,
        flags: ok_assets::kwd::catalog2::shot_flag::MOVE_TOWARDS_TARGET,
        speed: 2.0,
        health: 10,
        collide_type: ShotCollideType::EnemyCreatures.value(),
        damage_type: ShotDamageType::HitThing.value(),
        ..Shot::default()
    };
    let mut heal_shot = Shot {
        shot_id: 2,
        health: 5,
        collide_type: ShotCollideType::OwnCreatures.value(),
        damage_type: ShotDamageType::None.value(),
        ..Shot::default()
    };
    heal_shot.process_type = ShotProcessType::ModifyHealth.value();

    let mut kwd = KwdFile {
        level: Some(LevelInfo { ticks_per_sec: TICKS_PER_SEC as u16, ..LevelInfo::default() }),
        map: Some(GameMap {
            width: u32::from(WIDTH),
            height: u32::from(HEIGHT),
            tiles: (0..HEIGHT)
                .flat_map(|z| {
                    (0..WIDTH).map(move |x| Tile {
                        terrain_id: terrain_of(x, z),
                        player_id: owner_of(x, z),
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                })
                .collect(),
        }),
        terrain_tiles: Some(
            [
                (LAND, terrain_flag::OWNABLE),
                (ROCK, terrain_flag::SOLID | terrain_flag::TAGGABLE),
                (T_TREASURY, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_LAIR, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_PORTAL, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_LIBRARY, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_TRAINING, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_PRISON, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_TEMPLE, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_GRAVEYARD, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_CASINO, terrain_flag::ROOM | terrain_flag::OWNABLE),
                (T_HEART, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ]
            .into_iter()
            .map(|(terrain_id, flags)| {
                (terrain_id, Terrain { terrain_id, flags, starting_health: 100, max_health: 100, ..Terrain::default() })
            })
            .collect(),
        ),
        rooms: Some(rooms.iter().map(|room| (room.room_id, room.clone())).collect()),
        rooms_by_terrain_id: Some(rooms.iter().map(|room| (room.terrain_id, room.clone())).collect()),
        objects: Some(
            [
                (1, 0.0, object_flag::OBJECT_TYPE_GOLD),
                (4, 0.0, object_flag::OBJECT_TYPE_SPELL_BOOK),
                (30, 0.0, 0),
                (32, 0.0, 0),
                (64, 0.5, 0),
                (100, 0.0, 0),
            ]
            .into_iter()
            .map(|(object_id, width, flags)| {
                let mut object = GameObject { object_id, width, flags, ..GameObject::default() };
                if object_id == 30 {
                    // Манекен тренировки: ресурс отката, как в фикстуре `training.rs`.
                    object.additional_resources = vec![ArtResource {
                        name: "dummy-recoil".into(),
                        flags: 0,
                        type_raw: 6,
                        r#type: Some(ArtResourceType::AnimatingMesh),
                        sometimes_one: 0,
                        start_af: None,
                        end_af: None,
                        unknown_n: None,
                        data: ArtResourceData::AnimatingMesh { frames: 10, fps: 10, start_dist: 0, end_dist: 0 },
                    }];
                }
                (object_id, object)
            })
            .collect(),
        ),
        keeper_spells: Some([(8, KeeperSpell { keeper_spell_id: 8, bonus_r_time: 1, ..KeeperSpell::default() })].into()),
        creatures: Some([(1, worker()), (2, fighter()), (3, caster()), (4, hero()), (5, vampire())].into()),
        creature_spells: Some([(ATTACK_SPELL, attack_spell), (HEAL_SPELL, heal_spell)].into()),
        shots: Some([(1, attack_shot), (2, heal_shot)].into()),
        players: Some(
            [
                (1, Player { player_id: 1, starting_gold: 3000, ..Player::default() }),
                (3, Player { player_id: 3, starting_gold: 10000, ..Player::default() }),
                (
                    4,
                    Player {
                        player_id: 4,
                        ai: true,
                        starting_gold: 10000,
                        ai_attributes: Ai {
                            speed: 1,
                            default_size: 25,
                            imps_to_tiles_ratio: 15,
                            maximum_number_of_imps: 20,
                            mine_gold_until_gold_held_is_greater_than: 9000,
                            openness: 50,
                            build_area_end_x: 34,
                            build_area_end_y: 20,
                            ..Ai::default()
                        },
                        ..Player::default()
                    },
                ),
            ]
            .into(),
        ),
        things: Some(vec![
            keeper_creature(3, 1, 12, 2, 1),  // библиотекарь
            keeper_creature(3, 1, 2, 7, 1),    // храм
            keeper_creature(3, 2, 17, 2, 1),   // тренировка
            keeper_creature(3, 2, 7, 7, 1),    // казино
            keeper_creature(3, 3, 13, 2, 3),   // заклинатель 3 уровня в библиотеке
            keeper_creature(4, 2, 30, 3, 1),   // боец компьютерного хранителя
            keeper_creature(4, 1, 29, 2, 1),   // рабочий компьютерного хранителя
            Thing::NeutralCreature(CreatureThing {
                creature_id: 2,
                pos_x: 12,
                pos_y: 7,
                level: 1,
                initial_health: 100,
                flags: thing_creature_flag::WILL_FIGHT,
                ..CreatureThing::default()
            }), // нейтрал в тюрьме — цель заклинаний и боя
            Thing::GoodCreature(GoodCreature {
                base: CreatureThing {
                    creature_id: 4,
                    pos_x: 30,
                    pos_y: 17,
                    level: 5,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..GoodCreature::default()
            }), // одиночный герой игрока 1
            Thing::DeadBody(DeadBody {
                pos_x: 17,
                pos_y: 7,
                pos_z: 0,
                gold_held: 0,
                creature_id: 1,
                player_id: 3,
            }), // тело на кладбище — кандидат на вампира
            Thing::HeroParty(HeroParty {
                name: "Smoke Party".into(),
                id: 7,
                hero_party_members: vec![GoodCreature {
                    base: CreatureThing {
                        creature_id: 4,
                        pos_x: 31,
                        pos_y: 17,
                        level: 5,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..GoodCreature::default()
                }],
                ..HeroParty::default()
            }),
        ]),
        ..KwdFile::default()
    };
    kwd.vars.research_order = vec![ResearchOrder {
        r#type: ResearchOrderType::Spell as i32,
        type_id: 8,
        research_points: 1000,
    }];
    for player_id in [3u16, 4] {
        for room_id in [ROOM_TREASURY, ROOM_LAIR, ROOM_LIBRARY, ROOM_TRAINING, ROOM_TEMPLE, ROOM_CASINO, ROOM_PRISON, ROOM_GRAVEYARD] {
            kwd.vars.availabilities.push(Availability {
                r#type: AvailabilityType::Room as u16,
                player_id,
                type_id: i32::from(room_id),
                value: AvailabilityValue::Available as i32,
            });
        }
    }
    for (kind, value) in [
        (MiscType::MaxGoldPerTreasuryTile, 1000),
        (MiscType::TimeBeforeFirstPayDaySeconds, 30),
        (MiscType::PayDayFrequencySeconds, 60),
        (MiscType::DelayBeforePayReevaluationSeconds, 5),
        (MiscType::CreatureCriticalHealthPercentageOfMax, 20),
        (MiscType::CreatureDyingStateDurationSeconds, 1000),
        (MiscType::DeadBodyDiesAfterSeconds, 1),
        (MiscType::DecomposeValueNeededForVampire, 5),
    ] {
        let variable_id = kind.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable { variable_id, value: value as f32, ..MiscVariable::default() },
        );
    }
    kwd
}

/// Центры прямоугольников комнат из [`fixture`]: (имя, x, z).
const ROOM_CENTRES: [(&str, u16, u16); 10] = [
    ("treasury", 2, 2),
    ("lair", 7, 2),
    ("library", 12, 2),
    ("training", 17, 2),
    ("portal", 22, 2),
    ("heart", 30, 3),
    ("temple", 2, 7),
    ("casino", 7, 7),
    ("prison", 12, 7),
    ("graveyard", 17, 7),
];

#[test]
fn synthetic_level_survives_sustained_simulation() {
    let kwd = fixture();
    let mut world = World::new(&kwd, &[1, 2, 3, 4]).expect("synthetic world builds");

    // Все комнаты из задания на месте и являются разными инстансами.
    let room_instances: BTreeSet<u32> = ROOM_CENTRES
        .iter()
        .map(|(name, x, z)| {
            world
                .tile(*x, *z)
                .and_then(|tile| tile.room_id)
                .unwrap_or_else(|| panic!("комната {name} в ({x},{z}) не загружена"))
        })
        .collect();
    assert_eq!(room_instances.len(), ROOM_CENTRES.len(), "каждая комната — отдельный инстанс");

    // Компьютерный хранитель присутствует: игрок 4 помечен AI в каталоге,
    // а его Сердце загружено (без него `tick_keeper_ai` пропускает ход).
    let ai_keeper = world.keeper(4).expect("AI keeper");
    assert!(ai_keeper.player().is_some_and(|player| player.ai), "игрок 4 — компьютерный");
    assert_eq!(ai_keeper.dungeon_heart_location(), Some((30, 3)), "Сердце AI загружено");
    assert!(world.keeper(3).is_some_and(|keeper| !keeper.is_destroyed()));

    // Существа всех типов на месте до старта: рабочий, боец, заклинатель
    // с непустым журналом заклинаний, герой игрока 1 и партия героев.
    let kinds: BTreeSet<i16> = world.creatures().map(|(_, c)| c.creature_id).collect();
    for kind in [1, 2, 3, 4] {
        assert!(kinds.contains(&kind), "нет существа типа {kind} в стартовом мире");
    }
    assert!(
        world.creatures().any(|(_, c)| c.creature_id == 3),
        "заклинатель на месте"
    );
    // Журнал заклинаний мира наружу не виден (приватный тип), поэтому
    // проверяем каталог: у типа 3 два слота, доступные на его уровне 3.
    let caster_def = &kwd.creatures.as_ref().expect("creature catalog")[&3];
    assert_eq!(caster_def.spells.len(), 2, "у заклинателя два заклинания в каталоге");
    assert!(world.creatures().any(|(_, c)| c.owner_id == 1 && c.creature_id == 4), "герой игрока 1 на месте");
    assert!(world.creatures().any(|(_, c)| c.owner_id == 4), "у AI-хранителя есть существа");
    assert_eq!(world.hero_parties().len(), 1, "партия героев загружена");
    assert_eq!(world.hero_parties()[0].member_count, 1);

    world.add_gold(&kwd, 3, None, 10_000);
    world.add_gold(&kwd, 4, None, 10_000);
    world.set_fast_math_seed(SEED);
    let mut simulation = LevelSimulation::new(&world, SEED);

    let mut logic_ticks = 0u64;
    simulation.advance_to(
        &mut world,
        &kwd,
        Duration::from_nanos(LOGIC_TICKS * 1_000_000_000 / TICKS_PER_SEC),
        |tick, world| {
            logic_ticks += 1;
            if tick % TICKS_PER_SEC != 0 {
                return;
            }
            for (_, creature) in world.creatures() {
                let [x, _, z] = creature.position();
                assert!(x.is_finite() && z.is_finite(), "неконечная позиция существа типа {}", creature.creature_id);
                assert!(
                    position_tile([x, z]).is_some(),
                    "существо типа {} вышло за карту: ({x},{z}) на такте {tick}",
                    creature.creature_id
                );
                if let Some(health) = creature.health {
                    assert!(health.maximum > 0, "здоровье существа типа {} без максимума", creature.creature_id);
                    assert!(health.current >= 0, "отрицательное здоровье существа типа {}", creature.creature_id);
                }
                if creature.condition != CreatureCondition::Dead {
                    assert!(
                        creature.health.is_some(),
                        "живое существо типа {} без здоровья на такте {tick}",
                        creature.creature_id
                    );
                }
            }
        },
    );
    assert!(logic_ticks >= LOGIC_TICKS, "логика прокрутилась не полностью: {logic_ticks} < {LOGIC_TICKS}");
    assert!(world.creatures().count() >= 3, "мир опустел за время прогона");
    assert!(
        world.keeper(4).is_some_and(|keeper| keeper.dungeon_heart_location() == Some((30, 3))),
        "Сердце AI пережило прогон"
    );
}
