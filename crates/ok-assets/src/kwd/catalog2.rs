//! Порты каталогов: `Shot`, `Door`, `Trap`, `CreatureSpell`, `EffectElement`,
//! `Effect`, `KeeperSpell`.
//!
//! Оригинал: `toniarts.openkeeper.tools.convert.map`, Copyright (C) 2014-2015
//! OpenKeeper, GPL-3.0-or-later.
#![allow(clippy::field_reassign_with_default)]

use super::art::{read_art_resource, read_color, read_light, ArtResource, Color, Light};
use super::catalog::Material;
use super::{check_offset, KwdError, KwdHeader};
use crate::bytes::{java_trim, ByteReader};

/// Порт `Shot` (запись 239 байтов).
#[derive(Debug, Clone, Default)]
pub struct Shot {
    pub name: String,
    pub mesh_resource: Option<ArtResource>,
    pub light: Light,
    pub air_friction: f32, // Java: float (int/65536f)
    pub mass: f32,
    pub speed: f32,
    pub data1: u32,
    pub data2: u32,
    /// Порт `Shot.ShotProcessFlag`.
    pub shot_process_flags: u32,
    pub radius: f32,
    /// Порт `Shot.ShotFlag`.
    pub flags: u32,
    pub general_effect_id: u16,
    pub creation_effect_id: u16,
    pub death_effect_id: u16,
    pub timed_effect_id: u16,
    pub hit_solid_effect_id: u16,
    pub hit_lava_effect_id: u16,
    pub hit_water_effect: u16,
    pub hit_thing_effect_id: u16,
    pub health: u16,
    pub shot_id: u8,
    pub death_shot_id: u8,
    pub timed_delay: u8,
    pub hit_solid_shot_id: u8,
    pub hit_lava_shot_id: u8,
    pub hit_water_shot_id: u8,
    pub hit_thing_shot_id: u8,
    /// Порт `Shot.DamageType` (сырое значение).
    pub damage_type: u8,
    /// Порт `Shot.CollideType` (сырое значение).
    pub collide_type: u8,
    /// Порт `Shot.ProcessType` (сырое значение).
    pub process_type: u8,
    /// Порт `Shot.AttackCategory` (сырое значение).
    pub attack_category: u8,
    pub sound_category: String,
    pub threat: u16,
    pub burn_duration: f32,
}

/// Порт `Shot.DamageType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotDamageType {
    None,
    Constant,
    RangeFromOrigin,
    Time,
    RingConstant,
    AtStart,
    AtEnd,
    HitThing,
    ConstantForTremor,
}

impl ShotDamageType {
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::Constant,
            2 => Self::RangeFromOrigin,
            3 => Self::Time,
            4 => Self::RingConstant,
            5 => Self::AtStart,
            6 => Self::AtEnd,
            7 => Self::HitThing,
            8 => Self::ConstantForTremor,
            _ => return None,
        })
    }

    pub fn value(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Constant => 1,
            Self::RangeFromOrigin => 2,
            Self::Time => 3,
            Self::RingConstant => 4,
            Self::AtStart => 5,
            Self::AtEnd => 6,
            Self::HitThing => 7,
            Self::ConstantForTremor => 8,
        }
    }
}

/// Порт `Shot.CollideType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotCollideType {
    None,
    OwnCreatures,
    EnemyCreatures,
    AllCreatures,
    DeadBodies,
}

impl ShotCollideType {
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::OwnCreatures,
            2 => Self::EnemyCreatures,
            3 => Self::AllCreatures,
            4 => Self::DeadBodies,
            _ => return None,
        })
    }

    pub fn value(self) -> u8 {
        match self {
            Self::None => 0,
            Self::OwnCreatures => 1,
            Self::EnemyCreatures => 2,
            Self::AllCreatures => 3,
            Self::DeadBodies => 4,
        }
    }
}

/// Порт `Shot.ProcessType` (значения 0..=39).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotProcessType {
    None,
    CreateCreature,
    CreateObject,
    ModifyHealth,
    ModifySpeed,
    ModifyArmour,
    ModifyMana,
    ModifyExperienceLevel,
    ModifyHunger,
    Lightning,
    Invunerable,
    Freeze,
    Alarm,
    Turncoat,
    Conceal,
    Chicken,
    Scapegoat,
    Wind,
    RaiseDead,
    Obey,
    Invisible,
    Fear,
    Boulder,
    Alert,
    Mesmerise,
    SightOfEvil,
    PossessCreature,
    Tremor,
    Guided,
    Deckem,
    Inferno,
    Gas,
    Trigger,
    SummonReaper,
    InstantaneousHit,
    Drain,
    CreateSingleCreature,
    WebAreaEffect,
    PoisonSpit,
    JackInTheBox,
}

impl ShotProcessType {
    pub const ALL: &'static [ShotProcessType] = &[
        Self::None,
        Self::CreateCreature,
        Self::CreateObject,
        Self::ModifyHealth,
        Self::ModifySpeed,
        Self::ModifyArmour,
        Self::ModifyMana,
        Self::ModifyExperienceLevel,
        Self::ModifyHunger,
        Self::Lightning,
        Self::Invunerable,
        Self::Freeze,
        Self::Alarm,
        Self::Turncoat,
        Self::Conceal,
        Self::Chicken,
        Self::Scapegoat,
        Self::Wind,
        Self::RaiseDead,
        Self::Obey,
        Self::Invisible,
        Self::Fear,
        Self::Boulder,
        Self::Alert,
        Self::Mesmerise,
        Self::SightOfEvil,
        Self::PossessCreature,
        Self::Tremor,
        Self::Guided,
        Self::Deckem,
        Self::Inferno,
        Self::Gas,
        Self::Trigger,
        Self::SummonReaper,
        Self::InstantaneousHit,
        Self::Drain,
        Self::CreateSingleCreature,
        Self::WebAreaEffect,
        Self::PoisonSpit,
        Self::JackInTheBox,
    ];

    pub fn from_value(value: u8) -> Option<Self> {
        Self::ALL.get(value as usize).copied()
    }

    pub fn value(self) -> u8 {
        Self::ALL.iter().position(|v| *v == self).unwrap_or(0) as u8
    }
}

