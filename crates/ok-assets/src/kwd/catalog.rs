//! Порты каталогов: `Room`, `GameObject` (+`Material`), `Player` (+`AI`).
//!
//! Оригинал: `toniarts.openkeeper.tools.convert.map`, Copyright (C) 2014-2015
//! OpenKeeper, GPL-3.0-or-later.
#![allow(clippy::field_reassign_with_default)]

use super::art::{read_art_resource, read_color, read_light, ArtResource, Light};
use super::{check_offset, KwdError, KwdHeader};
use crate::bytes::{java_trim, ByteReader};
use log::warn;

/// Порт `Room.TileConstruction` (значения 1..13, как в оригинале).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileConstruction {
    Complete,
    Quad,
    ThreeByThree,
    ThreeByThreeRotated,
    Normal,
    CenterPool,
    DoubleQuad,
    FiveByFiveRotated,
    HeroGate,
    HeroGateTile,
    HeroGateTwoByTwo,
    HeroGateFrontEnd,
    HeroGateThreeByOne,
    Unknown(u8),
}

impl TileConstruction {
    #[allow(dead_code)]
    pub fn from_raw(raw: u8) -> Self {
        match raw {
            1 => Self::Complete,
            2 => Self::Quad,
            3 => Self::ThreeByThree,
            4 => Self::ThreeByThreeRotated,
            5 => Self::Normal,
            6 => Self::CenterPool,
            7 => Self::DoubleQuad,
            8 => Self::FiveByFiveRotated,
            9 => Self::HeroGate,
            10 => Self::HeroGateTile,
            11 => Self::HeroGateTwoByTwo,
            12 => Self::HeroGateFrontEnd,
            13 => Self::HeroGateThreeByOne,
            other => Self::Unknown(other),
        }
    }
}

/// Порт `Room.RoomFlag` — битовые значения.
pub mod room_flag {
    pub const PLACEABLE_ON_WATER: u32 = 0x0001;
    pub const PLACEABLE_ON_LAVA: u32 = 0x0002;
    pub const PLACEABLE_ON_LAND: u32 = 0x0004;
    pub const HAS_WALLS: u32 = 0x0008;
    pub const CENTRE: u32 = 0x0010;
    pub const SPECIAL_TILES: u32 = 0x0020;
    pub const NORMAL_TILES: u32 = 0x0040;
    pub const BUILDABLE: u32 = 0x0080;
    pub const SPECIAL_WALLS: u32 = 0x0100;
    pub const TORCH_COLOR_RED: u32 = 0x0200;
    pub const TORCH_COLOR_GREEN: u32 = 0x0400;
    pub const TORCH_COLOR_BLUE: u32 = 0x0800;
    pub const HAS_FLAME: u32 = 0x1000;
    pub const IS_GOOD: u32 = 0x2000;

    /// Объединение объявленных битов (Java `parseFlagValue` отбрасывает
    /// необъявленные).
    pub const MASK: u32 = PLACEABLE_ON_WATER
        | PLACEABLE_ON_LAVA
        | PLACEABLE_ON_LAND
        | HAS_WALLS
        | CENTRE
        | SPECIAL_TILES
        | NORMAL_TILES
        | BUILDABLE
        | SPECIAL_WALLS
        | TORCH_COLOR_RED
        | TORCH_COLOR_GREEN
        | TORCH_COLOR_BLUE
        | HAS_FLAME
        | IS_GOOD;
}

