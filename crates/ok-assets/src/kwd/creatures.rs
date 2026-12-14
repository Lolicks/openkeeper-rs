//! Порт `Creature` (`toniarts.openkeeper.tools.convert.map.Creature`):
//! каталог Creatures.kwd — самая большая структура данных игры.
//!
//! Запись: 5536 байт (стандарт) или 5624 (расширенный формат).
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
#![allow(clippy::field_reassign_with_default)]

use std::collections::HashMap;

use super::art::{read_art_resource, read_light, ArtResource, Light};
use super::catalog::Material;
use super::{check_offset, KwdError, KwdHeader};
use crate::bytes::{java_trim, ByteReader};

/// Порт `Creature.AnimationType` — 48 значений, индексы = порядку enum.
pub mod animation_type {
    pub const WALK: u8 = 0;
    pub const RUN: u8 = 1;
    pub const BACK_OFF: u8 = 2;
    pub const STAND_STILL: u8 = 3;
    pub const STEALTH_WALK: u8 = 4;
    pub const DEATH_POSE: u8 = 5;
    pub const RECOIL_FORWARDS: u8 = 6;
    pub const RECOIL_BACKWARDS: u8 = 7;
    pub const FALLBACK: u8 = 8;
    pub const MELEE_ATTACK: u8 = 9;
    pub const CAST_SPELL: u8 = 10;
    pub const GET_UP: u8 = 11;
    pub const IDLE_1: u8 = 12;
    pub const IDLE_2: u8 = 13;
    pub const DIE: u8 = 14;
    pub const HAPPY: u8 = 15;
    pub const ANGRY: u8 = 16;
    pub const STUNNED: u8 = 17;
    pub const IN_HAND: u8 = 18;
    pub const DANCE: u8 = 19;
    pub const DRUNK: u8 = 20;
    pub const ENTRANCE: u8 = 21;
    pub const SLEEPING: u8 = 22;
    pub const EATING: u8 = 23;
    pub const RESEARCHING: u8 = 24;
    pub const MANUFACTURING: u8 = 25;
    pub const TRAINING: u8 = 26;
    pub const DRINKING: u8 = 27;
    pub const PRAYING: u8 = 28;
    pub const TORTURED_WHEEL: u8 = 29;
    pub const TORTURED_CHAIR: u8 = 30;
    pub const TORTURED_CHAIR_SKELETON: u8 = 31;
    pub const SPECIAL_1: u8 = 32;
    pub const SPECIAL_2: u8 = 33;
    pub const DRUNKED_WALK: u8 = 34;
    pub const DRUNKED_IDLE: u8 = 35;
    pub const DRAGGED: u8 = 36;
    pub const DIG: u8 = 37;
    pub const SWIPE: u8 = 38;
    pub const IDLE_3: u8 = 39;
    pub const IDLE_4: u8 = 40;
    pub const IDLE_3_1: u8 = 41;
    pub const IDLE_4_1: u8 = 42;
    pub const ROAR: u8 = 43;
    pub const NULL_1: u8 = 44;
    pub const NULL_2: u8 = 45;
    pub const NULL_3: u8 = 46;
    pub const NULL_4: u8 = 47;

    /// Имена значений (для отладки/CLI).
    pub fn name(value: u8) -> &'static str {
        const NAMES: [&str; 48] = [
            "WALK",
            "RUN",
            "BACK_OFF",
            "STAND_STILL",
            "STEALTH_WALK",
            "DEATH_POSE",
            "RECOIL_FORWARDS",
            "RECOIL_BACKWARDS",
            "FALLBACK",
            "MELEE_ATTACK",
            "CAST_SPELL",
            "GET_UP",
            "IDLE_1",
            "IDLE_2",
            "DIE",
            "HAPPY",
            "ANGRY",
            "STUNNED",
            "IN_HAND",
            "DANCE",
            "DRUNK",
            "ENTRANCE",
            "SLEEPING",
            "EATING",
            "RESEARCHING",
            "MANUFACTURING",
            "TRAINING",
            "DRINKING",
            "PRAYING",
            "TORTURED_WHEEL",
            "TORTURED_CHAIR",
            "TORTURED_CHAIR_SKELETON",
            "SPECIAL_1",
            "SPECIAL_2",
            "DRUNKED_WALK",
            "DRUNKED_IDLE",
            "DRAGGED",
            "DIG",
            "SWIPE",
            "IDLE_3",
            "IDLE_4",
            "IDLE_3_1",
            "IDLE_4_1",
            "ROAR",
            "NULL_1",
            "NULL_2",
            "NULL_3",
            "NULL_4",
        ];
        NAMES.get(value as usize).copied().unwrap_or("UNKNOWN")
    }
}