/// Порт `Shot.AttackCategory` (значения 4..=15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotAttackCategory {
    Fire,
    Movement,
    Lightning,
    Gas,
    Projectile,
    EnchanceOther,
    EnchanceSelf,
    CloseCombat,
    Generation,
    PhysicalTrap,
    NonLethalTrap,
    MeleeScythe,
}

impl ShotAttackCategory {
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            4 => Self::Fire,
            5 => Self::Movement,
            6 => Self::Lightning,
            7 => Self::Gas,
            8 => Self::Projectile,
            9 => Self::EnchanceOther,
            10 => Self::EnchanceSelf,
            11 => Self::CloseCombat,
            12 => Self::Generation,
            13 => Self::PhysicalTrap,
            14 => Self::NonLethalTrap,
            15 => Self::MeleeScythe,
            _ => return None,
        })
    }

    pub fn value(self) -> u8 {
        match self {
            Self::Fire => 4,
            Self::Movement => 5,
            Self::Lightning => 6,
            Self::Gas => 7,
            Self::Projectile => 8,
            Self::EnchanceOther => 9,
            Self::EnchanceSelf => 10,
            Self::CloseCombat => 11,
            Self::Generation => 12,
            Self::PhysicalTrap => 13,
            Self::NonLethalTrap => 14,
            Self::MeleeScythe => 15,
        }
    }
}

impl Shot {
    pub fn parsed_damage_type(&self) -> Option<ShotDamageType> {
        ShotDamageType::from_value(self.damage_type)
    }
    pub fn parsed_collide_type(&self) -> Option<ShotCollideType> {
        ShotCollideType::from_value(self.collide_type)
    }
    pub fn parsed_process_type(&self) -> Option<ShotProcessType> {
        ShotProcessType::from_value(self.process_type)
    }
    pub fn parsed_attack_category(&self) -> Option<ShotAttackCategory> {
        ShotAttackCategory::from_value(self.attack_category)
    }
}

/// Порт `KwdFile.readShots`.
pub fn read_shots(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Shot>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut shot = Shot::default();

        shot.name = java_trim(&reader.read_string(32)?).to_string();
        shot.mesh_resource = read_art_resource(&mut reader)?;
        shot.light = read_light(&mut reader)?;
        shot.air_friction = reader.read_i32_as_double()? as f32;
        shot.mass = reader.read_i32_as_float()?;
        shot.speed = reader.read_i32_as_float()?;
        shot.data1 = reader.read_u32()?;
        shot.data2 = reader.read_u32()?;
        shot.shot_process_flags = reader.read_u32()? & shot_process_flag::MASK;
        shot.radius = reader.read_i32_as_float()?;
        shot.flags = reader.read_u32()? & shot_flag::MASK;
        shot.general_effect_id = reader.read_u16()?;
        shot.creation_effect_id = reader.read_u16()?;
        shot.death_effect_id = reader.read_u16()?;
        shot.timed_effect_id = reader.read_u16()?;
        shot.hit_solid_effect_id = reader.read_u16()?;
        shot.hit_lava_effect_id = reader.read_u16()?;
        shot.hit_water_effect = reader.read_u16()?;
        shot.hit_thing_effect_id = reader.read_u16()?;
        shot.health = reader.read_u16()?;
        shot.shot_id = reader.read_u8()?;
        shot.death_shot_id = reader.read_u8()?;
        shot.timed_delay = reader.read_u8()?;
        shot.hit_solid_shot_id = reader.read_u8()?;
        shot.hit_lava_shot_id = reader.read_u8()?;
        shot.hit_water_shot_id = reader.read_u8()?;
        shot.hit_thing_shot_id = reader.read_u8()?;
        shot.damage_type = reader.read_u8()?;
        shot.collide_type = reader.read_u8()?;
        shot.process_type = reader.read_u8()?;
        shot.attack_category = reader.read_u8()?;
        shot.sound_category = java_trim(&reader.read_string(32)?).to_string();
        shot.threat = reader.read_u16()?;
        shot.burn_duration = reader.read_i32_as_float()?;

        check_offset(header, &mut reader, offset)?;
        result.push(shot);
    }
    Ok(result)
}

/// Порт `Door` (+`DoorFlag`).
#[derive(Debug, Clone, Default)]
pub struct Door {
    pub name: String,
    pub mesh: Option<ArtResource>,
    pub gui_icon: Option<ArtResource>,
    pub editor_icon: Option<ArtResource>,
    pub flower_icon: Option<ArtResource>,
    pub open_resource: Option<ArtResource>,
    pub close_resource: Option<ArtResource>,
    pub height: f32,
    pub health_gain: u16,
    pub unknown1: u16,
    pub unknown2: u32,
    pub research_time: u16,
    pub material: Material,
    /// Порт `Door.TrapTypeId` (сырое значение).
    pub trap_type_id: u8,
    /// Порт `DoorFlag`.
    pub flags: u32,
    pub health: u16,
    pub gold_cost: u16,
    pub unknown3: [u8; 2],
    pub death_effect_id: u16,
    pub manuf_to_build: u32,
    pub mana_cost: u16,
    pub tooltip_string_id: u16,
    pub name_string_id: u16,
    pub general_description_string_id: u16,
    pub strength_string_id: u16,
    pub weakness_string_id: u16,
    pub door_id: u8,
    pub order_in_editor: u8,
    pub manuf_crate_object_id: u8,
    pub key_object_id: u8,
    pub sound_category: String,
}