/// Порт `Room` (структура RoomBlock).
#[derive(Debug, Clone, Default)]
pub struct Room {
    pub name: String,
    pub gui_icon: Option<ArtResource>,
    pub editor_icon: Option<ArtResource>,
    pub complete_resource: Option<ArtResource>,
    pub straight_resource: Option<ArtResource>,
    pub inside_corner_resource: Option<ArtResource>,
    pub unknown_resource: Option<ArtResource>,
    pub outside_corner_resource: Option<ArtResource>,
    pub wall_resource: Option<ArtResource>,
    pub cap_resource: Option<ArtResource>,
    pub ceiling_resource: Option<ArtResource>,
    pub ceiling_height: f32,
    pub research_time: u16,
    pub torch_intensity: u16,
    pub flags: u32,
    pub tooltip_string_id: u16,
    pub name_string_id: u16,
    pub cost: u16,
    pub fight_effect_id: u16,
    pub general_description_string_id: u16,
    pub strength_string_id: u16,
    pub torch_height: f32,
    pub effects: [u16; 8],
    pub room_id: u8,
    pub return_percentage: u8,
    pub terrain_id: u8,
    pub tile_construction: TileConstruction,
    /// `Room.createdCreatureId` (`short` в Java; в файле один байт).
    pub created_creature_id: i16,
    pub torch_color: super::art::Color,
    pub objects: [u8; 8],
    pub sound_category: String,
    pub order_in_editor: u8,
    pub torch_radius: f32,
    pub torch: Option<ArtResource>,
    pub recommended_size_x: u8,
    pub recommended_size_y: u8,
    pub health_gain: i16,
}

impl Room {
    pub fn has_flag(&self, flag: u32) -> bool {
        (self.flags & flag) == flag
    }
}

/// Порт `KwdFile.readRooms(KwdHeader, IResourceReader)`.
pub fn read_rooms(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Room>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);

    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut room = Room::default();

        room.name = java_trim(&reader.read_string(32)?).to_string();
        room.gui_icon = read_art_resource(&mut reader)?;
        room.editor_icon = read_art_resource(&mut reader)?;
        room.complete_resource = read_art_resource(&mut reader)?;
        room.straight_resource = read_art_resource(&mut reader)?;
        room.inside_corner_resource = read_art_resource(&mut reader)?;
        room.unknown_resource = read_art_resource(&mut reader)?;
        room.outside_corner_resource = read_art_resource(&mut reader)?;
        room.wall_resource = read_art_resource(&mut reader)?;
        room.cap_resource = read_art_resource(&mut reader)?;
        room.ceiling_resource = read_art_resource(&mut reader)?;
        room.ceiling_height = reader.read_i32_as_float()?;
        room.research_time = reader.read_u16()?;
        room.torch_intensity = reader.read_u16()?;
        room.flags = reader.read_u32()? & room_flag::MASK;
        room.tooltip_string_id = reader.read_u16()?;
        room.name_string_id = reader.read_u16()?;
        room.cost = reader.read_u16()?;
        room.fight_effect_id = reader.read_u16()?;
        room.general_description_string_id = reader.read_u16()?;
        room.strength_string_id = reader.read_u16()?;
        room.torch_height = reader.read_i16_as_float()?;
        for slot in &mut room.effects {
            *slot = reader.read_u16()?;
        }
        room.room_id = reader.read_u8()?;
        room.return_percentage = reader.read_u8()?;
        room.terrain_id = reader.read_u8()?;
        room.tile_construction = TileConstruction::from_raw(reader.read_u8()?);
        room.created_creature_id = i16::from(reader.read_u8()?);
        // Редактор хранит цвет без флага (см. Room.RoomFlag.TORCH_COLOR_*)
        room.torch_color = read_color(&mut reader)?;
        for slot in &mut room.objects {
            *slot = reader.read_u8()?;
        }
        room.sound_category = java_trim(&reader.read_string(32)?).to_string();
        room.order_in_editor = reader.read_u8()?;
        room.torch_radius = reader.read_i32_as_float()?;
        room.torch = read_art_resource(&mut reader)?;
        room.recommended_size_x = reader.read_u8()?;
        room.recommended_size_y = reader.read_u8()?;
        room.health_gain = reader.read_u16()? as i16;

        check_offset(header, &mut reader, offset)?;
        result.push(room);
    }
    Ok(result)
}

/// Порт `Material` (0..7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub enum Material {
    #[default]
    None,
    Flesh,
    Rock,
    Wood,
    Metal1,
    Metal2,
    Magic,
    Glass,
    Unknown(u8),
}

impl Default for TileConstruction {
    fn default() -> Self {
        Self::Unknown(0)
    }
}


