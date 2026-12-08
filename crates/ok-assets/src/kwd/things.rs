//! Порт `Thing` (`toniarts.openkeeper.tools.convert.map.Thing`): объекты на
//! карте — 12 типов, каждый со своим тегом (194..205).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use super::{KwdError, KwdHeader};
use crate::bytes::{java_trim, ByteReader};

// Константы тегов из KwdFile
pub const THING_OBJECT: u32 = 194;
pub const THING_TRAP: u32 = 195;
pub const THING_DOOR: u32 = 196;
pub const THING_ACTION_POINT: u32 = 197;
pub const THING_NEUTRAL_CREATURE: u32 = 198;
pub const THING_GOOD_CREATURE: u32 = 199;
pub const THING_KEEPER_CREATURE: u32 = 200;
pub const THING_HERO_PARTY: u32 = 201;
pub const THING_DEAD_BODY: u32 = 202;
pub const THING_EFFECT_GENERATOR: u32 = 203;
pub const THING_ROOM: u32 = 204;
pub const THING_CAMERA: u32 = 205;

/// Порт `Thing.Creature.CreatureFlag` (thing-уровень, 1 байт).
pub mod thing_creature_flag {
    pub const WILL_FIGHT: u8 = 0x01;
    pub const LEADER: u8 = 0x02;
    pub const FOLLOWER: u8 = 0x04;
    pub const WILL_BE_ATTACKED: u8 = 0x08;
    pub const RETURN_TO_HERO_LAIR: u8 = 0x10;
    pub const FREE_FRIENDS_ON_JAIL_BREAK: u8 = 0x20;
    pub const ACT_AS_DROPPED: u8 = 0x40;
    pub const START_AS_DYING: u8 = 0x80;

    /// Объединение объявленных битов.
    pub const MASK: u8 = 0xFF;
}

pub mod thing_creature_flag2 {
    pub const DESTROY_ROOMS: u8 = 0x01;
    pub const I_AM_A_TOOL: u8 = 0x02;
    pub const DIES_INSTANTLY: u8 = 0x04;
    pub const I_AM_A_MERCENARY: u8 = 0x08;

    /// Объединение объявленных битов.
    pub const MASK: u8 = DESTROY_ROOMS | I_AM_A_TOOL | DIES_INSTANTLY | I_AM_A_MERCENARY;
}

/// Порт `Thing.Camera.CameraFlag`.
pub mod camera_flag {
    pub const DISABLE_YAW: u32 = 0x01;
    pub const DISABLE_ROLL: u32 = 0x02;
    pub const DISABLE_PITCH: u32 = 0x04;
    pub const DISABLE_ZOOM: u32 = 0x08;
    pub const DISABLE_VIEW_DISTANCE: u32 = 0x10;
    pub const DISABLE_LENS: u32 = 0x20;
    pub const DISABLE_MOVE: u32 = 0x40;
    pub const DISABLE_CHANGE: u32 = 0x80;

    /// Объединение объявленных битов.
    pub const MASK: u32 = DISABLE_YAW
        | DISABLE_ROLL
        | DISABLE_PITCH
        | DISABLE_ZOOM
        | DISABLE_VIEW_DISTANCE
        | DISABLE_LENS
        | DISABLE_MOVE
        | DISABLE_CHANGE;
}

/// Порт `Thing.Door.DoorFlag` (сырое значение; LOCKED и пр.).
pub type DoorFlag = u8;

/// Порт `Thing.HeroParty.Objective` (сырое значение).
pub type Objective = u8;

/// Порт `Thing.Room.Direction` (сырое значение).
pub type RoomDirection = u8;

/// Порт `Thing.Room.RoomType` (сырое значение).
pub type RoomType = u8;

/// Порт `ActionPointFlag` (readShortAsFlag, 2 байта).
pub mod action_point_flag {
    pub const HERO_LAIR: u16 = 0x01;
    pub const UNKNOWN_4: u16 = 0x04;
    pub const UNKNOWN_8: u16 = 0x08;
    pub const REVEAL_THROUGH_FOG_OF_WAR: u16 = 0x10;
    pub const TOOL_BOX: u16 = 0x20;
    pub const IGNORE_SOLID: u16 = 0x40;