/// Порт `KwdFile.readDoors`.
pub fn read_doors(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Door>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut door = Door::default();

        door.name = java_trim(&reader.read_string(32)?).to_string();
        door.mesh = read_art_resource(&mut reader)?;
        door.gui_icon = read_art_resource(&mut reader)?;
        door.editor_icon = read_art_resource(&mut reader)?;
        door.flower_icon = read_art_resource(&mut reader)?;
        door.open_resource = read_art_resource(&mut reader)?;
        door.close_resource = read_art_resource(&mut reader)?;
        door.height = reader.read_i32_as_float()?;
        door.health_gain = reader.read_u16()?;
        door.unknown1 = reader.read_u16()?;
        door.unknown2 = reader.read_u32()?;
        door.research_time = reader.read_u16()?;
        door.material = Material::from_raw(reader.read_u8()?);
        door.trap_type_id = reader.read_u8()?;
        door.flags = reader.read_u32()? & door_flag::MASK;
        door.health = reader.read_u16()?;
        door.gold_cost = reader.read_u16()?;
        for slot in &mut door.unknown3 {
            *slot = reader.read_u8()?;
        }
        door.death_effect_id = reader.read_u16()?;
        door.manuf_to_build = reader.read_u32()?;
        door.mana_cost = reader.read_u16()?;
        door.tooltip_string_id = reader.read_u16()?;
        door.name_string_id = reader.read_u16()?;
        door.general_description_string_id = reader.read_u16()?;
        door.strength_string_id = reader.read_u16()?;
        door.weakness_string_id = reader.read_u16()?;
        door.door_id = reader.read_u8()?;
        door.order_in_editor = reader.read_u8()?;
        door.manuf_crate_object_id = reader.read_u8()?;
        door.key_object_id = reader.read_u8()?;
        door.sound_category = java_trim(&reader.read_string(32)?).to_string();

        check_offset(header, &mut reader, offset)?;
        result.push(door);
    }
    Ok(result)
}

/// Порт `Trap` (+`TrapFlag`, `TriggerType` — сырые значения).
#[derive(Debug, Clone, Default)]
pub struct Trap {
    pub name: String,
    pub mesh_resource: Option<ArtResource>,
    pub gui_icon: Option<ArtResource>,
    pub editor_icon: Option<ArtResource>,
    pub flower_icon: Option<ArtResource>,
    pub fire_resource: Option<ArtResource>,
    pub height: f32,
    pub recharge_time: f32,
    pub charge_time: f32,
    pub threat_duration: f32,
    pub mana_cost_to_fire: u32,
    pub idle_effect_delay: f32,
    pub trigger_data: u32,
    pub shot_data1: u32,
    pub shot_data2: u32,
    pub research_time: u16,
    pub threat: u16,
    /// Порт `Trap.TrapFlag`.
    pub flags: u32,
    pub health: u16,
    pub gold_cost: u16,
    pub powerless_effect_id: u16,
    pub idle_effect_id: u16,
    pub death_effect_id: u16,
    pub manuf_to_build: u16,
    pub general_description_string_id: u16,
    pub strength_string_id: u16,
    pub weakness_string_id: u16,
    pub mana_usage: u16,
    pub unknown4: [u8; 2],
    pub tooltip_string_id: u16,
    pub name_string_id: u16,
    pub shots_when_armed: u8,
    /// Порт `Trap.TriggerType` (сырое значение).
    pub trigger_type: u8,
    pub trap_id: u8,
    pub shot_type_id: u8,
    pub manuf_crate_object_id: u8,
    pub sound_category: String,
    pub material: Material,
    pub order_in_editor: u8,
    pub shot_offset: [f32; 3],
    pub shot_delay: f32,
    pub health_gain: u16,
}

/// Порт `Trap.TriggerType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapTriggerType {
    None,
    LineOfSight,
    Pressure,
    Trigger,
}

impl TrapTriggerType {
    /// Порт `ConversionUtils.parseEnum`: неизвестное значение → `None`
    /// (в Java — `null`); чтение файла при этом не прерывается.
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::LineOfSight,
            2 => Self::Pressure,
            3 => Self::Trigger,
            _ => return None,
        })
    }

    pub fn value(self) -> u8 {
        match self {
            Self::None => 0,
            Self::LineOfSight => 1,
            Self::Pressure => 2,
            Self::Trigger => 3,
        }
    }
}

impl Trap {
    /// Порт `Trap.getTriggerType()` (`null` для неизвестного значения).
    pub fn parsed_trigger_type(&self) -> Option<TrapTriggerType> {
        TrapTriggerType::from_value(self.trigger_type)
    }
}

/// Порт `KwdFile.readTraps`.
pub fn read_traps(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Trap>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut trap = Trap::default();

        trap.name = java_trim(&reader.read_string(32)?).to_string();
        trap.mesh_resource = read_art_resource(&mut reader)?;
        trap.gui_icon = read_art_resource(&mut reader)?;
        trap.editor_icon = read_art_resource(&mut reader)?;
        trap.flower_icon = read_art_resource(&mut reader)?;
        trap.fire_resource = read_art_resource(&mut reader)?;
        trap.height = reader.read_i32_as_float()?;
        trap.recharge_time = reader.read_i32_as_float()?;
        trap.charge_time = reader.read_i32_as_float()?;
        trap.threat_duration = reader.read_i32_as_float()?;
        trap.mana_cost_to_fire = reader.read_u32()?;
        trap.idle_effect_delay = reader.read_i32_as_float()?;
        trap.trigger_data = reader.read_u32()?;
        trap.shot_data1 = reader.read_u32()?;
        trap.shot_data2 = reader.read_u32()?;
        trap.research_time = reader.read_u16()?;
        trap.threat = reader.read_u16()?;
        trap.flags = reader.read_u32()? & trap_flag::MASK;
        trap.health = reader.read_u16()?;
        trap.gold_cost = reader.read_u16()?;
        trap.powerless_effect_id = reader.read_u16()?;
        trap.idle_effect_id = reader.read_u16()?;
        trap.death_effect_id = reader.read_u16()?;
        trap.manuf_to_build = reader.read_u16()?;
        trap.general_description_string_id = reader.read_u16()?;
        trap.strength_string_id = reader.read_u16()?;
        trap.weakness_string_id = reader.read_u16()?;
        trap.mana_usage = reader.read_u16()?;
        for slot in &mut trap.unknown4 {
            *slot = reader.read_u8()?;
        }
        trap.tooltip_string_id = reader.read_u16()?;
        trap.name_string_id = reader.read_u16()?;
        trap.shots_when_armed = reader.read_u8()?;
        trap.trigger_type = reader.read_u8()?;
        trap.trap_id = reader.read_u8()?;
        trap.shot_type_id = reader.read_u8()?;
        trap.manuf_crate_object_id = reader.read_u8()?;
        trap.sound_category = java_trim(&reader.read_string(32)?).to_string();
        trap.material = Material::from_raw(reader.read_u8()?);
        trap.order_in_editor = reader.read_u8()?;
        trap.shot_offset = [
            reader.read_i32_as_float()?,
            reader.read_i32_as_float()?,
            reader.read_i32_as_float()?,
        ];
        trap.shot_delay = reader.read_i32_as_float()?;
        trap.health_gain = reader.read_u16()?;

        check_offset(header, &mut reader, offset)?;
        result.push(trap);
    }
    Ok(result)
}