/// Порт `Creature.OffsetType` — 8 значений.
pub mod offset_type {
    pub const PORTAL_ENTRANCE: u8 = 0;
    pub const PRAYING: u8 = 1;
    pub const FALL_BACK_GET_UP: u8 = 2;
    pub const CORPSE: u8 = 3;
    pub const OFFSET_5: u8 = 4;
    pub const OFFSET_6: u8 = 5;
    pub const OFFSET_7: u8 = 6;
    pub const OFFSET_8: u8 = 7;
    pub const COUNT: usize = 8;
}

/// Порт `Creature.CreatureFlag` — битовые значения (полный список оригинала).
pub mod creature_flag {
    pub const IS_WORKER: u32 = 0x1;
    pub const CAN_BE_PICKED_UP: u32 = 0x2;
    pub const CAN_BE_SLAPPED: u32 = 0x4;
    pub const ALWAYS_FLEE: u32 = 0x8;
    pub const CAN_WALK_ON_WATER: u32 = 0x10;
    pub const CAN_WALK_ON_LAVA: u32 = 0x20;
    pub const CAN_DISARM_TRAPS: u32 = 0x40;
    pub const IS_EVIL: u32 = 0x80;
    pub const IS_GOOD: u32 = 0x100;
    pub const IS_IMMUNE_TO_TURNCOAT: u32 = 0x200;
    pub const AVAILABLE_VIA_PORTAL: u32 = 0x400;
    pub const UNKNOWN_3: u32 = 0x800;
    pub const UNKNOWN_4: u32 = 0x1000;
    pub const CAN_FLY: u32 = 0x2000;
    pub const IS_HORNY: u32 = 0x4000;
    pub const GENERATE_DEAD_BODY: u32 = 0x8000;
    pub const CAN_BE_HYPNOTIZED: u32 = 0x1_0000;
    pub const IS_IMMUNE_TO_CHICKEN: u32 = 0x2_0000;
    pub const IS_FEARLESS: u32 = 0x4_0000;
    pub const CAN_BE_ELECTROCUTED: u32 = 0x8_0000;
    pub const NEED_BODY_FOR_FIGHT_IDLE: u32 = 0x10_0000;
    pub const NOT_TRAIN_WHEN_IDLE: u32 = 0x20_0000;
    pub const ONLY_ATTACKABLE_BY_HORNY: u32 = 0x40_0000;
    pub const CAN_BE_RESURECTED: u32 = 0x80_0000;
    pub const DOESNT_GET_ANGRY_WITH_ENEMIES: u32 = 0x100_0000;
    pub const FREES_FRIENDS_ON_JAILBREAK: u32 = 0x200_0000;
    pub const REVEALS_ADJACENT_TRAPS: u32 = 0x400_0000;
    pub const IS_UNIQUE: u32 = 0x800_0000;
    pub const CAMERA_ROLLS_WHEN_TURNING: u32 = 0x1000_0000;
    pub const UNKNOWN_5: u32 = 0x2000_0000;
    pub const MPD_RANDOM_INVADER: u32 = 0x4000_0000;
    pub const IS_MALE: u32 = 0x8000_0000;

    /// Объединение объявленных битов (здесь совпадает со всеми 32 битами).
    pub const MASK: u32 = IS_WORKER
        | CAN_BE_PICKED_UP
        | CAN_BE_SLAPPED
        | ALWAYS_FLEE
        | CAN_WALK_ON_WATER
        | CAN_WALK_ON_LAVA
        | CAN_DISARM_TRAPS
        | IS_EVIL
        | IS_GOOD
        | IS_IMMUNE_TO_TURNCOAT
        | AVAILABLE_VIA_PORTAL
        | UNKNOWN_3
        | UNKNOWN_4
        | CAN_FLY
        | IS_HORNY
        | GENERATE_DEAD_BODY
        | CAN_BE_HYPNOTIZED
        | IS_IMMUNE_TO_CHICKEN
        | IS_FEARLESS
        | CAN_BE_ELECTROCUTED
        | NEED_BODY_FOR_FIGHT_IDLE
        | NOT_TRAIN_WHEN_IDLE
        | ONLY_ATTACKABLE_BY_HORNY
        | CAN_BE_RESURECTED
        | DOESNT_GET_ANGRY_WITH_ENEMIES
        | FREES_FRIENDS_ON_JAILBREAK
        | REVEALS_ADJACENT_TRAPS
        | IS_UNIQUE
        | CAMERA_ROLLS_WHEN_TURNING
        | UNKNOWN_5
        | MPD_RANDOM_INVADER
        | IS_MALE;
}