    /// Объединение объявленных битов.
    pub const MASK: u16 =
        HERO_LAIR | UNKNOWN_4 | UNKNOWN_8 | REVEAL_THROUGH_FOG_OF_WAR | TOOL_BOX | IGNORE_SOLID;
}

/// Порт `ActionPointFlag` (readShortAsFlag, 2 байта).
pub type ActionPointFlag = u16;

/// Общая основа существ-вещей: позиция + статы.
///
/// ВНИМАНИЕ: порядок полей после флагов отличается по типам —
/// каждый тип читает их в своём порядке (см. оригинал).
#[derive(Debug, Clone, Copy, Default)]
pub struct CreatureThing {
    pub pos_x: i32,
    pub pos_y: i32,
    pub pos_z: i32,
    pub gold_held: u16,
    pub level: u8,
    /// Порт `Thing.Creature.CreatureFlag` (1 байт).
    pub flags: u8,
    pub initial_health: i32,
    pub trigger_id: u16,
    /// `creatureId` (`short` в Java; в файле один байт).
    pub creature_id: i16,
    /// Только NeutralCreature.
    pub unknown1: u8,
}

/// Порт `Thing.Object` (ящики ловушек/дверей, объекты, золото).
#[derive(Debug, Clone, Default)]
pub struct ObjectThing {
    pub pos_x: i32,
    pub pos_y: i32,
    pub unknown1: [u8; 4],
    pub keeper_spell_id: i32,
    pub money_amount: i32,
    pub trigger_id: u16,
    pub object_id: u8,
    pub player_id: u8,
}

/// Порт `Thing.Trap`.
#[derive(Debug, Clone, Default)]
pub struct TrapThing {
    pub pos_x: i32,
    pub pos_y: i32,
    pub unknown1: i32,
    pub number_of_shots: u8,
    pub trap_id: u8,
    pub player_id: u8,
    pub unknown2: u8,
}

/// Порт `Thing.Door`.
#[derive(Debug, Clone, Default)]
pub struct DoorThing {
    pub pos_x: i32,
    pub pos_y: i32,
    pub unknown1: i32,
    pub trigger_id: u16,
    pub door_id: u8,
    pub player_id: u8,
    pub flag: DoorFlag,
    pub unknown2: [u8; 3],
}

/// Порт `ActionPoint` (waypoint'ы и цели скриптов).
#[derive(Debug, Clone, Default)]
pub struct ActionPoint {
    pub start_x: i32,
    pub start_y: i32,
    pub end_x: i32,
    pub end_y: i32,
    pub wait_delay: u16,
    pub flags: ActionPointFlag,
    pub trigger_id: u16,
    pub id: u8,
    pub next_waypoint_id: u8,
    pub name: String,
}

/// Порт `Thing.NeutralCreature`.
pub type NeutralCreature = CreatureThing;

/// Порт `Thing.GoodCreature` (герой).
#[derive(Debug, Clone, Default)]
pub struct GoodCreature {
    pub base: CreatureThing,
    pub objective_target_action_point_id: i32,
    pub objective_target_player_id: u8,
    /// Порт `Thing.HeroParty.Objective` (сырое значение).
    pub objective: Objective,
    pub unknown1: [u8; 2],
    /// Порт `Thing.Creature.CreatureFlag2` (1 байт).
    pub flags2: u8,
}

/// Порт `Thing.KeeperCreature`.
#[derive(Debug, Clone, Default)]
pub struct KeeperCreature {
    pub base: CreatureThing,
    pub objective_target_action_point_id: i32,
    pub player_id: u8,
}

/// Порт `Thing.HeroParty` — пати героев до 16 существ.
#[derive(Debug, Clone, Default)]
pub struct HeroParty {
    pub name: String,
    pub trigger_id: u16,
    pub id: u8,
    pub x23: i32,
    pub x27: i32,
    /// Только записи с creature_id > 0, как в оригинале.
    pub hero_party_members: Vec<GoodCreature>,
}