impl Material {
    #[allow(dead_code)]
    pub fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::None,
            1 => Self::Flesh,
            2 => Self::Rock,
            3 => Self::Wood,
            4 => Self::Metal1,
            5 => Self::Metal2,
            6 => Self::Magic,
            7 => Self::Glass,
            other => Self::Unknown(other),
        }
    }
}

/// Порт `GameObject.ObjectFlag` — битовые значения.
pub mod object_flag {
    pub const DIE_OVER_TIME: u32 = 0x0000_0001;
    pub const DIE_OVER_TIME_IF_NOT_IN_ROOM: u32 = 0x0000_0002;
    pub const OBJECT_TYPE_SPECIAL: u32 = 0x0000_0004;
    pub const OBJECT_TYPE_SPELL_BOOK: u32 = 0x0000_0008;
    pub const OBJECT_TYPE_CRATE: u32 = 0x0000_0010;
    pub const OBJECT_TYPE_LAIR: u32 = 0x0000_0020;
    pub const OBJECT_TYPE_GOLD: u32 = 0x0000_0040;
    pub const OBJECT_TYPE_FOOD: u32 = 0x0000_0080;
    pub const CAN_BE_PICKED_UP: u32 = 0x0000_0100;
    pub const CAN_BE_SLAPPED: u32 = 0x0000_0200;
    pub const DIE_WHEN_SLAPPED: u32 = 0x0000_0400;
    pub const OBJECT_TYPE_LEVEL_GEM: u32 = 0x0000_1000;
    pub const CAN_BE_DROPPED_ON_ANY_LAND: u32 = 0x0000_2000;
    pub const OBSTACLE: u32 = 0x0000_4000;
    pub const BOUNCE: u32 = 0x0000_8000;
    pub const BOULDER_CAN_ROLL_THROUGH: u32 = 0x0001_0000;
    pub const BOULDER_DESTROYS: u32 = 0x0002_0000;
    pub const PILLAR: u32 = 0x0004_0000;
    pub const DOOR_KEY: u32 = 0x0010_0000;
    pub const DAMAGEABLE: u32 = 0x0020_0000;
    pub const HIGHLIGHTABLE: u32 = 0x0040_0000;
    pub const PLACEABLE: u32 = 0x0080_0000;
    pub const FIRST_PERSON_OBSTACLE: u32 = 0x0100_0000;
    pub const SOLID_OBSTACLE: u32 = 0x0200_0000;
    pub const CAST_SHADOWS: u32 = 0x0400_0000;

    /// Объединение объявленных битов.
    pub const MASK: u32 = DIE_OVER_TIME
        | DIE_OVER_TIME_IF_NOT_IN_ROOM
        | OBJECT_TYPE_SPECIAL
        | OBJECT_TYPE_SPELL_BOOK
        | OBJECT_TYPE_CRATE
        | OBJECT_TYPE_LAIR
        | OBJECT_TYPE_GOLD
        | OBJECT_TYPE_FOOD
        | CAN_BE_PICKED_UP
        | CAN_BE_SLAPPED
        | DIE_WHEN_SLAPPED
        | OBJECT_TYPE_LEVEL_GEM
        | CAN_BE_DROPPED_ON_ANY_LAND
        | OBSTACLE
        | BOUNCE
        | BOULDER_CAN_ROLL_THROUGH
        | BOULDER_DESTROYS
        | PILLAR
        | DOOR_KEY
        | DAMAGEABLE
        | HIGHLIGHTABLE
        | PLACEABLE
        | FIRST_PERSON_OBSTACLE
        | SOLID_OBSTACLE
        | CAST_SHADOWS;
}

