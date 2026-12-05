//! Порт `Trigger`, `TriggerGeneric`, `TriggerAction`
//! (`toniarts.openkeeper.tools.convert.map`) — скриптовая система уровней.
//!
//! Запись триггера: тег [тип u32][размер u32], затем тело: 8 байтов данных
//! типа, id/idNext/idChild (u16 ×3), 2 неизвестных байта, в самом конце
//! triggerType + repeatTimes (2 байта).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::HashMap;

use super::{KwdError, KwdHeader};
use crate::bytes::ByteReader;

pub const TRIGGER_GENERIC: u32 = 213;
pub const TRIGGER_ACTION: u32 = 214;

/// Порт `TriggerGeneric.TargetType` — идентификаторы условий.
pub mod target_type {
    pub const NONE: u32 = 0;
    pub const FLAG: u32 = 1;
    pub const TIMER: u32 = 2;
    pub const CREATURE_CREATED: u32 = 3;
    pub const CREATURE_KILLED: u32 = 4;
    pub const CREATURE_SLAPPED: u32 = 5;
    pub const CREATURE_ATTACKED: u32 = 6;
    pub const CREATURE_IMPRISONED: u32 = 7;
    pub const CREATURE_TORTURED: u32 = 8;
    pub const CREATURE_CONVERTED: u32 = 9;
    pub const CREATURE_CLAIMED: u32 = 10;
    pub const CREATURE_ANGRY: u32 = 11;
    pub const CREATURE_AFRAID: u32 = 12;
    pub const CREATURE_STEALS: u32 = 13;
    pub const CREATURE_LEAVES: u32 = 14;
    pub const CREATURE_STUNNED: u32 = 15;
    pub const CREATURE_DYING: u32 = 16;
    pub const DOOR_DESTROYED: u32 = 17;
    pub const OBJECT_CLAIMED: u32 = 18;
    pub const PLAYER_CREATURES: u32 = 19;
    pub const PLAYER_HAPPY_CREATURES: u32 = 20;
    pub const PLAYER_ANGRY_CREATURES: u32 = 21;
    pub const PLAYER_CREATURES_KILLED: u32 = 22;
    pub const PLAYER_KILLS_CREATURES: u32 = 23;
    pub const PLAYER_ROOM_SLABS: u32 = 24;
    pub const PLAYER_ROOMS: u32 = 25;
    pub const PLAYER_ROOM_SIZE: u32 = 26;
    pub const PLAYER_DOORS: u32 = 27;
    pub const PLAYER_TRAPS: u32 = 28;
    pub const PLAYER_KEEPER_SPELL: u32 = 29;
    pub const PLAYER_GOLD: u32 = 30;
    pub const PLAYER_GOLD_MINED: u32 = 31;
    pub const PLAYER_MANA: u32 = 32;
    pub const PLAYER_DESTROYS: u32 = 33;
    pub const LEVEL_TIME: u32 = 34;
    pub const LEVEL_CREATURES: u32 = 35;
    pub const CREATURE_HEALTH: u32 = 36;
    pub const CREATURE_GOLD_HELD: u32 = 37;
    pub const AP_CONGREGATE_IN: u32 = 39;
    pub const AP_CLAIM_PART_OF: u32 = 40;
    pub const AP_CLAIM_ALL_OF: u32 = 41;
    pub const AP_SLAB_TYPES: u32 = 42;
    pub const PARTY_CREATED: u32 = 43;
    pub const PARTY_MEMBERS_KILLED: u32 = 44;
    pub const PARTY_MEMBERS_CAPTURED: u32 = 45;
    pub const LEVEL_PAY_DAY: u32 = 46;
    pub const PLAYER_KILLED: u32 = 47;
    pub const CREATURE_EXPERIENCE_LEVEL: u32 = 49;
    pub const PLAYER_CREATURES_AT_LEVEL: u32 = 52;
    pub const GUI_BUTTON_PRESSED: u32 = 53;
    pub const CREATURE_HUNGER_SATED: u32 = 54;
    pub const CREATURE_PICKS_UP_PORTAL_GEM: u32 = 55;
    pub const PLAYER_DUNGEON_BREACHED: u32 = 56;
    pub const PLAYER_ENEMY_BREACHED: u32 = 57;
    pub const PLAYER_CREATURE_PICKED_UP: u32 = 58;
    pub const PLAYER_CREATURE_DROPPED: u32 = 59;
    pub const PLAYER_CREATURE_SLAPPED: u32 = 60;
    pub const PLAYER_CREATURE_SACKED: u32 = 61;
    pub const AP_TAG_PART_OF: u32 = 62;
    pub const CREATURE_SACKED: u32 = 63;
    pub const PARTY_MEMBERS_INCAPACITATED: u32 = 64;
    pub const CREATURE_PICKED_UP: u32 = 65;
    pub const LEVEL_PLAYED: u32 = 67;
    pub const PLAYER_ROOM_FURNITURE: u32 = 68;
    pub const AP_TAG_ALL_OF: u32 = 69;
    pub const AP_POSESSED_CREATURE_ENTERS: u32 = 70;
    pub const PLAYER_SLAPS: u32 = 71;
    pub const GUI_TRANSITION_ENDS: u32 = 72;
    pub const PLAYER_CREATURES_GROUPED: u32 = 73;
    pub const PLAYER_CREATURES_DYING: u32 = 74;
}