/// Порт `Thing.DeadBody`.
#[derive(Debug, Clone, Default)]
pub struct DeadBody {
    pub pos_x: i32,
    pub pos_y: i32,
    pub pos_z: i32,
    pub gold_held: u16,
    /// `creatureId` (`short` в Java; в файле один байт).
    pub creature_id: i16,
    pub player_id: u8,
}

/// Порт `Thing.EffectGenerator`.
#[derive(Debug, Clone, Default)]
pub struct EffectGenerator {
    pub pos_x: i32,
    pub pos_y: i32,
    pub x08: i32,
    pub x0c: i32,
    pub width: u16,
    pub height: u16,
    pub effect_ids: [u16; 4],
    pub frequency: u8,
    pub id: u8,
    pub pad: [u8; 6],
}

/// Порт `Thing.Room`.
#[derive(Debug, Clone, Default)]
pub struct RoomThing {
    pub pos_x: i32,
    pub pos_y: i32,
    pub x08: i32,
    pub x0c: u16,
    pub direction: RoomDirection,
    pub x0f: u8,
    pub initial_health: u16,
    pub room_type: RoomType,
    pub player_id: u8,
}

/// Порт `Thing.Camera` — параметры камеры уровня.
#[derive(Debug, Clone, Default)]
pub struct CameraThing {
    pub position: [f32; 3],
    pub position_min_clip_extent: [f32; 3],
    pub position_max_clip_extent: [f32; 3],
    pub view_distance_value: f32,
    pub view_distance_min: f32,
    pub view_distance_max: f32,
    pub zoom_value: f32,
    pub zoom_value_min: f32,
    pub zoom_value_max: f32,
    pub lens_value: f32,
    pub lens_value_min: f32,
    pub lens_value_max: f32,
    pub flags: u32,
    pub angle_yaw: u16,
    pub angle_roll: u16,
    pub angle_pitch: u16,
    /// Порт `Thing.Camera.CameraMode` (сырое значение).
    pub id: u16,
}

/// Порт `Thing`: тегированный объект карты.
#[derive(Debug, Clone)]
pub enum Thing {
    Object(ObjectThing),
    Trap(TrapThing),
    Door(DoorThing),
    ActionPoint(ActionPoint),
    NeutralCreature(NeutralCreature),
    GoodCreature(GoodCreature),
    KeeperCreature(KeeperCreature),
    HeroParty(HeroParty),
    DeadBody(DeadBody),
    EffectGenerator(EffectGenerator),
    Room(RoomThing),
    Camera(CameraThing),
    /// Неизвестный тип (оригинал предупреждает и пропускает).
    Unsupported {
        tag: u32,
    },
}