/// Порт `GameObject` (структура объекта карты).
#[derive(Debug, Clone, Default)]
pub struct GameObject {
    pub name: String,
    pub mesh_resource: Option<ArtResource>,
    pub gui_icon_resource: Option<ArtResource>,
    pub in_hand_icon_resource: Option<ArtResource>,
    pub in_hand_mesh_resource: Option<ArtResource>,
    pub k_unknown_resource: Option<ArtResource>,
    /// Только ненулевые ресурсы, как в оригинале.
    pub additional_resources: Vec<ArtResource>,
    pub light: Light,
    pub width: f32,
    pub height: f32,
    pub mass: f32,
    pub speed: f32,
    pub air_friction: f32, // Java: float (int/65536f)
    pub material: Material,
    pub unknown3: [u8; 3],
    pub flags: u32,
    pub hp: u16,
    pub max_angle: u16,
    pub x34c: u16,
    pub mana_value: u16,
    pub tooltip_string_id: u16,
    pub name_string_id: u16,
    pub slap_effect_id: u16,
    pub death_effect_id: u16,
    pub misc_effect_id: u16,
    pub object_id: u8,
    /// Порт `GameObject.State` (сырое значение).
    pub start_state: u8,
    pub room_capacity: u8,
    pub pick_up_priority: u8,
    pub sound_category: String,
}

impl GameObject {
    pub fn has_flag(&self, flag: u32) -> bool {
        (self.flags & flag) == flag
    }
}

/// Порт `KwdFile.readObjects(KwdHeader, IResourceReader)`.
pub fn read_objects(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<GameObject>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);

    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut object = GameObject::default();

        object.name = java_trim(&reader.read_string(32)?).to_string();
        object.mesh_resource = read_art_resource(&mut reader)?;
        object.gui_icon_resource = read_art_resource(&mut reader)?;
        object.in_hand_icon_resource = read_art_resource(&mut reader)?;
        object.in_hand_mesh_resource = read_art_resource(&mut reader)?;
        object.k_unknown_resource = read_art_resource(&mut reader)?;
        for _ in 0..4 {
            if let Some(resource) = read_art_resource(&mut reader)? {
                object.additional_resources.push(resource);
            }
        }
        object.light = read_light(&mut reader)?;
        object.width = reader.read_i32_as_float()?;
        object.height = reader.read_i32_as_float()?;
        object.mass = reader.read_i32_as_float()?;
        object.speed = reader.read_i32_as_float()?;
        object.air_friction = reader.read_i32_as_double()? as f32;
        object.material = Material::from_raw(reader.read_u8()?);
        for slot in &mut object.unknown3 {
            *slot = reader.read_u8()?;
        }
        object.flags = reader.read_u32()? & object_flag::MASK;
        object.hp = reader.read_u16()?;
        object.max_angle = reader.read_u16()?;
        object.x34c = reader.read_u16()?;
        object.mana_value = reader.read_u16()?;
        object.tooltip_string_id = reader.read_u16()?;
        object.name_string_id = reader.read_u16()?;
        object.slap_effect_id = reader.read_u16()?;
        object.death_effect_id = reader.read_u16()?;
        object.misc_effect_id = reader.read_u16()?;
        object.object_id = reader.read_u8()?;
        object.start_state = reader.read_u8()?;
        object.room_capacity = reader.read_u8()?;
        object.pick_up_priority = reader.read_u8()?;
        object.sound_category = java_trim(&reader.read_string(32)?).to_string();

        check_offset(header, &mut reader, offset)?;
        result.push(object);
    }
    Ok(result)
}

/// Порт `AI.AIType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiType {
    #[default]
    MasterKeeper,
    Conqueror,
    Psychotic,
    Stalwart,
    Greyman,
    Idiot,
    Guardian,
    ThickSkinned,
    Paranoid,
    /// Неизвестное значение: Java `parseEnum` даёт `null` и чтение
    /// ПРОДОЛЖАЕТСЯ. Храним сырое значение, чтобы не терять данные.
    Unknown(u8),
}

impl AiType {
    /// Порт `IValueEnum.getValue`: значение из файла.
    pub fn from_value(value: u8) -> Option<Self> {
        match Self::from_raw(value) {
            Self::Unknown(_) => None,
            known => Some(known),
        }
    }