/// Порт `TriggerAction.ActionType` — идентификаторы действий.
pub mod action_type {
    pub const CREATE_CREATURE: u32 = 1;
    pub const CREATE_PORTAL_GEM: u32 = 2;
    pub const SEND_TO_AP: u32 = 3;
    pub const DISPLAY_OBJECTIVE: u32 = 4;
    pub const INFORMATION: u32 = 5;
    pub const MAKE: u32 = 6;
    pub const FLAG: u32 = 7;
    pub const INITIALIZE_TIMER: u32 = 8;
    pub const FLASH_BUTTON: u32 = 9;
    pub const WIN_GAME: u32 = 10;
    pub const LOSE_GAME: u32 = 11;
    pub const WIN_SUBOBJECTIVE: u32 = 12;
    pub const LOSE_SUBOBJECTIVE: u32 = 13;
    pub const CREATE_HERO_PARTY: u32 = 14;
    pub const SET_OBJECTIVE: u32 = 15;
    pub const FLASH_ACTION_POINT: u32 = 16;
    pub const REVEAL_ACTION_POINT: u32 = 17;
    pub const SET_ALLIANCE: u32 = 18;
    pub const ATTACH_PORTAL_GEM: u32 = 20;
    pub const FORCE_FIRST_PERSON: u32 = 21;
    pub const ALTER_TERRAIN_TYPE: u32 = 22;
    pub const SET_TIME_LIMIT: u32 = 23;
    pub const PLAY_SPEECH: u32 = 24;
    pub const DISPLAY_TEXT_STRING: u32 = 25;
    pub const ZOOM_TO_ACTION_POINT: u32 = 26;
    pub const ROTATE_AROUND_ACTION_POINT: u32 = 27;
    pub const GENERATE_CREATURE: u32 = 28;
    pub const MAKE_HUNGRY: u32 = 29;
    pub const SHOW_HEALTH_FLOWER: u32 = 30;
    pub const FOLLOW_CAMERA_PATH: u32 = 31;
    pub const COLLAPSE_HERO_GATE: u32 = 32;
    pub const ALTER_SPEED: u32 = 33;
    pub const SET_MUSIC_LEVEL: u32 = 34;
    pub const REMOVE_FROM_MAP: u32 = 35;
    pub const SET_FIGHT_FLAG: u32 = 36;
    pub const SET_PORTAL_STATUS: u32 = 37;
    pub const SET_WIDESCREEN_MODE: u32 = 38;
    pub const MAKE_OBJECTIVE: u32 = 42;
    pub const ZOOM_TO: u32 = 43;
    pub const SET_CREATURE_MOODS: u32 = 44;
    pub const SET_SYSTEM_MESSAGES: u32 = 45;
    pub const DISPLAY_SLAB_OWNER: u32 = 46;
    pub const DISPLAY_NEXT_ROOM_TYPE: u32 = 47;
    pub const TOGGLE_EFFECT_GENERATOR: u32 = 48;
    pub const CHANGE_ROOM_OWNER: u32 = 49;
    pub const SET_SLAPS_LIMIT: u32 = 50;
    pub const SET_TIMER_SPEECH: u32 = 51;
}