/// Порт `KwdFile.readThings(KwdHeader, IResourceReader)`.
pub fn read_things(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Thing>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);

    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        // Тег: [тип][размер записи]
        let mut thing_tag = [0u32; 2];
        for t in &mut thing_tag {
            *t = reader.read_u32()?;
        }
        let offset = reader.position();

        let thing = match thing_tag[0] {
            THING_OBJECT => {
                let mut t = ObjectThing::default();
                t.pos_x = reader.read_i32()?;
                t.pos_y = reader.read_i32()?;
                for x in 0..4 {
                    t.unknown1[x] = reader.read_u8()?;
                }
                t.keeper_spell_id = reader.read_i32()?;
                t.money_amount = reader.read_i32()?;
                t.trigger_id = reader.read_u16()?;
                t.object_id = reader.read_u8()?;
                t.player_id = reader.read_u8()?;
                Thing::Object(t)
            }
            THING_TRAP => {
                let mut t = TrapThing::default();
                t.pos_x = reader.read_i32()?;
                t.pos_y = reader.read_i32()?;
                t.unknown1 = reader.read_i32()?;
                t.number_of_shots = reader.read_u8()?;
                t.trap_id = reader.read_u8()?;
                t.player_id = reader.read_u8()?;
                t.unknown2 = reader.read_u8()?;
                Thing::Trap(t)
            }
            THING_DOOR => {
                let mut t = DoorThing::default();
                t.pos_x = reader.read_i32()?;
                t.pos_y = reader.read_i32()?;
                t.unknown1 = reader.read_i32()?;
                t.trigger_id = reader.read_u16()?;
                t.door_id = reader.read_u8()?;
                t.player_id = reader.read_u8()?;
                t.flag = reader.read_u8()?; // readByteAsEnum
                for x in 0..3 {
                    t.unknown2[x] = reader.read_u8()?;
                }
                Thing::Door(t)
            }
            THING_ACTION_POINT => {
                let mut t = ActionPoint::default();
                t.start_x = reader.read_i32()?;
                t.start_y = reader.read_i32()?;
                t.end_x = reader.read_i32()?;
                t.end_y = reader.read_i32()?;
                t.wait_delay = reader.read_u16()?;
                t.flags = reader.read_u16()? & action_point_flag::MASK;
                t.trigger_id = reader.read_u16()?;
                t.id = reader.read_u8()?;
                t.next_waypoint_id = reader.read_u8()?;
                t.name = java_trim(&reader.read_string(32)?).to_string();
                Thing::ActionPoint(t)
            }
            THING_NEUTRAL_CREATURE => {
                let mut t = CreatureThing::default();
                read_creature_pos(&mut reader, &mut t)?;
                t.initial_health = reader.read_i32()?;
                t.trigger_id = reader.read_u16()?;
                t.creature_id = i16::from(reader.read_u8()?);
                t.unknown1 = reader.read_u8()?;
                Thing::NeutralCreature(t)
            }
            THING_GOOD_CREATURE => {
                let mut t = GoodCreature::default();
                read_good_creature(&mut reader, &mut t)?;
                Thing::GoodCreature(t)
            }
            THING_KEEPER_CREATURE => {
                let mut t = KeeperCreature::default();
                read_creature_pos(&mut reader, &mut t.base)?;
                t.base.initial_health = reader.read_i32()?;
                t.objective_target_action_point_id = reader.read_i32()?;
                t.base.trigger_id = reader.read_u16()?;
                t.base.creature_id = i16::from(reader.read_u8()?);
                t.player_id = reader.read_u8()?;
                Thing::KeeperCreature(t)
            }
            THING_HERO_PARTY => {
                let mut party = HeroParty::default();
                party.name = java_trim(&reader.read_string(32)?).to_string();
                party.trigger_id = reader.read_u16()?;
                party.id = reader.read_u8()?;
                party.x23 = reader.read_i32()?;
                party.x27 = reader.read_i32()?;
                for _ in 0..16 {
                    let mut creature = GoodCreature::default();
                    read_good_creature(&mut reader, &mut creature)?;
                    // creature_id == 0 — не валидная запись
                    if creature.base.creature_id > 0 {
                        party.hero_party_members.push(creature);
                    }
                }
                Thing::HeroParty(party)
            }
            THING_DEAD_BODY => {
                let mut t = DeadBody::default();
                t.pos_x = reader.read_i32()?;
                t.pos_y = reader.read_i32()?;
                t.pos_z = reader.read_i32()?;
                t.gold_held = reader.read_u16()?;
                t.creature_id = i16::from(reader.read_u8()?);
                t.player_id = reader.read_u8()?;
                Thing::DeadBody(t)
            }
            THING_EFFECT_GENERATOR => {
                let mut t = EffectGenerator::default();
                t.pos_x = reader.read_i32()?;
                t.pos_y = reader.read_i32()?;
                t.x08 = reader.read_i32()?;
                t.x0c = reader.read_i32()?;
                t.width = reader.read_u16()?;
                t.height = reader.read_u16()?;
                for x in 0..4 {
                    t.effect_ids[x] = reader.read_u16()?;
                }
                t.frequency = reader.read_u8()?;
                t.id = reader.read_u8()?;
                for x in 0..6 {
                    t.pad[x] = reader.read_u8()?;
                }
                Thing::EffectGenerator(t)
            }
            THING_ROOM => {
                let mut t = RoomThing::default();
                t.pos_x = reader.read_i32()?;
                t.pos_y = reader.read_i32()?;
                t.x08 = reader.read_i32()?;
                t.x0c = reader.read_u16()?;
                t.direction = reader.read_u8()?;
                t.x0f = reader.read_u8()?;
                t.initial_health = reader.read_u16()?;
                t.room_type = reader.read_u8()?;
                t.player_id = reader.read_u8()?;
                Thing::Room(t)
            }
            THING_CAMERA => {
                let mut t = CameraThing::default();
                t.position = [
                    reader.read_i32_as_float()?,
                    reader.read_i32_as_float()?,
                    reader.read_i32_as_float()?,
                ];
                t.position_min_clip_extent = [
                    reader.read_i32_as_float()?,
                    reader.read_i32_as_float()?,
                    reader.read_i32_as_float()?,
                ];
                t.position_max_clip_extent = [
                    reader.read_i32_as_float()?,
                    reader.read_i32_as_float()?,
                    reader.read_i32_as_float()?,
                ];
                t.view_distance_value = reader.read_i32_as_float()?;
                t.view_distance_min = reader.read_i32_as_float()?;
                t.view_distance_max = reader.read_i32_as_float()?;
                t.zoom_value = reader.read_i32_as_float()?;
                t.zoom_value_min = reader.read_i32_as_float()?;
                t.zoom_value_max = reader.read_i32_as_float()?;
                t.lens_value = reader.read_i32_as_float()?;
                t.lens_value_min = reader.read_i32_as_float()?;
                t.lens_value_max = reader.read_i32_as_float()?;
                t.flags = reader.read_u32()? & camera_flag::MASK;
                t.angle_yaw = reader.read_u16()?;
                t.angle_roll = reader.read_u16()?;
                t.angle_pitch = reader.read_u16()?;
                t.id = reader.read_u16()?;
                Thing::Camera(t)
            }
            tag => {
                // Java: неизвестный тип пропускается и НЕ попадает в список
                // вещей (`thing` остаётся null).
                log::warn!("Unsupported thing type {tag}!");
                reader.skip(thing_tag[1] as usize)?;
                let expected = offset + thing_tag[1] as usize;
                if reader.position() != expected {
                    reader.set_position(expected)?;
                }
                continue;
            }
        };

        // Проверка смещения по размеру из тега (порт checkOffset(thingTag[1], ...))
        let expected = offset + thing_tag[1] as usize;
        if reader.position() != expected {
            log::warn!(
                "Record size differs from expected! Buffer offset is {} and should be {}!",
                reader.position(),
                expected
            );
            reader.set_position(expected)?;
        }
        result.push(thing);
    }
    Ok(result)
}