    /// Как `readByteAsEnum`, но неизвестное значение не прерывает файл
    /// (Java: `null` + продолжение).
    pub fn from_raw(value: u8) -> Self {
        match value {
            0 => Self::MasterKeeper,
            1 => Self::Conqueror,
            2 => Self::Psychotic,
            3 => Self::Stalwart,
            4 => Self::Greyman,
            5 => Self::Idiot,
            6 => Self::Guardian,
            7 => Self::ThickSkinned,
            8 => Self::Paranoid,
            other => Self::Unknown(other),
        }
    }

    pub fn value(self) -> u8 {
        match self {
            Self::MasterKeeper => 0,
            Self::Conqueror => 1,
            Self::Psychotic => 2,
            Self::Stalwart => 3,
            Self::Greyman => 4,
            Self::Idiot => 5,
            Self::Guardian => 6,
            Self::ThickSkinned => 7,
            Self::Paranoid => 8,
            Self::Unknown(raw) => raw,
        }
    }

    /// Порт `AI.AIType.getTranslationKey`.
    pub fn translation_key(self) -> &'static str {
        match self {
            Self::MasterKeeper => "1604",
            Self::Conqueror => "1605",
            Self::Psychotic => "1606",
            Self::Stalwart => "1607",
            Self::Greyman => "1608",
            Self::Idiot => "1609",
            Self::Guardian => "1610",
            Self::ThickSkinned => "1611",
            Self::Paranoid => "1612",
            Self::Unknown(_) => "",
        }
    }
}

/// Порт `AI.AIType.toString`: имя в нижнем регистре, слова с заглавной.
impl std::fmt::Display for AiType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::MasterKeeper => "Master Keeper",
            Self::Conqueror => "Conqueror",
            Self::Psychotic => "Psychotic",
            Self::Stalwart => "Stalwart",
            Self::Greyman => "Greyman",
            Self::Idiot => "Idiot",
            Self::Guardian => "Guardian",
            Self::ThickSkinned => "Thick Skinned",
            Self::Paranoid => "Paranoid",
            Self::Unknown(raw) => return write!(f, "Unknown({raw})"),
        };
        f.write_str(name)
    }
}