/// Порт `Creature.CreatureFlag2`.
pub mod creature_flag2 {
    pub const IS_IMMUNE_TO_LIGHTNING: u32 = 1;
    pub const IS_STONE_KNIGHT: u32 = 2;
    pub const IS_EMOTIONLESS: u32 = 4;
    pub const AVAILABLE_VIA_HERO_PORTAL: u32 = 8;

    /// Объединение объявленных битов.
    pub const MASK: u32 =
        IS_IMMUNE_TO_LIGHTNING | IS_STONE_KNIGHT | IS_EMOTIONLESS | AVAILABLE_VIA_HERO_PORTAL;
}

/// Порт `Creature.AttractionType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub enum AttractionType {
    #[default]
    None,
    Room,
    Gold,
    Mana,
    Creature,
    Unknown(u8),
}


impl AttractionType {
    #[allow(dead_code)]
    pub fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::None,
            1 => Self::Room,
            2 => Self::Gold,
            3 => Self::Mana,
            4 => Self::Creature,
            other => Self::Unknown(other),
        }
    }
}

/// Порт `Creature.Attraction`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Attraction {
    pub r#type: AttractionType,
    /// Только для ROOM.
    pub room_id: Option<u8>,
    /// Только для ROOM.
    pub room_size: Option<u8>,
    /// Для GOLD/MANA: (second << 8) | first.
    pub amount: Option<u16>,
}

/// Порт `Creature.Spell` — слот заклинания существа (20 байтов).
#[derive(Debug, Clone, Copy, Default)]
pub struct CreatureSpellSlot {
    pub shot_offset: [f32; 3],
    pub x0c: u8,
    pub play_animation: bool,
    /// Меняется при пересохранении карты без изменений.
    pub x0e: u8,
    pub x0f: u8,
    pub shot_delay: f32,
    pub x14: u8,
    pub x15: u8,
    pub creature_spell_id: u8,
    pub level_available: u8,
}

/// Порт `Creature.Resistance`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Resistance {
    /// Порт `Creature.AttackType` (сырое значение).
    pub attack_type: u8,
    pub value: u8,
}

/// Значения `Creature.JobType`, используемые игровыми задачами.
pub mod job_type {
    pub const NONE: u32 = 0;
    pub const SLEEP: u32 = 1;
    pub const EAT: u32 = 2;
    pub const RESEARCH: u32 = 3;
    pub const TRAIN: u32 = 4;
    pub const MANUFACTURE: u32 = 5;
    pub const GUARD: u32 = 6;
    pub const TORTURE: u32 = 7;
    pub const PRAY: u32 = 8;
    pub const DRINK: u32 = 9;
    pub const LEAVE: u32 = 10;
    pub const DESTROY_ENEMY_ROOMS: u32 = 11;
    pub const DESTROY_WALLS: u32 = 12;
    pub const STEAL_GOLD: u32 = 13;
    pub const STEAL_SPELLS: u32 = 14;
    pub const SULK: u32 = 15;
    pub const REBEL: u32 = 16;
    pub const STEAL_MANUFACTURE_CRATES: u32 = 17;
    pub const KILL_CREATURES: u32 = 18;
    pub const KILL_PLAYER: u32 = 19;
    pub const TUNNELLING: u32 = 20;
    pub const WAIT: u32 = 22;
    pub const SEND_TO_ACTION_POINT: u32 = 23;
    pub const EXPLORE: u32 = 24;
    pub const STEAL_ENEMY_GOLD: u32 = 25;
    pub const COMBAT_PIT_SPECTATE: u32 = 26;
    pub const JAIL_BREAK: u32 = 27;
    pub const TOLLING: u32 = 28;
}

/// Порт `Creature.CreatureFlag3`.
pub mod creature_flag3 {
    pub const IS_IMMUNE_TO_LIGHTNING: u32 = 1;
    pub const UNK_2: u32 = 2;
    pub const UNK_4: u32 = 4;
    pub const UNK_8: u32 = 8;

    /// Объединение объявленных битов.
    pub const MASK: u32 = IS_IMMUNE_TO_LIGHTNING | UNK_2 | UNK_4 | UNK_8;
}