/// Порт `CreatureSpell` (+`CreatureSpellFlag` — сырые значения).
#[derive(Debug, Clone, Default)]
pub struct CreatureSpell {
    pub name: String,
    pub editor_icon: Option<ArtResource>,
    pub gui_icon: Option<ArtResource>,
    pub shot_data1: u32,
    pub shot_data2: u32,
    pub range: f32,
    pub flags: u32,
    pub combat_points: u16,
    pub sound_event: u16,
    pub name_string_id: u16,
    pub tooltip_string_id: u16,
    pub general_description_string_id: u16,
    pub strength_string_id: u16,
    pub weakness_string_id: u16,
    pub creature_spell_id: u8,
    pub shot_type_id: u8,
    pub alternative_shot_id: u8,
    pub alternative_room_id: u8,
    pub recharge_time: f32,
    /// Порт `CreatureSpell.AlternativeShot` (сырое значение).
    pub alternative_shot: u8,
    pub unused: [u8; 27],
}

/// Порт `KwdFile.readCreatureSpells`.
pub fn read_creature_spells(
    header: &KwdHeader,
    r: &mut ByteReader,
) -> Result<Vec<CreatureSpell>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut spell = CreatureSpell::default();

        spell.name = java_trim(&reader.read_string(32)?).to_string();
        spell.editor_icon = read_art_resource(&mut reader)?;
        spell.gui_icon = read_art_resource(&mut reader)?;
        spell.shot_data1 = reader.read_u32()?;
        spell.shot_data2 = reader.read_u32()?;
        spell.range = reader.read_i32_as_float()?;
        spell.flags = reader.read_u32()? & creature_spell_flag::MASK;
        spell.combat_points = reader.read_u16()?;
        spell.sound_event = reader.read_u16()?;
        spell.name_string_id = reader.read_u16()?;
        spell.tooltip_string_id = reader.read_u16()?;
        spell.general_description_string_id = reader.read_u16()?;
        spell.strength_string_id = reader.read_u16()?;
        spell.weakness_string_id = reader.read_u16()?;
        spell.creature_spell_id = reader.read_u8()?;
        spell.shot_type_id = reader.read_u8()?;
        spell.alternative_shot_id = reader.read_u8()?;
        spell.alternative_room_id = reader.read_u8()?;
        spell.recharge_time = reader.read_i32_as_float()?;
        spell.alternative_shot = reader.read_u8()?;
        for slot in &mut spell.unused {
            *slot = reader.read_u8()?;
        }

        check_offset(header, &mut reader, offset)?;
        result.push(spell);
    }
    Ok(result)
}

/// Порт `EffectElement` (+`EffectElementFlag` — сырые значения).
#[derive(Debug, Clone, Default)]
pub struct EffectElement {
    pub name: String,
    pub art_resource: Option<ArtResource>,
    pub mass: f32,
    pub air_friction: f32, // Java: float (int/65536f)
    pub elasticity: f32,   // Java: float (int/65536f)
    pub min_speed_xy: f32,
    pub max_speed_xy: f32,
    pub min_speed_yz: f32,
    pub max_speed_yz: f32,
    pub min_scale: f32,
    pub max_scale: f32,
    pub scale_ratio: f32,
    pub flags: u32,
    pub effect_element_id: u16,
    pub min_hp: u16,
    pub max_hp: u16,
    pub death_element_id: u16,
    pub hit_solid_element_id: u16,
    pub hit_lava_element_id: u16,
    pub hit_water_element_id: u16,
    pub color: Color,
    pub random_color_index: u8,
    pub table_color_index: u8,
    pub fade_percentage: u8,
    pub next_effect_id: u16,
}

/// Порт `KwdFile.readEffectElements`.
pub fn read_effect_elements(
    header: &KwdHeader,
    r: &mut ByteReader,
) -> Result<Vec<EffectElement>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut element = EffectElement::default();

        element.name = java_trim(&reader.read_string(32)?).to_string();
        element.art_resource = read_art_resource(&mut reader)?;
        element.mass = reader.read_i32_as_float()?;
        element.air_friction = reader.read_i32_as_double()? as f32;
        element.elasticity = reader.read_i32_as_double()? as f32;
        element.min_speed_xy = reader.read_i32_as_float()?;
        element.max_speed_xy = reader.read_i32_as_float()?;
        element.min_speed_yz = reader.read_i32_as_float()?;
        element.max_speed_yz = reader.read_i32_as_float()?;
        element.min_scale = reader.read_i32_as_float()?;
        element.max_scale = reader.read_i32_as_float()?;
        element.scale_ratio = reader.read_i32_as_float()?;
        element.flags = reader.read_u32()? & effect_element_flag::MASK;
        element.effect_element_id = reader.read_u16()?;
        element.min_hp = reader.read_u16()?;
        element.max_hp = reader.read_u16()?;
        element.death_element_id = reader.read_u16()?;
        element.hit_solid_element_id = reader.read_u16()?;
        element.hit_lava_element_id = reader.read_u16()?;
        element.hit_water_element_id = reader.read_u16()?;
        element.color = read_color(&mut reader)?;
        element.random_color_index = reader.read_u8()?;
        element.table_color_index = reader.read_u8()?;
        element.fade_percentage = reader.read_u8()?;
        element.next_effect_id = reader.read_u16()?;

        check_offset(header, &mut reader, offset)?;
        result.push(element);
    }
    Ok(result)
}

