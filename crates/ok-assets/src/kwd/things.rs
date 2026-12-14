//! Порт `Thing` (`toniarts.openkeeper.tools.convert.map.Thing`): объекты на
//! карте — 12 типов, каждый со своим тегом (194..205).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
#![allow(clippy::field_reassign_with_default)]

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
///
/// `Thing.java:204-225`.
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

/// Порт `Thing.Creature.CreatureFlag2` (1 байт).
///
/// `Thing.java:230-246`.
pub mod thing_creature_flag2 {
    pub const DESTROY_ROOMS: u8 = 0x01;
    pub const I_AM_A_TOOL: u8 = 0x02;
    pub const DIES_INSTANTLY: u8 = 0x04;
    pub const I_AM_A_MERCENARY: u8 = 0x08;

    /// Объединение объявленных битов.
    pub const MASK: u8 = DESTROY_ROOMS | I_AM_A_TOOL | DIES_INSTANTLY | I_AM_A_MERCENARY;
}

/// Порт `Thing.Camera.CameraFlag`.
///
/// `Thing.java:530-551`.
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

/// Значения `Thing.Door.DoorFlag` (`Thing.java:1195-1210`).
pub mod door_flag {
    use super::DoorFlag;
    pub const NONE: DoorFlag = 0;
    pub const LOCKED: DoorFlag = 1;
    pub const BLUEPRINT: DoorFlag = 2;
}

/// Порт `Thing.HeroParty.Objective` (сырое значение).
pub type Objective = u8;

/// Значения `Thing.HeroParty.Objective` (`Thing.java:750-773`) — подмножество
/// `Creature.JobType`, доступное геройским отрядам.
pub mod objective {
    use super::Objective;

    pub const NONE: Objective = 0;
    pub const DESTROY_ROOMS: Objective = 11;
    pub const DESTROY_WALLS: Objective = 12;
    pub const STEAL_GOLD: Objective = 13;
    pub const STEAL_SPELLS: Objective = 14;
    pub const STEAL_MAFUFACTURE_CRATES: Objective = 17;
    pub const KILL_CREATURES: Objective = 18;
    pub const KILL_PLAYER: Objective = 19;
    pub const WAIT: Objective = 22;
    pub const SEND_TO_ACTION_POINT: Objective = 23;
    pub const JAIL_BREAK: Objective = 27;
}

/// Порт `Thing.Camera.CameraMode` (сырое значение; в файле u16).
pub type CameraMode = u16;

/// Порт `Thing.Room.Direction` (сырое значение).
pub type RoomDirection = u8;

/// Значения `Thing.Room.Direction` (`Thing.java:388-404`).
pub mod room_direction {
    use super::RoomDirection;

    pub const NORTH: RoomDirection = 0;
    pub const EAST: RoomDirection = 2;
    pub const SOUTH: RoomDirection = 4;
    pub const WEST: RoomDirection = 6;
}

/// Порт `Thing.Room.RoomType` (сырое значение).
pub type RoomType = u8;

/// Значения `Thing.Room.RoomType` (`Thing.java:368-386`) — только особые
/// комнаты, размещаемые вещами.
pub mod room_type {
    use super::RoomType;

    pub const PORTAL: RoomType = 12;
    pub const DUNGEON_HEART: RoomType = 14;
    pub const HERO_GATE_2X2: RoomType = 33;
    /// В 3D-меню.
    pub const HERO_GATE_FRONT_END: RoomType = 34;
    pub const HERO_GATE_3X1: RoomType = 37;
    pub const HERO_PORTAL: RoomType = 40;
}

/// Порт `ActionPointFlag` (readShortAsFlag, 2 байта).
///
/// `Thing.java:51-70`.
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

/// Значения `Thing.Camera.CameraMode` (`Thing.java:496-528`).
///
/// Java `parseEnum` для неизвестного значения возвращает `null`. `DEFAULT(-1)`
/// не включён: в файле id читается как u16, и -1 там не встретится (это
/// заглушка редактора).
pub mod camera_mode {
    use super::CameraMode;