/// Порт `TriggerGeneric.ComparisonType`.
pub mod comparison_type {
    pub const NONE: u8 = 0;
    pub const LESS_THAN: u8 = 1;
    pub const LESS_OR_EQUAL_TO: u8 = 2;
    pub const EQUAL_TO: u8 = 3;
    pub const GREATER_THAN: u8 = 4;
    pub const GREATER_OR_EQUAL_TO: u8 = 5;
    pub const NOT_EQUAL_TO: u8 = 6;
}

/// Данные триггера: порт `setUserData(name, value)` — те же строковые ключи.
pub type UserData = HashMap<String, u32>;

/// Общие поля триггера (порт `Trigger`).
#[derive(Debug, Clone, Default)]
pub struct TriggerCommon {
    pub id: u16,
    /// SiblingID.
    pub id_next: u16,
    /// ChildID.
    pub id_child: u16,
    pub repeat_times: u8,
    pub data: UserData,
}

/// Порт `TriggerGeneric` — условие.
#[derive(Debug, Clone, Default)]
pub struct TriggerGeneric {
    pub common: TriggerCommon,
    /// Порт `TriggerGeneric.TargetType` (сырое значение).
    pub trigger_type: u32,
    /// Порт `TriggerGeneric.ComparisonType` (сырое значение; не для всех типов).
    pub comparison: Option<u8>,
}

/// Порт `TriggerAction` — действие.
#[derive(Debug, Clone, Default)]
pub struct TriggerAction {
    pub common: TriggerCommon,
    /// Порт `TriggerAction.ActionType` (сырое значение).
    pub action_type: u32,
}

/// Порт `Trigger`.
#[derive(Debug, Clone)]
pub enum Trigger {
    Generic(TriggerGeneric),
    Action(TriggerAction),
}

impl Trigger {
    pub fn id(&self) -> u16 {
        match self {
            Trigger::Generic(t) => t.common.id,
            Trigger::Action(t) => t.common.id,
        }
    }
}

/// Порт `readAndCheckNull(size)`: проверить нули И потреблять `len` байт.
/// Раньше курсор не сдвигался, из-за чего поля читались не с тех смещений.
fn check_null(d: &mut ByteReader, body: &[u8], len: usize) -> Result<(), KwdError> {
    let at = d.position();
    for i in at..at + len {
        if let Some(b) = body.get(i) {
            if *b != 0 {
                log::warn!("Value not 0! Was {}!", b);
            }
        }
    }
    d.skip(len)?;
    Ok(())
}