/// Порт `Effect` (+`EffectFlag`, `GenerationType` — сырые значения).
#[derive(Debug, Clone, Default)]
pub struct Effect {
    pub name: String,
    pub art_resource: Option<ArtResource>,
    pub light: Light,
    pub mass: f32,
    pub air_friction: f32, // Java: float (int/65536f)
    pub elasticity: f32,   // Java: float (int/65536f)
    pub radius: f32,
    pub min_speed_xy: f32,
    pub max_speed_xy: f32,
    pub min_speed_yz: f32,
    pub max_speed_yz: f32,
    pub min_scale: f32,
    pub max_scale: f32,
    pub flags: u32,
    pub effect_id: u16,
    pub min_hp: u16,
    pub max_hp: u16,
    pub fade_duration: u16,
    pub next_effect_id: u16,
    pub death_effect_id: u16,
    pub hit_solid_effect_id: u16,
    pub hit_lava_effect_id: u16,
    pub hit_water_effect_id: u16,
    /// Только id > 0, как в оригинале.
    pub generate_ids: Vec<u16>,
    pub outer_origin_range: u16,
    /// Знаковое: полоса ниже origin (например -40..40 у звёзд).
    pub lower_height_limit: i16,
    pub upper_height_limit: i16,
    pub orientation_range: u16,
    pub sprite_spin_rate_range: u16,
    pub whirlpool_rate: u16,
    pub directional_spread: u16,
    pub circular_path_rate: u16,
    pub inner_origin_range: u16,
    pub generate_randomness: u16,
    pub misc2: u16,
    pub misc3: u16,
    /// Порт `Effect.GenerationType` (сырое значение).
    pub generation_type: u8,
    pub elements_per_turn: u8,
    pub unknown3: u16,
}

/// Порт `KwdFile.readEffects`.
pub fn read_effects(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Effect>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut effect = Effect::default();

        effect.name = java_trim(&reader.read_string(32)?).to_string();
        effect.art_resource = read_art_resource(&mut reader)?;
        effect.light = read_light(&mut reader)?;
        effect.mass = reader.read_i32_as_float()?;
        effect.air_friction = reader.read_i32_as_double()? as f32;
        effect.elasticity = reader.read_i32_as_double()? as f32;
        effect.radius = reader.read_i32_as_float()?;
        effect.min_speed_xy = reader.read_i32_as_float()?;
        effect.max_speed_xy = reader.read_i32_as_float()?;
        effect.min_speed_yz = reader.read_i32_as_float()?;
        effect.max_speed_yz = reader.read_i32_as_float()?;
        effect.min_scale = reader.read_i32_as_float()?;
        effect.max_scale = reader.read_i32_as_float()?;
        effect.flags = reader.read_u32()? & effect_flag::MASK;
        effect.effect_id = reader.read_u16()?;
        effect.min_hp = reader.read_u16()?;
        effect.max_hp = reader.read_u16()?;
        effect.fade_duration = reader.read_u16()?;
        effect.next_effect_id = reader.read_u16()?;
        effect.death_effect_id = reader.read_u16()?;
        effect.hit_solid_effect_id = reader.read_u16()?;
        effect.hit_lava_effect_id = reader.read_u16()?;
        effect.hit_water_effect_id = reader.read_u16()?;
        for _ in 0..8 {
            let id = reader.read_u16()?;
            if id > 0 {
                effect.generate_ids.push(id);
            }
        }
        effect.outer_origin_range = reader.read_u16()?;
        effect.lower_height_limit = reader.read_u16()? as i16;
        effect.upper_height_limit = reader.read_u16()? as i16;
        effect.orientation_range = reader.read_u16()?;
        effect.sprite_spin_rate_range = reader.read_u16()?;
        effect.whirlpool_rate = reader.read_u16()?;
        effect.directional_spread = reader.read_u16()?;
        effect.circular_path_rate = reader.read_u16()?;
        effect.inner_origin_range = reader.read_u16()?;
        effect.generate_randomness = reader.read_u16()?;
        effect.misc2 = reader.read_u16()?;
        effect.misc3 = reader.read_u16()?;
        effect.generation_type = reader.read_u8()?;
        effect.elements_per_turn = reader.read_u8()?;
        effect.unknown3 = reader.read_u16()?;

        check_offset(header, &mut reader, offset)?;
        result.push(effect);
    }
    Ok(result)
}

/// Порт `KeeperSpell` (+`TargetRule`/`CastRule`/`HandAnimId` — сырые значения).
#[derive(Debug, Clone, Default)]
pub struct KeeperSpell {
    pub name: String,
    pub gui_icon: Option<ArtResource>,
    pub editor_icon: Option<ArtResource>,
    pub xc8: i32,
    pub recharge_time: f32,
    pub shot_data1: i32,
    pub shot_data2: i32,
    pub research_time: u16,
    /// Порт `KeeperSpell.TargetRule` (сырое значение).
    pub target_rule: u8,
    pub order_in_editor: u8,
    /// Порт `KeeperSpell.KeeperSpellFlag`.
    pub flags: u32,
    pub xe0_unreferenced: u16,
    pub mana_drain: u16,
    pub tooltip_string_id: u16,
    pub name_string_id: u16,
    pub general_description_string_id: u16,
    pub strength_string_id: u16,
    pub weakness_string_id: u16,
    pub keeper_spell_id: u8,
    /// Порт `KeeperSpell.CastRule` (сырое значение).
    pub cast_rule: u8,
    pub shot_type_id: u8,
    pub sound_category: String,
    pub bonus_r_time: u16,
    pub bonus_shot_type_id: u8,
    pub bonus_shot_data1: i32,
    pub bonus_shot_data2: i32,
    pub mana_cost: i32,
    pub bonus_icon: Option<ArtResource>,
    pub sound_category_gui: String,
    /// Порт `KeeperSpell.HandAnimId` (сырое значение).
    pub hand_anim_id: u8,
    pub no_go_hand_anim_id: u8,
}