/// Порт `Creature.JobPreference` (12 байтов).
#[derive(Debug, Clone, Copy, Default)]
pub struct JobPreference {
    /// Порт `Creature.JobType` (сырое u32).
    pub job_type: u32,
    pub mood_change: u16,
    pub mana_change: u16,
    pub chance: u8,
    pub x09: u8,
    pub x0a: u8,
    pub x0b: u8,
}

/// Порт `Creature.JobAlternative` (8 байтов).
#[derive(Debug, Clone, Copy, Default)]
pub struct JobAlternative {
    pub job_type: u32,
    pub mood_change: u16,
    pub mana_change: u16,
}

/// Порт `Footstep` — кадры шагов (48 записей).
#[derive(Debug, Clone, Copy, Default)]
pub struct Footstep {
    pub left: u16,
    pub right: u16,
}

/// Порт `Creature.Attributes` (объект внутри Creature).
#[derive(Debug, Clone, Copy, Default)]
pub struct CreatureAttributes {
    pub perception_range: f32,
    pub shuffle_speed: f32,
    pub width: f32,
    pub height: f32,
    pub eye_height: f32,
    pub speed: f32,
    pub run_speed: f32,
    pub hunger_rate: f32,
    pub time_awake: u32,
    pub time_sleep: u32,
    pub distance_can_see: f32,
    pub distance_can_hear: f32,
    pub stun_duration: f32,
    pub guard_duration: f32,
    pub idle_duration: f32,
    pub slap_fearless_duration: f32,
    pub possession_mana_cost: i16,
    pub own_land_health_increase: i16,
    pub torture_time_to_convert: f32,
    pub exp_for_next_level: u16,
    pub exp_per_second: u16,
    pub exp_per_second_training: u16,
    pub research_per_second: u16,
    pub manufacture_per_second: u16,
    pub hp: u16,
    pub hp_from_chicken: u16,
    pub fear: u16,
    pub threat: u16,
    pub slap_damage: u16,
    pub mana_gen_prayer: u16,
    pub pay: u16,
    pub max_gold_held: u16,
    pub decompose_value: u16,
    pub anger_no_lair: i16,
    pub anger_no_food: i16,
    pub anger_no_pay: i16,
    pub anger_no_work: i16,
    pub anger_slap: i16,
    pub anger_in_hand: i16,
    pub initial_gold_held: i16,
    pub hunger_fill: u8,
    pub unhappy_threshold: u8,
    pub torture_hp_change: i16,
    pub torture_mood_change: i16,
}

/// `CREATURE_SIZE` оригинала: размер стандартной записи.
const CREATURE_SIZE: u64 = 5536;