/// Порт `KwdFile.readTriggers(KwdHeader, IResourceReader)`.
pub fn read_triggers(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Trigger>, KwdError> {
    // Оригинал: readChunk(size - headerSize) — не dataSize!
    let chunk = ((header.size - header.header_size as u64).min(r.remaining() as u64)) as usize;
    let data = r.read_bytes(chunk)?;
    let mut reader = ByteReader::new(data);

    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let mut tag = [0u32; 2];
        for t in &mut tag {
            *t = reader.read_u32()?;
        }
        let offset = reader.position();

        let trigger = match tag[0] {
            TRIGGER_GENERIC => {
                let body = reader.read_bytes(tag[1] as usize)?;
                let n = body.len();
                let trigger_type = body[n - 2];
                let repeat_times = body[n - 1];
                let mut common = TriggerCommon {
                    repeat_times,
                    ..Default::default()
                };
                // id/idNext/idChild после 8 байтов данных
                common.id = u16::from_le_bytes([body[8], body[9]]);
                common.id_next = u16::from_le_bytes([body[10], body[11]]);
                common.id_child = u16::from_le_bytes([body[12], body[13]]);
                // body[14..16] — пропуск в оригинале

                let mut d = ByteReader::new(&body[..8]);
                let mut comparison = None;
                let t = trigger_type as u32;
                match t {
                    target_type::AP_CONGREGATE_IN | target_type::AP_POSESSED_CREATURE_ENTERS => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "targetId")?; // creatureId, objectId
                        d_u8(&mut d, &mut common.data, "targetType")?; // 3 = Creature, 6 = Object
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::AP_SLAB_TYPES => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "terrainId")?;
                        check_null(&mut d, &body[0..8], 1)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::AP_TAG_PART_OF
                    | target_type::AP_TAG_ALL_OF
                    | target_type::AP_CLAIM_PART_OF
                    | target_type::AP_CLAIM_ALL_OF => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, &body[0..8], 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_DUNGEON_BREACHED | target_type::PLAYER_ENEMY_BREACHED => {
                        d_u8(&mut d, &mut common.data, "playerId")?; // 0 = Any
                        check_null(&mut d, &body[0..8], 7)?;
                    }
                    target_type::PLAYER_KILLED => {
                        d_u8(&mut d, &mut common.data, "playerId")?; // 0 = Any
                        check_null(&mut d, &body[0..8], 3)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_CREATURE_PICKED_UP
                    | target_type::PLAYER_CREATURE_SLAPPED
                    | target_type::PLAYER_CREATURE_SACKED => {
                        d_u8(&mut d, &mut common.data, "creatureId")?; // 0 = Any
                        check_null(&mut d, &body[0..8], 7)?;
                    }
                    target_type::PLAYER_CREATURE_DROPPED => {
                        d_u8(&mut d, &mut common.data, "creatureId")?; // 0 = Any
                        d_u8(&mut d, &mut common.data, "roomId")?; // 0 = Any
                        check_null(&mut d, &body[0..8], 6)?;
                    }
                    target_type::PLAYER_CREATURES | target_type::PLAYER_HAPPY_CREATURES => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "creatureId")?;
                        d_u8(&mut d, &mut common.data, "flag")?; // 0x1 = Value, !0x1 = Player
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_ANGRY_CREATURES => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "creatureId")?; // 0 = Any
                        check_null(&mut d, &body[0..8], 2)?; // Фиксированный порог гнева
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_CREATURES_KILLED | target_type::PLAYER_KILLS_CREATURES => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "targetId")?; // playerId
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_ROOMS
                    | target_type::PLAYER_ROOM_SLABS
                    | target_type::PLAYER_ROOM_SIZE => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "roomId")?;
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_ROOM_FURNITURE => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "roomId")?;
                        d_u8(&mut d, &mut common.data, "flag")?; // Игнорируется DKII
                        d_u8(&mut d, &mut common.data, "playerId")?; // Игнорируется DKII
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_DOORS
                    | target_type::PLAYER_TRAPS
                    | target_type::PLAYER_KEEPER_SPELL
                    | target_type::PLAYER_DESTROYS => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "targetId")?; // doorId/trapId/keeperSpellId
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_SLAPS
                    | target_type::PLAYER_GOLD
                    | target_type::PLAYER_GOLD_MINED
                    | target_type::PLAYER_MANA
                    | target_type::PLAYER_CREATURES_GROUPED
                    | target_type::PLAYER_CREATURES_DYING => {
                        comparison = Some(d.read_u8()?);
                        check_null(&mut d, &body[0..8], 1)?;
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_CREATURES_AT_LEVEL => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "targetId")?; // = 0, уровень
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?; // тоже уровень
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::CREATURE_CREATED => {
                        check_null(&mut d, &body[0..8], 4)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::LEVEL_PLAYED
                    | target_type::PARTY_MEMBERS_CAPTURED
                    | target_type::CREATURE_EXPERIENCE_LEVEL
                    | target_type::CREATURE_GOLD_HELD
                    | target_type::CREATURE_HEALTH
                    | target_type::LEVEL_TIME
                    | target_type::LEVEL_CREATURES => {
                        comparison = Some(d.read_u8()?);
                        check_null(&mut d, &body[0..8], 3)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PARTY_MEMBERS_KILLED
                    | target_type::PARTY_MEMBERS_INCAPACITATED => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "unknown")?;
                        check_null(&mut d, &body[0..8], 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::GUI_BUTTON_PRESSED => {
                        // Misc Button = 0, Room = 1, Creature = 2, Door = 3, Trap = 4, Keeper Spell = 5
                        d_u8(&mut d, &mut common.data, "targetType")?;
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        check_null(&mut d, &body[0..8], 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::FLAG => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "targetId")?; // flagId
                        d_u8(&mut d, &mut common.data, "flag")?; // 0x1 = Value, !0x1 = Flag
                        d_u8(&mut d, &mut common.data, "flagId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::TIMER => {
                        comparison = Some(d.read_u8()?);
                        d_u8(&mut d, &mut common.data, "targetId")?; // timerId
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "timerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    // События без параметров
                    target_type::LEVEL_PAY_DAY
                    | target_type::CREATURE_KILLED
                    | target_type::CREATURE_SLAPPED
                    | target_type::CREATURE_ATTACKED
                    | target_type::CREATURE_IMPRISONED
                    | target_type::CREATURE_TORTURED
                    | target_type::CREATURE_CONVERTED
                    | target_type::CREATURE_CLAIMED
                    | target_type::CREATURE_ANGRY
                    | target_type::CREATURE_AFRAID
                    | target_type::CREATURE_STEALS
                    | target_type::CREATURE_LEAVES
                    | target_type::CREATURE_STUNNED
                    | target_type::CREATURE_DYING
                    | target_type::GUI_TRANSITION_ENDS
                    | target_type::CREATURE_PICKED_UP
                    | target_type::CREATURE_SACKED
                    | target_type::CREATURE_PICKS_UP_PORTAL_GEM
                    | target_type::CREATURE_HUNGER_SATED
                    | target_type::PARTY_CREATED => {
                        check_null(&mut d, &body[0..8], 8)?;
                    }
                    _ => {
                        check_null(&mut d, &body[0..8], 8)?;
                        log::warn!("Unsupported Type of TriggerGeneric");
                    }
                }

                Trigger::Generic(TriggerGeneric {
                    common,
                    trigger_type: t,
                    comparison,
                })
            }
            TRIGGER_ACTION => {
                let body = reader.read_bytes(tag[1] as usize)?;
                let n = body.len();
                let action_type = body[n - 2] as u32;
                let repeat_times = body[n - 1];
                let mut common = TriggerCommon {
                    repeat_times,
                    ..Default::default()
                };
                common.id = u16::from_le_bytes([body[8], body[9]]);
                common.id_next = u16::from_le_bytes([body[10], body[11]]);
                common.id_child = u16::from_le_bytes([body[12], body[13]]);

                let mut d = ByteReader::new(&body[..8]);
                let t = action_type;
                match t {
                    action_type::ALTER_TERRAIN_TYPE => {
                        d_u8(&mut d, &mut common.data, "terrainId")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, &body[0..8], 2)?;
                        d_pos(&mut d, &mut common.data)?;
                    }
                    action_type::COLLAPSE_HERO_GATE => {
                        check_null(&mut d, &body[0..8], 4)?;
                        d_pos(&mut d, &mut common.data)?;
                    }
                    action_type::CHANGE_ROOM_OWNER => {
                        check_null(&mut d, &body[0..8], 1)?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, &body[0..8], 2)?;
                        d_pos(&mut d, &mut common.data)?;
                    }
                    action_type::SET_ALLIANCE => {
                        d_u8(&mut d, &mut common.data, "playerOneId")?;
                        d_u8(&mut d, &mut common.data, "playerTwoId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Create, !0 = Break
                        check_null(&mut d, &body[0..8], 5)?;
                    }
                    action_type::SET_CREATURE_MOODS
                    | action_type::SET_SYSTEM_MESSAGES
                    | action_type::SET_TIMER_SPEECH
                    | action_type::SET_WIDESCREEN_MODE
                    | action_type::ALTER_SPEED   // 0 = Walk, !0 = Run
                    | action_type::SET_FIGHT_FLAG // 0 = Don't Fight, !0 = Fight
                    | action_type::SET_PORTAL_STATUS => {
                        // 0 = Closed, !0 = Open
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, &body[0..8], 7)?;
                    }
                    action_type::SET_SLAPS_LIMIT => {
                        check_null(&mut d, &body[0..8], 4)?;
                        d_u32(&mut d, &mut common.data, "value")?; // 0 = Off
                    }
                    action_type::INITIALIZE_TIMER => {
                        d_u8(&mut d, &mut common.data, "timerId")?; // timerId + 1, 16 - Time Limit
                        check_null(&mut d, &body[0..8], 3)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Time limit (max 100 s)
                    }
                    action_type::FLAG => {
                        d_u8(&mut d, &mut common.data, "flagId")?; // flagId + 1, 128 - level score
                        d_u8(&mut d, &mut common.data, "flag")?; // Equal = 12 | Plus = 20 | Minus = 36
                        check_null(&mut d, &body[0..8], 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    action_type::MAKE => {
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "type")?; // MakeType
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Unavailable
                        check_null(&mut d, &body[0..8], 4)?;
                    }
                    action_type::DISPLAY_SLAB_OWNER => {
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, &body[0..8], 7)?;
                    }
                    action_type::DISPLAY_NEXT_ROOM_TYPE
                    | action_type::MAKE_OBJECTIVE // 0 = Off, 1 = Kill, 2 = Imprison, 3 = Convert
                    | action_type::ZOOM_TO_ACTION_POINT => {
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        check_null(&mut d, &body[0..8], 7)?;
                    }
                    action_type::DISPLAY_OBJECTIVE => {
                        d_u32(&mut d, &mut common.data, "objectiveId")?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, &body[0..8], 3)?;
                    }
                    action_type::PLAY_SPEECH => {
                        d_u32(&mut d, &mut common.data, "speechId")?;
                        d_u8(&mut d, &mut common.data, "text")?; // 0 = Show Text
                        d_u8(&mut d, &mut common.data, "introduction")?;
                        d_u16(&mut d, &mut common.data, "pathId")?;
                    }
                    action_type::DISPLAY_TEXT_STRING => {
                        d_u32(&mut d, &mut common.data, "textId")?;
                        check_null(&mut d, &body[0..8], 4)?;
                    }
                    action_type::ATTACH_PORTAL_GEM
                    | action_type::MAKE_HUNGRY
                    | action_type::REMOVE_FROM_MAP
                    | action_type::ZOOM_TO
                    | action_type::WIN_GAME
                    | action_type::LOSE_GAME
                    | action_type::FORCE_FIRST_PERSON
                    | action_type::LOSE_SUBOBJECTIVE
                    | action_type::WIN_SUBOBJECTIVE => {
                        check_null(&mut d, &body[0..8], 8)?;
                    }
                    action_type::SET_MUSIC_LEVEL | action_type::SHOW_HEALTH_FLOWER => {
                        d_u32(&mut d, &mut common.data, "value")?;
                        check_null(&mut d, &body[0..8], 4)?;
                    }
                    action_type::SET_TIME_LIMIT => {
                        d_u8(&mut d, &mut common.data, "timerId")?; // timerId + 1, 16 - Time Limit
                        check_null(&mut d, &body[0..8], 3)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Секунды
                    }
                    action_type::FOLLOW_CAMERA_PATH => {
                        d_u8(&mut d, &mut common.data, "pathId")?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Show Ceiling, !0 = Hide
                        check_null(&mut d, &body[0..8], 5)?;
                    }
                    action_type::FLASH_BUTTON => {
                        d_u8(&mut d, &mut common.data, "type")?; // MakeType
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, &body[0..8], 1)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Секунды
                    }
                    action_type::FLASH_ACTION_POINT => {
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, &body[0..8], 2)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Секунды
                    }
                    action_type::REVEAL_ACTION_POINT => {
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Reveal, !0 = Conceal
                        check_null(&mut d, &body[0..8], 6)?;
                    }
                    action_type::ROTATE_AROUND_ACTION_POINT => {
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Relative, !0 = Absolute
                        d_u16(&mut d, &mut common.data, "angle")?; // Градусы
                        d_u32(&mut d, &mut common.data, "time")?; // Секунды
                    }
                    action_type::CREATE_CREATURE => {
                        d_u8(&mut d, &mut common.data, "creatureId")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "level")?;
                        d_u8(&mut d, &mut common.data, "flag")?; // CreatureFlag
                        d_pos(&mut d, &mut common.data)?;
                    }
                    action_type::SET_OBJECTIVE => {
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "type")?; // Creature.JobType
                        check_null(&mut d, &body[0..8], 2)?;
                        d_u32(&mut d, &mut common.data, "actionPointId")?;
                    }
                    action_type::CREATE_HERO_PARTY => {
                        d_u8(&mut d, &mut common.data, "partyId")?; // partyId + 1
                        d_u8(&mut d, &mut common.data, "type")?; // 0 = None, 1 = IP, 2 = IP Random
                        check_null(&mut d, &body[0..8], 2)?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, &body[0..8], 3)?;
                    }
                    action_type::TOGGLE_EFFECT_GENERATOR => {
                        d_u8(&mut d, &mut common.data, "generatorId")?; // generatorId + 1
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, &body[0..8], 6)?;
                    }
                    action_type::GENERATE_CREATURE => {
                        d_u8(&mut d, &mut common.data, "creatureId")?; // creatureId + 1
                        d_u8(&mut d, &mut common.data, "level")?;
                        check_null(&mut d, &body[0..8], 6)?;
                    }
                    action_type::INFORMATION => {
                        d_u32(&mut d, &mut common.data, "informationId")?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, &body[0..8], 3)?;
                    }
                    action_type::SEND_TO_AP => {
                        check_null(&mut d, &body[0..8], 4)?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, &body[0..8], 3)?;
                    }
                    action_type::CREATE_PORTAL_GEM => {
                        d_u8(&mut d, &mut common.data, "objectId")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, &body[0..8], 2)?;
                        // posX + 1, posY + 1
                        d_pos(&mut d, &mut common.data)?;
                    }
                    _ => {
                        check_null(&mut d, &body[0..8], 8)?;
                        log::warn!("Unsupported Type of TriggerAction");
                    }
                }

                Trigger::Action(TriggerAction {
                    common,
                    action_type: t,
                })
            }
            unknown_tag => {
                reader.skip(tag[1] as usize)?;
                log::warn!("Unsupported trigger type {unknown_tag}!");
                continue;
            }
        };

        // Проверка смещения по размеру из тега
        let expected = offset + tag[1] as usize;
        if reader.position() != expected {
            log::warn!(
                "Record size differs from expected! Buffer offset is {} and should be {}!",
                reader.position(),
                expected
            );
            reader.set_position(expected)?;
        }
        // Java кладёт триггеры в HashMap по id: дубликат перезаписывает
        // прежний. Повторяем это (позиция первого вхождения сохраняется).
        let id = trigger_id(&trigger);
        if let Some(existing) = result.iter_mut().find(|item| trigger_id(item) == id) {
            *existing = trigger;
        } else {
            result.push(trigger);
        }
    }
    Ok(result)
}