/// Порт `KeeperSpell.TargetRule`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeeperSpellTargetRule {
    None,
    OwnCreatures,
    EnemyCreatures,
    AllCreatures,
    Land,
    All,
    Posession,
}

impl KeeperSpellTargetRule {
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::OwnCreatures,
            2 => Self::EnemyCreatures,
            3 => Self::AllCreatures,
            4 => Self::Land,
            5 => Self::All,
            6 => Self::Posession,
            _ => return None,
        })
    }

    pub fn value(self) -> u8 {
        match self {
            Self::None => 0,
            Self::OwnCreatures => 1,
            Self::EnemyCreatures => 2,
            Self::AllCreatures => 3,
            Self::Land => 4,
            Self::All => 5,
            Self::Posession => 6,
        }
    }
}

/// Порт `KeeperSpell.CastRule`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeeperSpellCastRule {
    None,
    OwnLand,
    OwnAndNeutralLand,
    EnemyLand,
    AnyLand,
    Anywhere,
}

impl KeeperSpellCastRule {
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::OwnLand,
            2 => Self::OwnAndNeutralLand,
            3 => Self::EnemyLand,
            4 => Self::AnyLand,
            5 => Self::Anywhere,
            _ => return None,
        })
    }

    pub fn value(self) -> u8 {
        match self {
            Self::None => 0,
            Self::OwnLand => 1,
            Self::OwnAndNeutralLand => 2,
            Self::EnemyLand => 3,
            Self::AnyLand => 4,
            Self::Anywhere => 5,
        }
    }
}

/// Порт `KeeperSpell.HandAnimId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeeperSpellHandAnimId {
    Null,
    Point,
}

impl KeeperSpellHandAnimId {
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Null,
            1 => Self::Point,
            _ => return None,
        })
    }

    pub fn value(self) -> u8 {
        match self {
            Self::Null => 0,
            Self::Point => 1,
        }
    }
}

impl KeeperSpell {
    pub fn parsed_target_rule(&self) -> Option<KeeperSpellTargetRule> {
        KeeperSpellTargetRule::from_value(self.target_rule)
    }
    pub fn parsed_cast_rule(&self) -> Option<KeeperSpellCastRule> {
        KeeperSpellCastRule::from_value(self.cast_rule)
    }
    pub fn parsed_hand_anim_id(&self) -> Option<KeeperSpellHandAnimId> {
        KeeperSpellHandAnimId::from_value(self.hand_anim_id)
    }
    pub fn parsed_no_go_hand_anim_id(&self) -> Option<KeeperSpellHandAnimId> {
        KeeperSpellHandAnimId::from_value(self.no_go_hand_anim_id)
    }
}

/// Порт `KwdFile.readKeeperSpells`.
pub fn read_keeper_spells(
    header: &KwdHeader,
    r: &mut ByteReader,
) -> Result<Vec<KeeperSpell>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut spell = KeeperSpell::default();

        spell.name = java_trim(&reader.read_string(32)?).to_string();
        spell.gui_icon = read_art_resource(&mut reader)?;
        spell.editor_icon = read_art_resource(&mut reader)?;
        spell.xc8 = reader.read_i32()?;
        spell.recharge_time = reader.read_i32_as_float()?;
        spell.shot_data1 = reader.read_i32()?;
        spell.shot_data2 = reader.read_i32()?;
        spell.research_time = reader.read_u16()?;
        spell.target_rule = reader.read_u8()?;
        spell.order_in_editor = reader.read_u8()?;
        spell.flags = reader.read_u32()? & keeper_spell_flag::MASK;
        spell.xe0_unreferenced = reader.read_u16()?;
        spell.mana_drain = reader.read_u16()?;
        spell.tooltip_string_id = reader.read_u16()?;
        spell.name_string_id = reader.read_u16()?;
        spell.general_description_string_id = reader.read_u16()?;
        spell.strength_string_id = reader.read_u16()?;
        spell.weakness_string_id = reader.read_u16()?;
        spell.keeper_spell_id = reader.read_u8()?;
        spell.cast_rule = reader.read_u8()?;
        spell.shot_type_id = reader.read_u8()?;
        spell.sound_category = java_trim(&reader.read_string(32)?).to_string();
        spell.bonus_r_time = reader.read_u16()?;
        spell.bonus_shot_type_id = reader.read_u8()?;
        spell.bonus_shot_data1 = reader.read_i32()?;
        spell.bonus_shot_data2 = reader.read_i32()?;
        spell.mana_cost = reader.read_i32()?;
        spell.bonus_icon = read_art_resource(&mut reader)?;
        spell.sound_category_gui = java_trim(&reader.read_string(32)?).to_string();
        spell.hand_anim_id = reader.read_u8()?;
        spell.no_go_hand_anim_id = reader.read_u8()?;

        check_offset(header, &mut reader, offset)?;
        result.push(spell);
    }
    Ok(result)
}

/// Java `Door.DoorFlag`.
pub mod door_flag {
    pub const IS_SECRET: u32 = 0x0020;
    pub const IS_BARRICADE: u32 = 0x0040;
    pub const IS_GOOD: u32 = 0x0080;

    /// Объединение объявленных битов.
    pub const MASK: u32 = IS_SECRET | IS_BARRICADE | IS_GOOD;
}

/// Java `Trap.TrapFlag`.
pub mod trap_flag {
    pub const DIE_WHEN_TRIGGERED: u32 = 0x00001;
    pub const REVEAL_WHEN_FIRED: u32 = 0x00002;
    pub const UNKNOWN1: u32 = 0x00008;
    pub const DISARMABLE: u32 = 0x00010;
    pub const INVISIBLE: u32 = 0x00020;
    pub const TRACK_NEAREST_TARGET: u32 = 0x00080;
    pub const REQUIRE_MANA: u32 = 0x00100;
    pub const LOOP_FIRE_ANIMATION: u32 = 0x00200;
    pub const UNKNOWN2: u32 = 0x00400;
    pub const GUARD_POST: u32 = 0x00800;
    pub const OBSTACLE: u32 = 0x01000;
    pub const DOOR_TRAP: u32 = 0x02000;
    pub const IS_GOOD: u32 = 0x08000;
    pub const FIRST_PERSON_OBSTACLE: u32 = 0x10000;
    pub const SOLID_OBSTACLE: u32 = 0x20000;