    /// FIXME неизвестно; DK II группирует с 2, 10 и 11.
    pub const UNKNOWN_1: CameraMode = 1;
    pub const POSSESSION: CameraMode = 2;
    pub const GAME: CameraMode = 3;
    /// F3, далеко с узким объективом.
    pub const FAR: CameraMode = 4;
    /// F2, строго вниз.
    pub const OVERHEAD: CameraMode = 5;
    pub const UNKNOWN_6: CameraMode = 6;
    pub const UNKNOWN_7: CameraMode = 7;
    pub const UNKNOWN_8: CameraMode = 8;
    pub const UNKNOWN_9: CameraMode = 9;
    pub const UNKNOWN_10: CameraMode = 10;
    pub const UNKNOWN_11: CameraMode = 11;
    pub const UNKNOWN_12: CameraMode = 12;
    pub const UNKNOWN_13: CameraMode = 13;
    pub const UNKNOWN_14: CameraMode = 14;
    pub const UNKNOWN_15: CameraMode = 15;
    pub const UNKNOWN_16: CameraMode = 16;
    pub const UNKNOWN_17: CameraMode = 17;
    pub const UNKNOWN_18: CameraMode = 18;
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
    ///
    /// `read_things` его не создаёт (как и Java, где `thing` остаётся
    /// `null`, `KwdFile.java:2253-2258`) — вариант оставлен для API.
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
                for slot in &mut t.unknown1 {
                    *slot = reader.read_u8()?;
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
                for slot in &mut t.unknown2 {
                    *slot = reader.read_u8()?;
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
                for slot in &mut t.effect_ids {
                    *slot = reader.read_u16()?;
                }
                t.frequency = reader.read_u8()?;
                t.id = reader.read_u8()?;
                for slot in &mut t.pad {
                    *slot = reader.read_u8()?;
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
    for slot in &mut t.unknown1 {
        *slot = reader.read_u8()?;
    }
    t.flags2 = reader.read_u8()? & thing_creature_flag2::MASK;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kwd::MapDataType;

    /// Заголовок секции THINGS без реального файла: данные подаются напрямую.
    fn header(item_count: u32, data_size: u32) -> KwdHeader {
        KwdHeader {
            id: MapDataType::THINGS,
            size: 0,
            header_size: 0,
            check_one: 0,
            item_count,
            width: 0,
            height: 0,
            unknown: 0,
            date_created: None,
            date_modified: None,
            check_two: 0,
            data_size,
        }
    }

    fn record(tag: u32, body: &[u8]) -> Vec<u8> {
        let mut out = tag.to_le_bytes().to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    fn parse(records: &[Vec<u8>]) -> Vec<Thing> {
        let mut data = Vec::new();
        for r in records {
            data.extend_from_slice(r);
        }
        let h = header(records.len() as u32, data.len() as u32);
        read_things(&h, &mut ByteReader::new(&data)).unwrap()
    }

    /// `Thing.java:1286-1361` (Object) и `KwdFile.java:2008-2026`.
    #[test]
    fn object_thing_fields() {
        let mut body = Vec::new();
        body.extend_from_slice(&3i32.to_le_bytes()); // posX
        body.extend_from_slice(&4i32.to_le_bytes()); // posY
        body.extend_from_slice(&[1, 2, 3, 4]); // unknown1[4]
        body.extend_from_slice(&7i32.to_le_bytes()); // keeperSpellId
        body.extend_from_slice(&500i32.to_le_bytes()); // moneyAmount
        body.extend_from_slice(&9u16.to_le_bytes()); // triggerId
        body.push(11); // objectId
        body.push(2); // playerId
        let things = parse(&[record(THING_OBJECT, &body)]);
        let Thing::Object(t) = &things[0] else {
            panic!("expected object");
        };
        assert_eq!((t.pos_x, t.pos_y), (3, 4));
        assert_eq!(t.unknown1, [1, 2, 3, 4]);
        assert_eq!(t.keeper_spell_id, 7);
        assert_eq!(t.money_amount, 500);
        assert_eq!(t.trigger_id, 9);
        assert_eq!((t.object_id, t.player_id), (11, 2));
    }

    /// `Thing.java:1193-1240` (Door): LOCKED у двери сохраняется.
    #[test]
    fn door_flag_locked() {
        let mut body = Vec::new();
        body.extend_from_slice(&1i32.to_le_bytes()); // posX
        body.extend_from_slice(&2i32.to_le_bytes()); // posY
        body.extend_from_slice(&0i32.to_le_bytes()); // unknown1
        body.extend_from_slice(&5u16.to_le_bytes()); // triggerId
        body.push(3); // doorId
        body.push(1); // playerId
        body.push(door_flag::LOCKED);
        body.extend_from_slice(&[0, 0, 0]); // unknown2[3]
        let things = parse(&[record(THING_DOOR, &body)]);
        let Thing::Door(t) = &things[0] else {
            panic!("expected door");
        };
        assert_eq!(t.flag, door_flag::LOCKED);
        assert_eq!(t.door_id, 3);
    }

    /// `Thing.java:366-491` + `KwdFile.java:2205-2221`: поля комнаты и
    /// маска флагов у ActionPoint.
    #[test]
    fn room_and_action_point_fields() {
        let mut room = Vec::new();
        room.extend_from_slice(&10i32.to_le_bytes()); // posX
        room.extend_from_slice(&20i32.to_le_bytes()); // posY
        room.extend_from_slice(&0i32.to_le_bytes()); // x08
        room.extend_from_slice(&0u16.to_le_bytes()); // x0c
        room.push(room_direction::EAST); // direction
        room.push(0); // x0f
        room.extend_from_slice(&100u16.to_le_bytes()); // initialHealth
        room.push(room_type::DUNGEON_HEART);
        room.push(1); // playerId

        let mut ap = Vec::new();
        ap.extend_from_slice(&[0u8; 16]); // start/end x/y
        ap.extend_from_slice(&5u16.to_le_bytes()); // waitDelay
        ap.extend_from_slice(&0xFFFFu16.to_le_bytes()); // flags (маскируются)
        ap.extend_from_slice(&0u16.to_le_bytes()); // triggerId
        ap.push(2); // id
        ap.push(3); // nextWaypointId
        let mut name = [0u8; 32];
        name[..3].copy_from_slice(b"AP ");
        ap.extend_from_slice(&name);

        let things = parse(&[record(THING_ROOM, &room), record(THING_ACTION_POINT, &ap)]);
        let Thing::Room(r) = &things[0] else {
            panic!("expected room");
        };
        assert_eq!(r.room_type, room_type::DUNGEON_HEART);
        assert_eq!(r.direction, room_direction::EAST);
        assert_eq!(r.initial_health, 100);

        let Thing::ActionPoint(a) = &things[1] else {
            panic!("expected action point");
        };
        assert_eq!(a.flags, action_point_flag::MASK);
        assert_eq!(a.name, "AP");
        assert_eq!((a.id, a.next_waypoint_id), (2, 3));
    }

    /// `Thing.java:494-731`: камера читается как fixed-point (int / 4096).
    #[test]
    fn camera_fixed_point_and_flags() {
        let mut body = Vec::new();
        for v in [4096i32, 2048, 0] {
            body.extend_from_slice(&v.to_le_bytes()); // position
        }
        // Остальные 15 fixed-point полей (clip extents, view distance,
        // zoom, lens) — по 3 значения каждое.
        for _ in 0..15 {
            body.extend_from_slice(&0i32.to_le_bytes());
        }
        body.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // flags
        body.extend_from_slice(&1u16.to_le_bytes()); // angleYaw
        body.extend_from_slice(&2u16.to_le_bytes()); // angleRoll
        body.extend_from_slice(&3u16.to_le_bytes()); // anglePitch
        body.extend_from_slice(&camera_mode::POSSESSION.to_le_bytes());
        let things = parse(&[record(THING_CAMERA, &body)]);
        let Thing::Camera(c) = &things[0] else {
            panic!("expected camera");
        };
        assert_eq!(c.position, [1.0, 0.5, 0.0]);
        assert_eq!(c.flags, camera_flag::MASK);
        assert_eq!((c.angle_yaw, c.angle_roll, c.angle_pitch), (1, 2, 3));
        assert_eq!(c.id, camera_mode::POSSESSION);
    }

    /// `Thing.java:1143-1191`: нейтральное существо и маска флагов.
    #[test]
    fn neutral_creature_flags_masked() {
        let mut body = Vec::new();
        body.extend_from_slice(&[0u8; 12]); // posX/Y/Z
        body.extend_from_slice(&50u16.to_le_bytes()); // goldHeld
        body.push(4); // level
        body.push(0xFF); // flags
        body.extend_from_slice(&90i32.to_le_bytes()); // initialHealth
        body.extend_from_slice(&7u16.to_le_bytes()); // triggerId
        body.push(5); // creatureId
        body.push(9); // unknown1
        let things = parse(&[record(THING_NEUTRAL_CREATURE, &body)]);
        let Thing::NeutralCreature(t) = &things[0] else {
            panic!("expected neutral creature");
        };
        assert_eq!(t.flags, thing_creature_flag::MASK);
        assert_eq!(t.creature_id, 5);
        assert_eq!(t.unknown1, 9);
    }

    /// `Thing.java:1437-1521` + `KwdFile.java:2100-2124`: герой и его флаги2.
    #[test]
    fn good_creature_objective_and_flags2() {
        let mut body = Vec::new();
        body.extend_from_slice(&[0u8; 12]); // posX/Y/Z
        body.extend_from_slice(&0u16.to_le_bytes()); // goldHeld
        body.push(1); // level
        body.push(0x01); // flags
        body.extend_from_slice(&11i32.to_le_bytes()); // objectiveTargetActionPointId
        body.extend_from_slice(&100i32.to_le_bytes()); // initialHealth
        body.extend_from_slice(&2u16.to_le_bytes()); // triggerId
        body.push(3); // objectiveTargetPlayerId
        body.push(objective::KILL_PLAYER);
        body.push(6); // creatureId
        body.extend_from_slice(&[0xAA, 0xBB]); // unknown1[2]
        body.push(0xFF); // flags2
        let things = parse(&[record(THING_GOOD_CREATURE, &body)]);
        let Thing::GoodCreature(t) = &things[0] else {
            panic!("expected good creature");
        };
        assert_eq!(t.objective, objective::KILL_PLAYER);
        assert_eq!(t.base.creature_id, 6);
        assert_eq!(t.unknown1, [0xAA, 0xBB]);
        assert_eq!(t.flags2, thing_creature_flag2::MASK);
        assert_eq!(t.base.initial_health, 100);
    }

    /// `Thing.java:741-1022` + `KwdFile.java:2145-2186`: члены отряда с
    /// creatureId == 0 отбрасываются, остальные сохраняются.
    #[test]
    fn hero_party_members_skip_empty_slots() {
        fn member(creature_id: u8) -> Vec<u8> {
            let mut m = Vec::new();
            m.extend_from_slice(&[0u8; 12]); // posX/Y/Z
            m.extend_from_slice(&0u16.to_le_bytes()); // goldHeld
            m.push(0); // level
            m.push(0); // flags
            m.extend_from_slice(&0i32.to_le_bytes()); // objectiveTargetActionPointId
            m.extend_from_slice(&0i32.to_le_bytes()); // initialHealth
            m.extend_from_slice(&0u16.to_le_bytes()); // triggerId
            m.push(0); // objectiveTargetPlayerId
            m.push(0); // objective
            m.push(creature_id);
            m.extend_from_slice(&[0, 0]); // unknown1
            m.push(0); // flags2
            m
        }

        let mut body = Vec::new();
        let mut name = [0u8; 32];
        name[..5].copy_from_slice(b"Party");
        body.extend_from_slice(&name);
        body.extend_from_slice(&4u16.to_le_bytes()); // triggerId
        body.push(1); // id
        body.extend_from_slice(&0i32.to_le_bytes()); // x23
        body.extend_from_slice(&0i32.to_le_bytes()); // x27
        body.extend_from_slice(&member(0));
        body.extend_from_slice(&member(7));
        for _ in 2..16 {
            body.extend_from_slice(&member(0));
        }
        let things = parse(&[record(THING_HERO_PARTY, &body)]);
        let Thing::HeroParty(p) = &things[0] else {
            panic!("expected hero party");
        };
        assert_eq!(p.name, "Party");
        assert_eq!(p.hero_party_members.len(), 1);
        assert_eq!(p.hero_party_members[0].base.creature_id, 7);
    }

    /// `KwdFile.java:2253-2258`: неизвестный тег пропускается и НЕ попадает
    /// в список вещей (`thing` остаётся null).
    #[test]
    fn unknown_thing_tag_is_skipped() {
        let mut trap = Vec::new();
        trap.extend_from_slice(&[0u8; 16]);
        let things = parse(&[record(999, &[1, 2, 3]), record(THING_TRAP, &trap)]);
        assert_eq!(things.len(), 1);
        assert!(matches!(things[0], Thing::Trap(_)));
    }
}