/// Порт `Creature`.
#[derive(Debug, Clone, Default)]
pub struct Creature {
    pub name: String,
    /// Сырой блок 84 байта (all 0 в данных).
    pub unknown1_resource: Vec<u8>,
    /// Анимации по `animation_type::*` (в порядке чтения оригинала).
    pub animations: HashMap<u8, Option<ArtResource>>,
    pub icon1_resource: Option<ArtResource>,
    pub icon2_resource: Option<ArtResource>,
    pub unkcec: u16,
    pub unkcee: u32,
    pub unkcf2: u32,
    pub order_in_editor: u8,
    pub anger_string_id_general: u16,
    pub shot_delay: f32,
    pub olhi_effect_id: u16,
    pub introduction_string_id: u16,
    pub anger_string_id_lair: u16,
    pub anger_string_id_food: u16,
    pub anger_string_id_pay: u16,
    pub anger_string_id_work: u16,
    pub anger_string_id_slap: u16,
    pub anger_string_id_held: u16,
    pub anger_string_id_lonely: u16,
    pub anger_string_id_hatred: u16,
    pub anger_string_id_torture: u16,
    pub translation_sound_category: String,
    /// `Creature.cloneCreatureId` (`short` в Java, читается один байт).
    pub clone_creature_id: i16,
    /// Порт `Creature.GammaEffect` (сырое значение).
    pub first_person_gamma_effect: u8,
    pub first_person_walk_cycle_scale: u8,
    pub intro_camera_path_index: u8,
    pub unk2e2: u8,
    pub portrait_resource: Option<ArtResource>,
    pub light: Light,
    pub attractions: [Attraction; 2],
    pub first_person_waddle_scale: f32,
    pub first_person_oscillate_scale: f32,
    /// Только слоты с creature_spell_id != 0, как в оригинале.
    pub spells: Vec<CreatureSpellSlot>,
    pub resistances: [Resistance; 4],
    pub happy_jobs: [JobPreference; 3],
    pub unhappy_jobs: [JobPreference; 2],
    pub angry_jobs: [JobPreference; 3],
    /// Порт `Creature.JobType` (сырые u32).
    pub hate_jobs: [u32; 2],
    pub alternative_jobs: [JobAlternative; 3],
    pub unk3ab: u32,
    pub unkea8: f32,
    pub unkee0: i32,
    pub unkee4: i32,
    pub melee_range: f32,
    pub unkef0: u32,
    pub melee_recharge: f32,
    pub flags: u32,
    pub unk3cb: u16,
    pub unk3cc: f32,
    pub name_string_id: u16,
    pub tooltip_string_id: u16,
    pub entrance_effect_id: u16,
    pub general_description_string_id: u16,
    pub strength_string_id: u16,
    pub weakness_string_id: u16,
    pub slap_effect_id: u16,
    pub death_effect_id: u16,
    pub melee_damage: u16,
    /// Порт `Creature.Swipe` (сырые значения).
    pub melee1_swipe: u8,
    pub melee2_swipe: u8,
    pub melee3_swipe: u8,
    pub spell_swipe: u8,
    /// Порт `Creature.SpecialAbility` (сырые значения).
    pub first_person_special_ability1: u8,
    pub first_person_special_ability2: u8,
    pub unkf48: [u8; 3],
    /// `Creature.creatureId` (`short` в Java; в KWD хранится один байт).
    pub creature_id: i16,
    pub unk3ea: [u8; 2],
    pub melee_attack_type: u8,
    pub unk3eb2: u8,
    pub lair_object_id: u8,
    pub unk3f1: u8,
    /// Порт `Creature.DeathFallDirection` (сырое значение).
    pub death_fall_direction: u8,
    /// Порт `Creature.JobClass` (сырое значение).
    pub job_class: u8,
    /// Порт `Creature.FightStyle`: 0 — NON_FIGHTER.
    pub fight_style: u8,
    pub unk3f2: u8,
    pub sound_category: String,
    pub material: Material,
    pub first_person_filter_resource: Option<ArtResource>,
    pub unfcb: u16,
    pub unk4: f32,
    pub special1_swipe: u8,
    pub special2_swipe: u8,
    pub first_person_melee_resource: Option<ArtResource>,
    pub unk6: u32,
    pub animation_offsets: [[f32; 3]; offset_type::COUNT],
    pub footstep_frames: Vec<Footstep>,
    pub unique_name_text_id: u16,
    pub x14e1: [u32; 2],
    pub first_person_special_ability1_count: u32,
    pub first_person_special_ability2_count: u32,
    pub unique_resource: Option<ArtResource>,
    pub flags3: u32,
    // Расширенный формат (itemSize > 5536)
    pub unknown_extra_bytes: Option<Vec<u8>>,
    pub flags2: Option<u32>,
    pub unknown: Option<u16>,
    pub unknown_1: Option<f32>,
    pub attributes: CreatureAttributes,
}

impl Creature {
    pub fn has_flag(&self, flag: u32) -> bool {
        (self.flags & flag) == flag
    }

    /// Анимация по типу.
    pub fn animation(&self, kind: u8) -> Option<&ArtResource> {
        self.animations.get(&kind).and_then(|a| a.as_ref())
    }
}

fn read_animation(r: &mut ByteReader) -> Result<Option<ArtResource>, KwdError> {
    read_art_resource(r)
}