    /// Объединение объявленных битов.
    pub const MASK: u32 = DIE_WHEN_TRIGGERED
        | REVEAL_WHEN_FIRED
        | UNKNOWN1
        | DISARMABLE
        | INVISIBLE
        | TRACK_NEAREST_TARGET
        | REQUIRE_MANA
        | LOOP_FIRE_ANIMATION
        | UNKNOWN2
        | GUARD_POST
        | OBSTACLE
        | DOOR_TRAP
        | IS_GOOD
        | FIRST_PERSON_OBSTACLE
        | SOLID_OBSTACLE;
}

/// Java `Shot.ShotFlag`.
pub mod shot_flag {
    pub const DIE_WHEN_HIT_SOLID: u32 = 0x0001;
    pub const DIE_WHEN_HIT_THING: u32 = 0x0002;
    pub const DIE_OVER_TIME: u32 = 0x0004;
    pub const BOUNCE: u32 = 0x0008;
    pub const THROWN_PROJECTILE: u32 = 0x0010;
    pub const MOVE_TOWARDS_TARGET: u32 = 0x0020;
    pub const KILL_EFFECTS_WHEN_DEAD: u32 = 0x0040;
    pub const PASS_ON_SHOT_VELOCITY_TO_CREATION_EFFECT: u32 = 0x0080;
    pub const RECOIL: u32 = 0x0100;

    /// Объединение объявленных битов.
    pub const MASK: u32 = DIE_WHEN_HIT_SOLID
        | DIE_WHEN_HIT_THING
        | DIE_OVER_TIME
        | BOUNCE
        | THROWN_PROJECTILE
        | MOVE_TOWARDS_TARGET
        | KILL_EFFECTS_WHEN_DEAD
        | PASS_ON_SHOT_VELOCITY_TO_CREATION_EFFECT
        | RECOIL;
}

/// Java `Shot.ShotProcessFlag`.
pub mod shot_process_flag {
    pub const NO_PROCESSING: u32 = 0x0001;
    pub const CONSTANT: u32 = 0x0002;
    pub const HIT_COLLIDE_THING: u32 = 0x0004;
    pub const HIT_SOLID: u32 = 0x0008;
    pub const HIT_WATER: u32 = 0x0010;
    pub const HIT_LAVA: u32 = 0x0020;
    pub const AT_START: u32 = 0x0040;
    pub const AT_END: u32 = 0x0080;
    pub const HIT_THING: u32 = 0x0100;

    /// Объединение объявленных битов.
    pub const MASK: u32 = NO_PROCESSING
        | CONSTANT
        | HIT_COLLIDE_THING
        | HIT_SOLID
        | HIT_WATER
        | HIT_LAVA
        | AT_START
        | AT_END
        | HIT_THING;
}

/// Java `CreatureSpell.CreatureSpellFlag`.
pub mod creature_spell_flag {
    pub const IS_ATTACKING: u32 = 0x0001;
    pub const IS_DEFENSIVE: u32 = 0x0002;
    pub const CREATURE: u32 = 0x0004;
    pub const CAST_ONLY_ON_CREATURES: u32 = 0x0008;
    pub const IMP_TELEPORT: u32 = 0x0020;
    pub const IMP_HASTE: u32 = 0x0040;
    pub const CAST_ON_SELF: u32 = 0x0080;
    pub const CAST_ON_OTHERS: u32 = 0x0100;

    /// Объединение объявленных битов.
    pub const MASK: u32 = IS_ATTACKING
        | IS_DEFENSIVE
        | CREATURE
        | CAST_ONLY_ON_CREATURES
        | IMP_TELEPORT
        | IMP_HASTE
        | CAST_ON_SELF
        | CAST_ON_OTHERS;
}

/// Java `KeeperSpell.KeeperSpellFlag`.
pub mod keeper_spell_flag {
    pub const CREATE_WORKER: u32 = 0x0002;
    pub const ATTACKING: u32 = 0x0004;
    pub const DEFENSIVE: u32 = 0x0008;
    pub const DONT_CAST_ON_CREATURES: u32 = 0x0010;

    /// Объединение объявленных битов.
    pub const MASK: u32 = CREATE_WORKER | ATTACKING | DEFENSIVE | DONT_CAST_ON_CREATURES;
}

/// Java `Effect.EffectFlag`.
pub mod effect_flag {
    pub const DIE_WHEN_HIT_SOLID: u32 = 0x0001;
    pub const SHRINK: u32 = 0x0002;
    pub const EXPAND: u32 = 0x0004;
    pub const DIRECTIONAL_FRICTION: u32 = 0x0010;
    pub const EXPAND_THEN_SHRINK: u32 = 0x0020;
    pub const GENERATE_EFFECTS: u32 = 0x0040;
    pub const GENERATE_EFFECT_ELEMENTS: u32 = 0x0080;
    pub const PASS_ON_VELOCITY: u32 = 0x0100;
    pub const UNIFORM_DISTRIBUTION: u32 = 0x0200;
    pub const RANDOM_DISTRIBUTION: u32 = 0x0400;
    pub const FADE_IN: u32 = 0x0800;
    pub const FADE_OUT: u32 = 0x1000;
    pub const FADE_IN_OUT: u32 = 0x2000;
    pub const USE_GENERATION_SCALE: u32 = 0x4000;
    pub const ALWAYS_TRIGGER: u32 = 0x8000;

    /// Объединение объявленных битов.
    pub const MASK: u32 = DIE_WHEN_HIT_SOLID
        | SHRINK
        | EXPAND
        | DIRECTIONAL_FRICTION
        | EXPAND_THEN_SHRINK
        | GENERATE_EFFECTS
        | GENERATE_EFFECT_ELEMENTS
        | PASS_ON_VELOCITY
        | UNIFORM_DISTRIBUTION
        | RANDOM_DISTRIBUTION
        | FADE_IN
        | FADE_OUT
        | FADE_IN_OUT
        | USE_GENERATION_SCALE
        | ALWAYS_TRIGGER;
}