/// Порт `AI` — параметры компьютерного игрока.
///
/// Остальные именованные enum'ы оригинала (CorridorStyle, …) пока хранятся
/// как сырые значения; имена добавятся вместе с ИИ-системой.
#[derive(Debug, Clone, Default)]
pub struct Ai {
    /// Порт `AI.AIType` (0 = MASTER_KEEPER и пр.).
    pub ai_type: AiType,
    pub speed: u8,
    pub openness: u8,
    pub remove_call_to_arms_if_total_creatures_less_than: u8,
    pub build_lost_room_after_seconds: u8,
    pub unknown1: [u8; 3],
    pub create_empty_areas_when_idle: bool,
    pub build_bigger_lair_after_claiming_portal: bool,
    pub sell_captured_rooms_if_low_on_gold: bool,
    pub min_time_before_placing_researched_room: u8,
    pub default_size: u8,
    pub tiles_left_between_rooms: u8,
    pub distance_between_rooms_that_should_be_close: u8,
    pub corridor_style: u8,
    pub when_more_space_in_room_required: u8,
    pub dig_to_neutral_rooms_within_tiles_of_heart: u8,
    pub build_order: [u8; 15],
    pub flexibility: u8,
    pub dig_to_neutral_rooms_within_tiles_of_claimed_area: u8,
    pub remove_call_to_arms_after_seconds: u16,
    pub boulder_traps_on_long_corridors: bool,
    pub boulder_traps_on_route_to_breach_points: bool,
    pub trap_use_style: u8,
    pub door_trap_preference: u8,
    pub door_usage: u8,
    pub chance_of_looking_to_use_traps_and_doors: u8,
    pub require_min_level_for_creatures: bool,
    pub require_total_threat_greater_than_the_enemy: bool,
    pub require_all_room_types_placed: bool,
    pub require_all_keeper_spells_researched: bool,
    pub only_attack_attackers: bool,
    pub never_attack: bool,
    pub min_level_for_creatures: u8,
    pub total_threat_greater_than_the_enemy: u8,
    pub first_attempt_to_breach_room: u8,
    pub first_dig_to_enemy_point: u8,
    pub breach_at_points_simultaneously: u8,
    pub use_percentage_of_total_creatures_in_first_fight_after_breach: u8,
    pub mana_value: u16,
    pub place_call_to_arms_where_threat_value_is_greater_than: u16,
    pub remove_call_to_arms_if_less_than_enemy_creatures: u8,
    pub remove_call_to_arms_if_less_than_enemy_creatures_within_tiles: u8,
    pub pull_creatures_from_fight_if_outnumbered_and_unable_to_drop_reinforcements: bool,
    pub threat_value_of_dropped_creatures_is_percentage_of_enemy_threat_value: u8,
    pub spell_style: u8,
    pub attempt_to_imprison_percentage_of_enemy_creatures: u8,
    pub if_creature_health_is_percentage_and_not_in_own_room_move_to_lair_or_temple: u8,
    pub gold_value: u16,
    pub try_to_make_unhappy_ones_happy: bool,
    pub try_to_make_angry_ones_happy: bool,
    pub dispose_of_angry_creatures: bool,
    pub dispose_of_rubbish_creatures_if_better_ones_come_along: bool,
    pub disposal_method: u8,
    pub maximum_number_of_imps: u8,
    pub will_not_slap_creatures: bool,
    pub attack_when_number_of_creatures_is_at_least: u8,
    pub use_lightning_if_enemy_is_in_water: bool,
    pub use_sight_of_evil: u8,
    pub use_spells_in_battle: u8,
    pub spells_power_preference: u8,
    pub use_call_to_arms: u8,
    pub unknown2: [u8; 2],
    pub mine_gold_until_gold_held_is_greater_than: u16,
    pub wait_seconds_after_previous_attack_before_attacking_again: u8,
    pub starting_mana: u32,
    pub explore_up_to_tiles_to_find_specials: u8,
    pub imps_to_tiles_ratio: u8,
    pub build_area_start_x: u16,
    pub build_area_start_y: u16,
    pub build_area_end_x: u16,
    pub build_area_end_y: u16,
    pub likelyhood_to_moving_creatures_to_library_for_researching: u8,
    pub chance_of_exploring_to_find_specials: u8,
    pub chance_of_finding_specials_when_exploring: u8,
    pub fate_of_imprisoned_creatures: u8,
}

/// Порт `Player` (запись Players.kld).
#[derive(Debug, Clone, Default)]
pub struct Player {
    pub starting_gold: i32,
    pub ai: bool,
    pub ai_attributes: Ai,
    pub trigger_id: u16,
    pub player_id: u8,
    pub starting_camera_x: u16,
    pub starting_camera_y: u16,
    pub name: String,
}