/// Порт `KwdFile.readCreatures(KwdHeader, IResourceReader)`.
pub fn read_creatures(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Creature>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);

    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut c = Creature::default();

        c.name = java_trim(&reader.read_string(32)?).to_string();
        // 39 ArtResources (у IMP'ов не 100% одинаково)
        c.unknown1_resource = reader.read_bytes(84)?.to_vec(); // все нули
        for kind in [
            animation_type::WALK,
            animation_type::RUN,
            animation_type::DRAGGED,
            animation_type::RECOIL_FORWARDS,
            animation_type::MELEE_ATTACK,
            animation_type::CAST_SPELL,
            animation_type::DIE,
            animation_type::HAPPY,
            animation_type::ANGRY,
            animation_type::STUNNED,
            animation_type::IN_HAND,
            animation_type::SLEEPING,
            animation_type::EATING,
            animation_type::RESEARCHING,
            animation_type::NULL_2,
            animation_type::NULL_1,
            animation_type::TORTURED_WHEEL,
            animation_type::NULL_3,
            animation_type::DRINKING,
            animation_type::IDLE_1,
            animation_type::RECOIL_BACKWARDS,
            animation_type::MANUFACTURING,
            animation_type::PRAYING,
            animation_type::FALLBACK,
            animation_type::TORTURED_CHAIR,
            animation_type::TORTURED_CHAIR_SKELETON,
            animation_type::GET_UP,
            animation_type::DANCE,
            animation_type::DRUNK,
            animation_type::ENTRANCE,
            animation_type::IDLE_2,
            animation_type::SPECIAL_1,
            animation_type::SPECIAL_2,
            animation_type::DRUNKED_WALK,
            animation_type::ROAR,
            animation_type::NULL_4,
        ] {
            c.animations.insert(kind, read_animation(&mut reader)?);
        }

        c.icon1_resource = read_art_resource(&mut reader)?;
        c.icon2_resource = read_art_resource(&mut reader)?;
        c.unkcec = reader.read_u16()?;
        c.unkcee = reader.read_u32()?;
        c.unkcf2 = reader.read_u32()?;
        c.order_in_editor = reader.read_u8()?;
        c.anger_string_id_general = reader.read_u16()?;
        c.shot_delay = reader.read_i32_as_float()?;
        c.olhi_effect_id = reader.read_u16()?;
        c.introduction_string_id = reader.read_u16()?;
        c.attributes.perception_range = reader.read_i32_as_float()?;
        c.anger_string_id_lair = reader.read_u16()?;
        c.anger_string_id_food = reader.read_u16()?;
        c.anger_string_id_pay = reader.read_u16()?;
        c.anger_string_id_work = reader.read_u16()?;
        c.anger_string_id_slap = reader.read_u16()?;
        c.anger_string_id_held = reader.read_u16()?;
        c.anger_string_id_lonely = reader.read_u16()?;
        c.anger_string_id_hatred = reader.read_u16()?;
        c.anger_string_id_torture = reader.read_u16()?;

        c.translation_sound_category = java_trim(&reader.read_string(32)?).to_string();
        c.attributes.shuffle_speed = reader.read_i32_as_float()?;
        c.clone_creature_id = i16::from(reader.read_u8()?);
        c.first_person_gamma_effect = reader.read_u8()?;
        c.first_person_walk_cycle_scale = reader.read_u8()?;
        c.intro_camera_path_index = reader.read_u8()?;
        c.unk2e2 = reader.read_u8()?;
        c.portrait_resource = read_art_resource(&mut reader)?;
        c.light = read_light(&mut reader)?;
        for attraction in &mut c.attractions {
            let raw_type = reader.read_u8()?;
            // readIntegerAsEnum читает 4 байта; тип в младшем
            let rest = reader.read_bytes(3)?;
            let _ = rest; // старшие байты
            attraction.r#type = AttractionType::from_raw(raw_type);
            // Оригинал использует только младший байт каждого из двух значений
            let first = (reader.read_u16()? & 0xFF) as u8;
            let second = (reader.read_u16()? & 0xFF) as u8;
            match attraction.r#type {
                AttractionType::Room => {
                    attraction.room_id = Some(first);
                    attraction.room_size = Some(second);
                }
                AttractionType::Gold | AttractionType::Mana => {
                    attraction.amount = Some(((second as u16) << 8) | first as u16);
                }
                _ => {}
            }
        }
        c.first_person_waddle_scale = reader.read_i32_as_float()?;
        c.first_person_oscillate_scale = reader.read_i32_as_float()?;
        for _ in 0..3 {
            let mut spell = CreatureSpellSlot::default();
            spell.shot_offset = [
                reader.read_i32_as_float()?,
                reader.read_i32_as_float()?,
                reader.read_i32_as_float()?,
            ];
            spell.x0c = reader.read_u8()?;
            spell.play_animation = reader.read_u8()? == 1;
            spell.x0e = reader.read_u8()?;
            spell.x0f = reader.read_u8()?;
            spell.shot_delay = reader.read_i32_as_float()?;
            spell.x14 = reader.read_u8()?;
            spell.x15 = reader.read_u8()?;
            spell.creature_spell_id = reader.read_u8()?;
            spell.level_available = reader.read_u8()?;
            if spell.creature_spell_id != 0 {
                c.spells.push(spell);
            }
        }
        for resistance in &mut c.resistances {
            resistance.attack_type = reader.read_u8()?; // readByteAsEnum: 1 байт
            resistance.value = reader.read_u8()?;
        }
        for pref in &mut c.happy_jobs {
            *pref = read_job_preference(&mut reader)?;
        }
        for pref in &mut c.unhappy_jobs {
            *pref = read_job_preference(&mut reader)?;
        }
        for pref in &mut c.angry_jobs {
            *pref = read_job_preference(&mut reader)?;
        }
        for hate in &mut c.hate_jobs {
            *hate = reader.read_u32()?;
        }
        for alternative in &mut c.alternative_jobs {
            alternative.job_type = reader.read_u32()?;
            alternative.mood_change = reader.read_u16()?;
            alternative.mana_change = reader.read_u16()?;
        }
        c.animation_offsets[offset_type::PORTAL_ENTRANCE as usize] = [
            reader.read_i32_as_float()?,
            reader.read_i32_as_float()?,
            reader.read_i32_as_float()?,
        ];
        c.attributes.width = reader.read_i32_as_float()?;
        c.attributes.height = reader.read_i32_as_float()?;
        c.unkea8 = reader.read_i32_as_float()?;
        c.unk3ab = reader.read_u32()?;
        c.attributes.eye_height = reader.read_i32_as_float()?;
        c.attributes.speed = reader.read_i32_as_float()?;
        c.attributes.run_speed = reader.read_i32_as_float()?;
        c.attributes.hunger_rate = reader.read_i32_as_float()?;
        c.attributes.time_awake = reader.read_u32()?;
        c.attributes.time_sleep = reader.read_u32()?;
        c.attributes.distance_can_see = reader.read_i32_as_float()?;
        c.attributes.distance_can_hear = reader.read_i32_as_float()?;
        c.attributes.stun_duration = reader.read_i32_as_float()?;
        c.attributes.guard_duration = reader.read_i32_as_float()?;
        c.attributes.idle_duration = reader.read_i32_as_float()?;
        c.attributes.slap_fearless_duration = reader.read_i32_as_float()?;
        c.unkee0 = reader.read_i32()?;
        c.unkee4 = reader.read_i32()?;
        c.attributes.possession_mana_cost = reader.read_u16()? as i16;
        c.attributes.own_land_health_increase = reader.read_u16()? as i16;
        c.melee_range = reader.read_i32_as_float()?;
        c.unkef0 = reader.read_u32()?;
        c.attributes.torture_time_to_convert = reader.read_i32_as_float()?;
        c.melee_recharge = reader.read_i32_as_float()?;
        c.flags = reader.read_u32()? & creature_flag::MASK;
        c.attributes.exp_for_next_level = reader.read_u16()?;
        // jobClass / fightStyle — сырые значения (readByteAsEnum: 1 байт)
        c.job_class = reader.read_u8()?;
        c.fight_style = reader.read_u8()?;
        c.attributes.exp_per_second = reader.read_u16()?;
        c.attributes.exp_per_second_training = reader.read_u16()?;
        c.attributes.research_per_second = reader.read_u16()?;
        c.attributes.manufacture_per_second = reader.read_u16()?;
        c.attributes.hp = reader.read_u16()?;
        c.attributes.hp_from_chicken = reader.read_u16()?;
        c.attributes.fear = reader.read_u16()?;
        c.attributes.threat = reader.read_u16()?;
        c.melee_damage = reader.read_u16()?;
        c.attributes.slap_damage = reader.read_u16()?;
        c.attributes.mana_gen_prayer = reader.read_u16()?;
        c.unk3cb = reader.read_u16()?;
        c.attributes.pay = reader.read_u16()?;
        c.attributes.max_gold_held = reader.read_u16()?;
        c.unk3cc = reader.read_i16_as_float()?;
        c.attributes.decompose_value = reader.read_u16()?;
        c.name_string_id = reader.read_u16()?;
        c.tooltip_string_id = reader.read_u16()?;
        c.attributes.anger_no_lair = reader.read_u16()? as i16;
        c.attributes.anger_no_food = reader.read_u16()? as i16;
        c.attributes.anger_no_pay = reader.read_u16()? as i16;
        c.attributes.anger_no_work = reader.read_u16()? as i16;
        c.attributes.anger_slap = reader.read_u16()? as i16;
        c.attributes.anger_in_hand = reader.read_u16()? as i16;
        c.attributes.initial_gold_held = reader.read_u16()? as i16;
        c.entrance_effect_id = reader.read_u16()?;
        c.general_description_string_id = reader.read_u16()?;
        c.strength_string_id = reader.read_u16()?;
        c.weakness_string_id = reader.read_u16()?;
        c.slap_effect_id = reader.read_u16()?;
        c.death_effect_id = reader.read_u16()?;
        c.melee1_swipe = reader.read_u8()?;
        c.melee2_swipe = reader.read_u8()?;
        c.melee3_swipe = reader.read_u8()?;
        c.spell_swipe = reader.read_u8()?;
        c.first_person_special_ability1 = reader.read_u8()?;
        c.first_person_special_ability2 = reader.read_u8()?;
        for slot in &mut c.unkf48 {
            *slot = reader.read_u8()?;
        }
        c.creature_id = i16::from(reader.read_u8()?);
        for slot in &mut c.unk3ea {
            *slot = reader.read_u8()?;
        }
        c.attributes.hunger_fill = reader.read_u8()?;
        c.attributes.unhappy_threshold = reader.read_u8()?;
        c.melee_attack_type = reader.read_u8()?;
        c.unk3eb2 = reader.read_u8()?;
        c.lair_object_id = reader.read_u8()?;
        c.unk3f1 = reader.read_u8()?;
        c.death_fall_direction = reader.read_u8()?;
        c.unk3f2 = reader.read_u8()?;

        c.sound_category = java_trim(&reader.read_string(32)?).to_string();
        c.material = Material::from_raw(reader.read_u8()?);
        c.first_person_filter_resource = read_art_resource(&mut reader)?;
        c.unfcb = reader.read_u16()?;
        c.unk4 = reader.read_i32_as_float()?;
        c.animations.insert(
            animation_type::DRUNKED_IDLE,
            read_art_resource(&mut reader)?,
        );
        c.special1_swipe = reader.read_u8()?;
        c.special2_swipe = reader.read_u8()?;
        c.first_person_melee_resource = read_art_resource(&mut reader)?;
        c.unk6 = reader.read_u32()?;
        c.attributes.torture_hp_change = reader.read_u16()? as i16;
        c.attributes.torture_mood_change = reader.read_u16()? as i16;
        for kind in [
            animation_type::SWIPE,
            animation_type::IDLE_3,
            animation_type::IDLE_4,
            animation_type::IDLE_3_1,
            animation_type::IDLE_4_1,
            animation_type::DIG,
        ] {
            c.animations.insert(kind, read_art_resource(&mut reader)?);
        }

        // Смещения анимаций
        for ty in [
            offset_type::FALL_BACK_GET_UP,
            offset_type::PRAYING,
            offset_type::CORPSE,
            offset_type::OFFSET_5,
            offset_type::OFFSET_6,
            offset_type::OFFSET_7,
            offset_type::OFFSET_8,
        ] {
            c.animation_offsets[ty as usize] = [
                reader.read_i32_as_float()?,
                reader.read_i32_as_float()?,
                reader.read_i32_as_float()?,
            ];
        }
        c.animations
            .insert(animation_type::BACK_OFF, read_art_resource(&mut reader)?);
        for _ in 0..48 {
            c.footstep_frames.push(Footstep {
                left: reader.read_u16()?,
                right: reader.read_u16()?,
            });
        }
        c.animations
            .insert(animation_type::STAND_STILL, read_art_resource(&mut reader)?);
        c.animations.insert(
            animation_type::STEALTH_WALK,
            read_art_resource(&mut reader)?,
        );
        c.animations
            .insert(animation_type::DEATH_POSE, read_art_resource(&mut reader)?);
        c.unique_name_text_id = reader.read_u16()?;
        for slot in &mut c.x14e1 {
            *slot = reader.read_u32()?;
        }
        c.first_person_special_ability1_count = reader.read_u32()?;
        c.first_person_special_ability2_count = reader.read_u32()?;
        c.unique_resource = read_art_resource(&mut reader)?;
        c.flags3 = reader.read_u32()? & creature_flag3::MASK;

        // Расширенный формат
        if header.item_size() > CREATURE_SIZE {
            c.unknown_extra_bytes = Some(reader.read_bytes(80)?.to_vec());
            c.flags2 = Some(reader.read_u32()? & creature_flag2::MASK);
            c.unknown = Some(reader.read_u16()?);
            c.unknown_1 = Some(reader.read_i16_as_float()?);
        }

        check_offset(header, &mut reader, offset)?;
        result.push(c);
    }
    Ok(result)
}

fn read_job_preference(r: &mut ByteReader) -> Result<JobPreference, KwdError> {
    let mut pref = JobPreference::default();
    pref.job_type = r.read_u32()?;
    pref.mood_change = r.read_u16()?;
    pref.mana_change = r.read_u16()?;
    pref.chance = r.read_u8()?;
    pref.x09 = r.read_u8()?;
    pref.x0a = r.read_u8()?;
    pref.x0b = r.read_u8()?;
    Ok(pref)
}