/// Java `EffectElement.EffectElementFlag`.
pub mod effect_element_flag {
    pub const DIE_WHEN_HIT_SOLID: u32 = 0x0001;
    pub const SHRINK: u32 = 0x0002;
    pub const EXPAND: u32 = 0x0004;
    pub const FADE: u32 = 0x0008;
    pub const DIRECTIONAL_FRICTION: u32 = 0x0010;
    pub const CAN_BE_DISTURBED: u32 = 0x0020;
    pub const ROTATE_TO_MOVEMENT_DIRECTION: u32 = 0x0040;
    pub const ALWAYS_TRIGGER: u32 = 0x0200;

    /// Объединение объявленных битов.
    pub const MASK: u32 = DIE_WHEN_HIT_SOLID
        | SHRINK
        | EXPAND
        | FADE
        | DIRECTIONAL_FRICTION
        | CAN_BE_DISTURBED
        | ROTATE_TO_MOVEMENT_DIRECTION
        | ALWAYS_TRIGGER;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kwd::MapDataType;

    fn header(id: MapDataType, data_len: usize) -> KwdHeader {
        KwdHeader {
            id,
            size: 56 + data_len as u64,
            header_size: 56,
            check_one: 0,
            item_count: 1,
            width: 0,
            height: 0,
            unknown: 0,
            date_created: None,
            date_modified: None,
            check_two: 0,
            data_size: data_len as u32,
        }
    }

    #[test]
    fn door_flags_masked_and_unknown_material_continues() {
        let mut data = vec![0u8; 700];
        data[550] = 99; // Material: parseEnum -> null, мы храним Unknown
        data[552..556].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&data);
        let doors = read_doors(&header(MapDataType::DOORS, data.len()), &mut r).unwrap();
        assert_eq!(doors[0].flags, door_flag::MASK);
        assert_eq!(doors[0].flags, 0xE0);
        assert_eq!(doors[0].material, Material::Unknown(99));
    }

    #[test]
    fn trap_flags_masked_and_unknown_trigger_type_is_none() {
        let mut data = vec![0u8; 600];
        data[492..496].copy_from_slice(&u32::MAX.to_le_bytes());
        data[523] = 99; // TriggerType
        let mut r = ByteReader::new(&data);
        let traps = read_traps(&header(MapDataType::TRAPS, data.len()), &mut r).unwrap();
        assert_eq!(traps[0].flags, trap_flag::MASK);
        assert_eq!(traps[0].flags & 0x4, 0);
        assert_eq!(traps[0].parsed_trigger_type(), None);
        assert_eq!(
            TrapTriggerType::from_value(3),
            Some(TrapTriggerType::Trigger)
        );
    }

    #[test]
    fn shot_flags_masked_and_enum_fields_parsed() {
        let mut data = vec![0u8; 500];
        data[160..164].copy_from_slice(&u32::MAX.to_le_bytes());
        data[168..172].copy_from_slice(&u32::MAX.to_le_bytes());
        data[197] = 99; // DamageType: неизвестен
        data[198] = 2; // CollideType::ENEMY_CREATURES
        data[199] = 39; // ProcessType::JACK_IN_THE_BOX
        data[200] = 15; // AttackCategory::MELEE_SCYTHE
        let mut r = ByteReader::new(&data);
        let shots = read_shots(&header(MapDataType::SHOTS, data.len()), &mut r).unwrap();
        assert_eq!(shots[0].shot_process_flags, shot_process_flag::MASK);
        assert_eq!(shots[0].flags, shot_flag::MASK);
        assert_eq!(shots[0].parsed_damage_type(), None);
        assert_eq!(
            shots[0].parsed_collide_type(),
            Some(ShotCollideType::EnemyCreatures)
        );
        assert_eq!(
            shots[0].parsed_process_type(),
            Some(ShotProcessType::JackInTheBox)
        );
        assert_eq!(
            shots[0].parsed_attack_category(),
            Some(ShotAttackCategory::MeleeScythe)
        );
    }

    #[test]
    fn creature_spell_flags_masked() {
        let mut data = vec![0u8; 400];
        data[212..216].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&data);
        let spells =
            read_creature_spells(&header(MapDataType::CREATURE_SPELLS, data.len()), &mut r)
                .unwrap();
        assert_eq!(spells[0].flags, creature_spell_flag::MASK);
        assert_eq!(spells[0].flags, 0x1EF);
    }

    #[test]
    fn effect_element_and_effect_flags_masked() {
        let mut element = vec![0u8; 400];
        element[156..160].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&element);
        let elements =
            read_effect_elements(&header(MapDataType::EFFECT_ELEMENTS, element.len()), &mut r)
                .unwrap();
        assert_eq!(elements[0].flags, effect_element_flag::MASK);

        let mut effect = vec![0u8; 500];
        effect[180..184].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&effect);
        let effects = read_effects(&header(MapDataType::EFFECTS, effect.len()), &mut r).unwrap();
        assert_eq!(effects[0].flags, effect_flag::MASK);
    }

    #[test]
    fn keeper_spell_flags_and_enums() {
        let mut data = vec![0u8; 500];
        data[218] = 6; // TargetRule::POSESSION
        data[220..224].copy_from_slice(&u32::MAX.to_le_bytes());
        data[239] = 99; // CastRule: неизвестен
        data[404] = 1; // HandAnimId::POINT
        let mut r = ByteReader::new(&data);
        let spells =
            read_keeper_spells(&header(MapDataType::KEEPER_SPELLS, data.len()), &mut r).unwrap();
        assert_eq!(spells[0].flags, keeper_spell_flag::MASK);
        assert_eq!(spells[0].flags, 0x1E);
        assert_eq!(
            spells[0].parsed_target_rule(),
            Some(KeeperSpellTargetRule::Posession)
        );
        assert_eq!(spells[0].parsed_cast_rule(), None);
        assert_eq!(
            spells[0].parsed_hand_anim_id(),
            Some(KeeperSpellHandAnimId::Point)
        );
    }
}