fn trigger_id(trigger: &Trigger) -> u16 {
    match trigger {
        Trigger::Generic(t) => t.common.id,
        Trigger::Action(t) => t.common.id,
    }
}

fn d_u8(d: &mut ByteReader, data: &mut UserData, key: &str) -> Result<(), KwdError> {
    let v = d.read_u8()? as u32;
    data.insert(key.to_string(), v);
    Ok(())
}

fn d_u16(d: &mut ByteReader, data: &mut UserData, key: &str) -> Result<(), KwdError> {
    let v = d.read_u16()? as u32;
    data.insert(key.to_string(), v);
    Ok(())
}

fn d_u32(d: &mut ByteReader, data: &mut UserData, key: &str) -> Result<(), KwdError> {
    let v = d.read_u32()?;
    data.insert(key.to_string(), v);
    Ok(())
}

fn d_pos(d: &mut ByteReader, data: &mut UserData) -> Result<(), KwdError> {
    d_u16(d, data, "posX")?;
    d_u16(d, data, "posY")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Java `readAndCheckNull(size)` проверяет нули И потребляет `size` байт.
    /// Без этого поле `value` читалось со смещения 1 вместо 4.
    #[test]
    fn check_null_consumes_bytes_like_java() {
        let body = [0u8, 0, 0, 0, 0x11, 0x22, 0x33, 0x44];
        let mut d = ByteReader::new(&body[..8]);
        check_null(&mut d, &body, 4).unwrap();
        assert_eq!(d.position(), 4);

        let mut data = UserData::new();
        d_u32(&mut d, &mut data, "value").unwrap();
        assert_eq!(data.get("value"), Some(&0x4433_2211));
    }

    #[test]
    fn non_zero_bytes_only_warn_and_still_advance() {
        let body = [1u8, 2, 3, 0, 0, 0, 0, 0];
        let mut d = ByteReader::new(&body[..8]);
        check_null(&mut d, &body, 3).unwrap();
        assert_eq!(d.position(), 3);
    }
}