/// Общий префикс существ-вещей: позиция, золото, уровень, флаги.
fn read_creature_pos(reader: &mut ByteReader, t: &mut CreatureThing) -> Result<(), KwdError> {
    t.pos_x = reader.read_i32()?;
    t.pos_y = reader.read_i32()?;
    t.pos_z = reader.read_i32()?;
    t.gold_held = reader.read_u16()?;
    t.level = reader.read_u8()?;
    t.flags = reader.read_u8()? & thing_creature_flag::MASK;
    Ok(())
}

/// Порт `Thing.GoodCreature` (и члены HeroParty — тот же порядок полей).
fn read_good_creature(reader: &mut ByteReader, t: &mut GoodCreature) -> Result<(), KwdError> {
    read_creature_pos(reader, &mut t.base)?;
    t.objective_target_action_point_id = reader.read_i32()?;
    t.base.initial_health = reader.read_i32()?;
    t.base.trigger_id = reader.read_u16()?;
    t.objective_target_player_id = reader.read_u8()?;
    t.objective = reader.read_u8()?;
    t.base.creature_id = i16::from(reader.read_u8()?);
    for x in 0..2 {
        t.unknown1[x] = reader.read_u8()?;
    }
    t.flags2 = reader.read_u8()? & thing_creature_flag2::MASK;
    Ok(())
}