/// Порт `KwdFile.readPlayers(KwdHeader, IResourceReader)`.
pub fn read_players(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Player>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);

    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut player = Player::default();
        let mut ai = Ai::default();

        player.starting_gold = reader.read_i32()?;
        player.ai = reader.read_i32()? == 1;

        let ai_type_raw = reader.read_u8()?;
        // Java parseEnum: неизвестное значение -> null, чтение продолжается.
        ai.ai_type = AiType::from_raw(ai_type_raw);
        if matches!(ai.ai_type, AiType::Unknown(_)) {
            warn!("Value {ai_type_raw} not specified for enum class AI.AIType!");
        }
        ai.speed = reader.read_u8()?;
        ai.openness = reader.read_u8()?;
        ai.remove_call_to_arms_if_total_creatures_less_than = reader.read_u8()?;
        ai.build_lost_room_after_seconds = reader.read_u8()?;
        for slot in &mut ai.unknown1 {
            *slot = reader.read_u8()?;
        }
        ai.create_empty_areas_when_idle = reader.read_i32()? == 1;
        ai.build_bigger_lair_after_claiming_portal = reader.read_i32()? == 1;
        ai.sell_captured_rooms_if_low_on_gold = reader.read_i32()? == 1;
        ai.min_time_before_placing_researched_room = reader.read_u8()?;
        ai.default_size = reader.read_u8()?;
        ai.tiles_left_between_rooms = reader.read_u8()?;
        ai.distance_between_rooms_that_should_be_close = reader.read_u8()?;
        ai.corridor_style = reader.read_u8()?;
        ai.when_more_space_in_room_required = reader.read_u8()?;
        ai.dig_to_neutral_rooms_within_tiles_of_heart = reader.read_u8()?;
        for slot in &mut ai.build_order {
            *slot = reader.read_u8()?;
        }
        ai.flexibility = reader.read_u8()?;
        ai.dig_to_neutral_rooms_within_tiles_of_claimed_area = reader.read_u8()?;
        ai.remove_call_to_arms_after_seconds = reader.read_u16()?;
        ai.boulder_traps_on_long_corridors = reader.read_i32()? == 1;
        ai.boulder_traps_on_route_to_breach_points = reader.read_i32()? == 1;
        ai.trap_use_style = reader.read_u8()?;
        ai.door_trap_preference = reader.read_u8()?;
        ai.door_usage = reader.read_u8()?;
        ai.chance_of_looking_to_use_traps_and_doors = reader.read_u8()?;
        ai.require_min_level_for_creatures = reader.read_i32()? == 1;
        ai.require_total_threat_greater_than_the_enemy = reader.read_i32()? == 1;
        ai.require_all_room_types_placed = reader.read_i32()? == 1;
        ai.require_all_keeper_spells_researched = reader.read_i32()? == 1;
        ai.only_attack_attackers = reader.read_i32()? == 1;
        ai.never_attack = reader.read_i32()? == 1;
        ai.min_level_for_creatures = reader.read_u8()?;
        ai.total_threat_greater_than_the_enemy = reader.read_u8()?;
        ai.first_attempt_to_breach_room = reader.read_u8()?;
        ai.first_dig_to_enemy_point = reader.read_u8()?;
        ai.breach_at_points_simultaneously = reader.read_u8()?;
        ai.use_percentage_of_total_creatures_in_first_fight_after_breach = reader.read_u8()?;
        ai.mana_value = reader.read_u16()?;
        ai.place_call_to_arms_where_threat_value_is_greater_than = reader.read_u16()?;
        ai.remove_call_to_arms_if_less_than_enemy_creatures = reader.read_u8()?;
        ai.remove_call_to_arms_if_less_than_enemy_creatures_within_tiles = reader.read_u8()?;
        ai.pull_creatures_from_fight_if_outnumbered_and_unable_to_drop_reinforcements =
            reader.read_i32()? == 1;
        ai.threat_value_of_dropped_creatures_is_percentage_of_enemy_threat_value =
            reader.read_u8()?;
        ai.spell_style = reader.read_u8()?;
        ai.attempt_to_imprison_percentage_of_enemy_creatures = reader.read_u8()?;
        ai.if_creature_health_is_percentage_and_not_in_own_room_move_to_lair_or_temple =
            reader.read_u8()?;
        ai.gold_value = reader.read_u16()?;
        ai.try_to_make_unhappy_ones_happy = reader.read_i32()? == 1;
        ai.try_to_make_angry_ones_happy = reader.read_i32()? == 1;
        ai.dispose_of_angry_creatures = reader.read_i32()? == 1;
        ai.dispose_of_rubbish_creatures_if_better_ones_come_along = reader.read_i32()? == 1;
        ai.disposal_method = reader.read_u8()?;
        ai.maximum_number_of_imps = reader.read_u8()?;
        ai.will_not_slap_creatures = reader.read_u8()? == 0;
        ai.attack_when_number_of_creatures_is_at_least = reader.read_u8()?;
        ai.use_lightning_if_enemy_is_in_water = reader.read_i32()? == 1;
        ai.use_sight_of_evil = reader.read_u8()?;
        ai.use_spells_in_battle = reader.read_u8()?;
        ai.spells_power_preference = reader.read_u8()?;
        ai.use_call_to_arms = reader.read_u8()?;
        for slot in &mut ai.unknown2 {
            *slot = reader.read_u8()?;
        }
        ai.mine_gold_until_gold_held_is_greater_than = reader.read_u16()?;
        ai.wait_seconds_after_previous_attack_before_attacking_again = reader.read_u8()?;
        reader.skip(1)?; // Редактор пишет short, DK II читает один байт
        ai.starting_mana = reader.read_u32()?;
        ai.explore_up_to_tiles_to_find_specials = reader.read_u8()?;
        reader.skip(1)?; // Не часть значения
        ai.imps_to_tiles_ratio = reader.read_u8()?;
        reader.skip(1)?; // То же
        ai.build_area_start_x = reader.read_u16()?;
        ai.build_area_start_y = reader.read_u16()?;
        ai.build_area_end_x = reader.read_u16()?;
        ai.build_area_end_y = reader.read_u16()?;
        ai.likelyhood_to_moving_creatures_to_library_for_researching = reader.read_u8()?;
        ai.chance_of_exploring_to_find_specials = reader.read_u8()?;
        ai.chance_of_finding_specials_when_exploring = reader.read_u8()?;
        ai.fate_of_imprisoned_creatures = reader.read_u8()?;
        player.ai_attributes = ai;

        player.trigger_id = reader.read_u16()?;
        player.player_id = reader.read_u8()?;
        player.starting_camera_x = reader.read_u16()?;
        player.starting_camera_y = reader.read_u16()?;
        player.name = java_trim(&reader.read_string(32)?).to_string();

        check_offset(header, &mut reader, offset)?;
        result.push(player);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    use crate::kwd::MapDataType;

    #[test]
    fn ai_type_unknown_does_not_abort() {
        // Java parseEnum -> null; мы сохраняем сырое значение.
        assert_eq!(AiType::from_raw(99), AiType::Unknown(99));
        assert_eq!(AiType::from_value(99), None);
        assert_eq!(AiType::Unknown(99).value(), 99);
        assert_eq!(AiType::Unknown(99).translation_key(), "");
        assert_eq!(AiType::from_raw(3), AiType::Stalwart);
    }

    #[test]
    fn players_read_continues_on_unknown_ai_type() {
        // AIType лежит после startingGold (4) и ai (4).
        let mut data = vec![0u8; 250];
        data[8] = 99;
        let mut r = ByteReader::new(&data);
        let players = read_players(&header(MapDataType::PLAYERS, data.len()), &mut r)
            .expect("unknown AIType must not abort");
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].ai_attributes.ai_type, AiType::Unknown(99));
    }

    #[test]
    fn room_flags_are_masked() {
        // flags @ 32 (name) + 10*84 (art) + 4 + 2 + 2 = 880
        let mut data = vec![0u8; 1200];
        data[880..884].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&data);
        let rooms = read_rooms(&header(MapDataType::ROOMS, data.len()), &mut r).unwrap();
        assert_eq!(rooms[0].flags, room_flag::MASK);
        assert_eq!(rooms[0].flags & 0x4000, 0);
    }

    #[test]
    fn unknown_material_and_tile_construction_are_kept() {
        // Java parseEnum -> null; мы храним Unknown и продолжаем чтение.
        assert_eq!(Material::from_raw(2), Material::Rock);
        assert_eq!(Material::from_raw(99), Material::Unknown(99));
        assert_eq!(TileConstruction::from_raw(1), TileConstruction::Complete);
        assert_eq!(TileConstruction::from_raw(99), TileConstruction::Unknown(99));
    }

    #[test]
    fn object_flags_are_masked() {
        // flags @ 32 + 5*84 + 4*84 + 24 (light) + 16 + 4 + 1 + 3 = 836
        let mut data = vec![0u8; 1000];
        data[836..840].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&data);
        let objects = read_objects(&header(MapDataType::OBJECTS, data.len()), &mut r).unwrap();
        assert_eq!(objects[0].flags, object_flag::MASK);
        assert_eq!(objects[0].flags & 0x0800, 0);
    }
}
