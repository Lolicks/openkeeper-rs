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

/// Порт `TriggerGeneric.ComparisonType` (`TriggerGeneric.java:31-57`).
pub mod comparison_type {
    pub const NONE: u8 = 0;
    pub const LESS_THAN: u8 = 1;
    pub const LESS_OR_EQUAL_TO: u8 = 2;
    pub const EQUAL_TO: u8 = 3;
    pub const GREATER_THAN: u8 = 4;
    pub const GREATER_OR_EQUAL_TO: u8 = 5;
    pub const NOT_EQUAL_TO: u8 = 6;
}

/// Порт `ConversionUtils.parseEnum(value, ComparisonType.class)`:
/// неизвестное значение в Java даёт `null` (с предупреждением).
///
/// Раньше здесь сохранялось сырое значение, и потребители получали
/// `Some(unknown)` вместо `None`.
pub fn parse_comparison(value: u8) -> Option<u8> {
    match value {
        comparison_type::NONE
        | comparison_type::LESS_THAN
        | comparison_type::LESS_OR_EQUAL_TO
        | comparison_type::EQUAL_TO
        | comparison_type::GREATER_THAN
        | comparison_type::GREATER_OR_EQUAL_TO
        | comparison_type::NOT_EQUAL_TO => Some(value),
        other => {
            // Java: "Value {0} not specified for enum class {1}!"
            log::warn!("Value {other} not specified for ComparisonType!");
            None
        }
    }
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
    // Короткая запись: Java упала бы, порт осознанно пропускает остаток.
    d.skip(len.min(d.remaining()))?;
    Ok(())
}

/// Порт `KwdFile.readTriggers(KwdHeader, IResourceReader)`.
///
/// Порядок обхода. Java хранит триггеры в `HashMap<Integer, Trigger>`
/// (KwdFile.java:2874), порядок итерации которой не специфицирован и зависит
/// от хеш-таблицы: последовательность триггеров, которую видит инициализация
/// скрипта уровня, у эталона недетерминирована. Порт осознанно сохраняет
/// файловый порядок первого вхождения (см. `insert_trigger`): дедупликация
/// по id совпадает с Java (побеждает последняя запись), а обход детерминирован.
/// Двойная секция TRIGGERS продолжает нумерацию через `mod::merge_triggers_by_id`.
///
/// Порядок в этом списке — только порядок хранения; обход контролов в такте
/// воспроизводит итерацию Java `HashMap` по `triggerId`
/// (`ok-game/triggers_logic.rs`, `java_hashmap_iteration_order`).
pub fn read_triggers(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Trigger>, KwdError> {
    // Оригинал: readChunk(size - headerSize) — не dataSize!
    // Осознанное отличие от Java: при size < headerSize Java бросил бы
    // исключение (отрицательная длина чанка), здесь читается 0 байт.
    let chunk = header
        .size
        .saturating_sub(header.header_size as u64)
        .min(r.remaining() as u64) as usize;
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
                // Java читает тело байт за байтом и на коротком файле бросает
                // исключение; порт осознанно ограничивает длину доступными
                // байтами (см. тест short_record_does_not_panic).
                let short = (tag[1] as usize).min(reader.remaining());
                let body = reader.read_bytes(short)?;
                // Java берёт triggerType/repeatTimes от конца записи
                // (KwdFile.java:2399-2403). Запись короче 2 байт в Java
                // упала бы на индексе; здесь осознанно используем 0.
                let n = body.len();
                let trigger_type = body.get(n.wrapping_sub(2)).copied().unwrap_or(0);
                let repeat_times = body.get(n.wrapping_sub(1)).copied().unwrap_or(0);
                let mut common = TriggerCommon {
                    repeat_times,
                    ..Default::default()
                };
                // Параметры типа читаются из начала записи; id/idNext/idChild
                // лежат после 8 байтов данных (общий хвост). Короткая запись:
                // недостающие параметры нули, id берётся со сдвигом на число
                // недостающих байт (порт терпимее Java, см. тест).
                let mut d = ByteReader::new(body);
                // check_null в Java читает и падает на короткой записи; здесь терпимо.
                let short_body = body;
                let mut comparison = None;
                let t = trigger_type as u32;
                match t {
                    target_type::AP_CONGREGATE_IN | target_type::AP_POSESSED_CREATURE_ENTERS => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "targetId")?; // creatureId, objectId
                        d_u8(&mut d, &mut common.data, "targetType")?; // 3 = Creature, 6 = Object
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::AP_SLAB_TYPES => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "terrainId")?;
                        check_null(&mut d, short_body, 1)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::AP_TAG_PART_OF
                    | target_type::AP_TAG_ALL_OF
                    | target_type::AP_CLAIM_PART_OF
                    | target_type::AP_CLAIM_ALL_OF => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, short_body, 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_DUNGEON_BREACHED | target_type::PLAYER_ENEMY_BREACHED => {
                        d_u8(&mut d, &mut common.data, "playerId")?; // 0 = Any
                        check_null(&mut d, short_body, 7)?;
                    }
                    target_type::PLAYER_KILLED => {
                        d_u8(&mut d, &mut common.data, "playerId")?; // 0 = Any
                        check_null(&mut d, short_body, 3)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_CREATURE_PICKED_UP
                    | target_type::PLAYER_CREATURE_SLAPPED
                    | target_type::PLAYER_CREATURE_SACKED => {
                        d_u8(&mut d, &mut common.data, "creatureId")?; // 0 = Any
                        check_null(&mut d, short_body, 7)?;
                    }
                    target_type::PLAYER_CREATURE_DROPPED => {
                        d_u8(&mut d, &mut common.data, "creatureId")?; // 0 = Any
                        d_u8(&mut d, &mut common.data, "roomId")?; // 0 = Any
                        check_null(&mut d, short_body, 6)?;
                    }
                    target_type::PLAYER_CREATURES | target_type::PLAYER_HAPPY_CREATURES => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "creatureId")?;
                        d_u8(&mut d, &mut common.data, "flag")?; // 0x1 = Value, !0x1 = Player
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_ANGRY_CREATURES => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "creatureId")?; // 0 = Any
                        check_null(&mut d, short_body, 2)?; // Фиксированный порог гнева
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_CREATURES_KILLED | target_type::PLAYER_KILLS_CREATURES => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "targetId")?; // playerId
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_ROOMS
                    | target_type::PLAYER_ROOM_SLABS
                    | target_type::PLAYER_ROOM_SIZE => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "roomId")?;
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_ROOM_FURNITURE => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "roomId")?;
                        d_u8(&mut d, &mut common.data, "flag")?; // Игнорируется DKII
                        d_u8(&mut d, &mut common.data, "playerId")?; // Игнорируется DKII
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_DOORS
                    | target_type::PLAYER_TRAPS
                    | target_type::PLAYER_KEEPER_SPELL
                    | target_type::PLAYER_DESTROYS => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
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
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        check_null(&mut d, short_body, 1)?;
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PLAYER_CREATURES_AT_LEVEL => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "targetId")?; // = 0, уровень
                        d_u8(&mut d, &mut common.data, "flag")?;
                        d_u8(&mut d, &mut common.data, "playerId")?; // тоже уровень
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::CREATURE_CREATED => {
                        check_null(&mut d, short_body, 4)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::LEVEL_PLAYED
                    | target_type::PARTY_MEMBERS_CAPTURED
                    | target_type::CREATURE_EXPERIENCE_LEVEL
                    | target_type::CREATURE_GOLD_HELD
                    | target_type::CREATURE_HEALTH
                    | target_type::LEVEL_TIME
                    | target_type::LEVEL_CREATURES => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        check_null(&mut d, short_body, 3)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::PARTY_MEMBERS_KILLED
                    | target_type::PARTY_MEMBERS_INCAPACITATED => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "unknown")?;
                        check_null(&mut d, short_body, 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::GUI_BUTTON_PRESSED => {
                        // Misc Button = 0, Room = 1, Creature = 2, Door = 3, Trap = 4, Keeper Spell = 5
                        d_u8(&mut d, &mut common.data, "targetType")?;
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        check_null(&mut d, short_body, 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::FLAG => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
                        d_u8(&mut d, &mut common.data, "targetId")?; // flagId
                        d_u8(&mut d, &mut common.data, "flag")?; // 0x1 = Value, !0x1 = Flag
                        d_u8(&mut d, &mut common.data, "flagId")?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    target_type::TIMER => {
                        comparison = parse_comparison(d.read_u8().unwrap_or(0));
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
                        check_null(&mut d, short_body, 8)?;
                    }
                    _ => {
                        check_null(&mut d, short_body, 8)?;
                        log::warn!("Unsupported Type of TriggerGeneric");
                    }
                }

                // Параметры типа в полной записи занимают ровно 8 байт; на
                // короткой id читается со сдвигом на недостающие байты.
                let tail = d.position().min(8);
                let shifted = body.get(tail..).unwrap_or(&[]);
                common.id = le_u16_at(shifted, 0);
                common.id_next = le_u16_at(shifted, 2);
                common.id_child = le_u16_at(shifted, 4);

                Trigger::Generic(TriggerGeneric {
                    common,
                    trigger_type: t,
                    comparison,
                })
            }
            TRIGGER_ACTION => {
                // Короткая запись: порт терпимее Java (см. short_record_does_not_panic).
                let short = (tag[1] as usize).min(reader.remaining());
                let body = reader.read_bytes(short)?;
                // Как и у Generic: type/repeatTimes от конца записи
                // (KwdFile.java:2626-2632), короткая запись в Java упала бы.
                let n = body.len();
                let action_type = body.get(n.wrapping_sub(2)).copied().unwrap_or(0) as u32;
                let repeat_times = body.get(n.wrapping_sub(1)).copied().unwrap_or(0);
                let mut common = TriggerCommon {
                    repeat_times,
                    ..Default::default()
                };
                // Как и у Generic: id/idNext/idChild после 8 байтов данных,
                // короткая запись в Java упала бы; здесь осознанно 0.
                common.id = le_u16_at(body, 8);
                common.id_next = le_u16_at(body, 10);
                common.id_child = le_u16_at(body, 12);

                let mut d = ByteReader::new(&body[..body.len().min(8)]);
                let t = action_type;
                match t {
                    action_type::ALTER_TERRAIN_TYPE => {
                        d_u8(&mut d, &mut common.data, "terrainId")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, body, 2)?;
                        d_pos(&mut d, &mut common.data)?;
                    }
                    action_type::COLLAPSE_HERO_GATE => {
                        check_null(&mut d, body, 4)?;
                        d_pos(&mut d, &mut common.data)?;
                    }
                    action_type::CHANGE_ROOM_OWNER => {
                        check_null(&mut d, body, 1)?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, body, 2)?;
                        d_pos(&mut d, &mut common.data)?;
                    }
                    action_type::SET_ALLIANCE => {
                        d_u8(&mut d, &mut common.data, "playerOneId")?;
                        d_u8(&mut d, &mut common.data, "playerTwoId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Create, !0 = Break
                        check_null(&mut d, body, 5)?;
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
                        check_null(&mut d, body, 7)?;
                    }
                    action_type::SET_SLAPS_LIMIT => {
                        check_null(&mut d, body, 4)?;
                        d_u32(&mut d, &mut common.data, "value")?; // 0 = Off
                    }
                    action_type::INITIALIZE_TIMER => {
                        d_u8(&mut d, &mut common.data, "timerId")?; // timerId + 1, 16 - Time Limit
                        check_null(&mut d, body, 3)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Time limit (max 100 s)
                    }
                    action_type::FLAG => {
                        d_u8(&mut d, &mut common.data, "flagId")?; // flagId + 1, 128 - level score
                        d_u8(&mut d, &mut common.data, "flag")?; // Equal = 12 | Plus = 20 | Minus = 36
                        check_null(&mut d, body, 2)?;
                        d_u32(&mut d, &mut common.data, "value")?;
                    }
                    action_type::MAKE => {
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        d_u8(&mut d, &mut common.data, "type")?; // MakeType
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Unavailable
                        check_null(&mut d, body, 4)?;
                    }
                    action_type::DISPLAY_SLAB_OWNER => {
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, body, 7)?;
                    }
                    action_type::DISPLAY_NEXT_ROOM_TYPE
                    | action_type::MAKE_OBJECTIVE // 0 = Off, 1 = Kill, 2 = Imprison, 3 = Convert
                    | action_type::ZOOM_TO_ACTION_POINT => {
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        check_null(&mut d, body, 7)?;
                    }
                    action_type::DISPLAY_OBJECTIVE => {
                        d_u32(&mut d, &mut common.data, "objectiveId")?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, body, 3)?;
                    }
                    action_type::PLAY_SPEECH => {
                        d_u32(&mut d, &mut common.data, "speechId")?;
                        d_u8(&mut d, &mut common.data, "text")?; // 0 = Show Text
                        d_u8(&mut d, &mut common.data, "introduction")?;
                        d_u16(&mut d, &mut common.data, "pathId")?;
                    }
                    action_type::DISPLAY_TEXT_STRING => {
                        d_u32(&mut d, &mut common.data, "textId")?;
                        check_null(&mut d, body, 4)?;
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
                        check_null(&mut d, body, 8)?;
                    }
                    action_type::SET_MUSIC_LEVEL | action_type::SHOW_HEALTH_FLOWER => {
                        d_u32(&mut d, &mut common.data, "value")?;
                        check_null(&mut d, body, 4)?;
                    }
                    action_type::SET_TIME_LIMIT => {
                        d_u8(&mut d, &mut common.data, "timerId")?; // timerId + 1, 16 - Time Limit
                        check_null(&mut d, body, 3)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Секунды
                    }
                    action_type::FOLLOW_CAMERA_PATH => {
                        d_u8(&mut d, &mut common.data, "pathId")?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Show Ceiling, !0 = Hide
                        check_null(&mut d, body, 5)?;
                    }
                    action_type::FLASH_BUTTON => {
                        d_u8(&mut d, &mut common.data, "type")?; // MakeType
                        d_u8(&mut d, &mut common.data, "targetId")?;
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, body, 1)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Секунды
                    }
                    action_type::FLASH_ACTION_POINT => {
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, body, 2)?;
                        d_u32(&mut d, &mut common.data, "value")?; // Секунды
                    }
                    action_type::REVEAL_ACTION_POINT => {
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        d_u8(&mut d, &mut common.data, "available")?; // 0 = Reveal, !0 = Conceal
                        check_null(&mut d, body, 6)?;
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
                        check_null(&mut d, body, 2)?;
                        d_u32(&mut d, &mut common.data, "actionPointId")?;
                    }
                    action_type::CREATE_HERO_PARTY => {
                        d_u8(&mut d, &mut common.data, "partyId")?; // partyId + 1
                        d_u8(&mut d, &mut common.data, "type")?; // 0 = None, 1 = IP, 2 = IP Random
                        check_null(&mut d, body, 2)?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, body, 3)?;
                    }
                    action_type::TOGGLE_EFFECT_GENERATOR => {
                        d_u8(&mut d, &mut common.data, "generatorId")?; // generatorId + 1
                        d_u8(&mut d, &mut common.data, "available")?;
                        check_null(&mut d, body, 6)?;
                    }
                    action_type::GENERATE_CREATURE => {
                        d_u8(&mut d, &mut common.data, "creatureId")?; // creatureId + 1
                        d_u8(&mut d, &mut common.data, "level")?;
                        check_null(&mut d, body, 6)?;
                    }
                    action_type::INFORMATION => {
                        d_u32(&mut d, &mut common.data, "informationId")?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, body, 3)?;
                    }
                    action_type::SEND_TO_AP => {
                        check_null(&mut d, body, 4)?;
                        d_u8(&mut d, &mut common.data, "actionPointId")?;
                        check_null(&mut d, body, 3)?;
                    }
                    action_type::CREATE_PORTAL_GEM => {
                        d_u8(&mut d, &mut common.data, "objectId")?;
                        d_u8(&mut d, &mut common.data, "playerId")?;
                        check_null(&mut d, body, 2)?;
                        // posX + 1, posY + 1
                        d_pos(&mut d, &mut common.data)?;
                    }
                    _ => {
                        check_null(&mut d, body, 8)?;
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
                // Java не пропускает checkOffset и для неизвестного тега
                // (KwdFile.java:2864-2878): в норме смещение уже совпадает.
                let expected = offset + tag[1] as usize;
                if reader.position() != expected {
                    reader.set_position(expected)?;
                }
                continue;
            }
        };

        // Проверка смещения по размеру из тега. Короткая запись дальше
        // доступного буфера не ищется (порт осознанно терпимее Java).
        let expected = (offset + tag[1] as usize).min(reader.position() + reader.remaining());
        if reader.position() != expected {
            log::warn!(
                "Record size differs from expected! Buffer offset is {} and should be {}!",
                reader.position(),
                expected
            );
            if expected > reader.position() {
                // Нехватка байт в короткой записи допустима (порт терпимее Java).
                let skip = (expected - reader.position()).min(reader.remaining());
                reader.skip(skip)?;
            } else {
                reader.set_position(expected)?;
            }
        }
        // Java кладёт триггеры в HashMap по id: дубликат перезаписывает
        // прежний. Повторяем это (позиция первого вхождения сохраняется).
        insert_trigger(&mut result, trigger);
    }
    Ok(result)
}

/// Little-endian u16 по смещению; недостающие байты считаются нулями
/// (Java на короткой записи бросил бы исключение).
fn le_u16_at(body: &[u8], at: usize) -> u16 {
    let lo = body.get(at).copied().unwrap_or(0);
    let hi = body.get(at + 1).copied().unwrap_or(0);
    u16::from_le_bytes([lo, hi])
}

fn trigger_id(trigger: &Trigger) -> u16 {
    match trigger {
        Trigger::Generic(t) => t.common.id,
        Trigger::Action(t) => t.common.id,
    }
}

/// Порт `triggers.put(trigger.getId(), trigger)` (`KwdFile.java:2874`).
///
/// Запись с тем же id заменяется на месте (порядок первого вхождения
/// сохраняется), новая добавляется в конец. Повторная секция TRIGGERS
/// использует эту же функцию через `mod::merge_triggers_by_id`.
///
/// Осознанное отличие от Java: эталон итерирует `HashMap` в неспецифицированном
/// порядке, порт — в файловом (детерминизм как осознанное улучшение;
/// семантика дедупликации по id не меняется). См. `read_triggers`.
pub(crate) fn insert_trigger(list: &mut Vec<Trigger>, trigger: Trigger) {
    let id = trigger_id(&trigger);
    if let Some(existing) = list.iter_mut().find(|item| trigger_id(item) == id) {
        *existing = trigger;
    } else {
        list.push(trigger);
    }
}

// Нехватка байт в короткой записи даёт 0 (порт терпимее Java, которая
// бросила бы исключение; см. тест short_record_does_not_panic).
fn d_u8(d: &mut ByteReader, data: &mut UserData, key: &str) -> Result<(), KwdError> {
    let v = d.read_u8().unwrap_or(0) as u32;
    data.insert(key.to_string(), v);
    Ok(())
}

fn d_u16(d: &mut ByteReader, data: &mut UserData, key: &str) -> Result<(), KwdError> {
    let v = d.read_u16().unwrap_or(0) as u32;
    data.insert(key.to_string(), v);
    Ok(())
}

fn d_u32(d: &mut ByteReader, data: &mut UserData, key: &str) -> Result<(), KwdError> {
    let v = d.read_u32().unwrap_or(0);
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

    /// `ConversionUtils.parseEnum` (`ConversionUtils.java:236-245`):
    /// известное значение сохраняется, неизвестное даёт `null` → `None`.
    #[test]
    fn comparison_parse_enum_semantics() {
        for value in 0..=6u8 {
            assert_eq!(parse_comparison(value), Some(value));
        }
        assert_eq!(parse_comparison(7), None);
        assert_eq!(parse_comparison(255), None);
    }

    /// Собирает запись триггера в формате KwdFile.readTriggers: тег
    /// [тип][размер], 8 байт данных, id/idNext/idChild, затем triggerType и
    /// repeatTimes (последние 2 байта, они же «пропуск» после id-полей).
    fn record(tag: u32, data: [u8; 8], id: u16, next: u16, child: u16, kind: u8, repeat: u8) -> Vec<u8> {
        let mut body = Vec::with_capacity(16);
        body.extend_from_slice(&data);
        body.extend_from_slice(&id.to_le_bytes());
        body.extend_from_slice(&next.to_le_bytes());
        body.extend_from_slice(&child.to_le_bytes());
        body.push(kind);
        body.push(repeat);
        let mut out = tag.to_le_bytes().to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn parse(records: &[Vec<u8>]) -> Vec<Trigger> {
        let mut data = Vec::new();
        for r in records {
            data.extend_from_slice(r);
        }
        let header = KwdHeader {
            id: super::super::MapDataType::TRIGGERS,
            size: 40 + data.len() as u64,
            header_size: 40,
            check_one: 0,
            item_count: records.len() as u32,
            width: 0,
            height: 0,
            unknown: 0,
            date_created: None,
            date_modified: None,
            check_two: 0,
            data_size: data.len() as u32,
        };
        read_triggers(&header, &mut ByteReader::new(&data)).unwrap()
    }

    /// `KwdFile.java:2406-2615`: параметры типов с comparison и value.
    #[test]
    fn generic_trigger_parameters() {
        // PLAYER_GOLD: comparison, 1 пропуск, flag, playerId, value.
        let data = [3, 0, 1, 2, 0x10, 0x27, 0, 0];
        let triggers = parse(&[record(
            TRIGGER_GENERIC,
            data,
            5,
            6,
            7,
            target_type::PLAYER_GOLD as u8,
            255,
        )]);
        let Trigger::Generic(t) = &triggers[0] else {
            panic!("expected generic");
        };
        assert_eq!(t.trigger_type, target_type::PLAYER_GOLD);
        assert_eq!(t.comparison, Some(comparison_type::EQUAL_TO));
        assert_eq!((t.common.id, t.common.id_next, t.common.id_child), (5, 6, 7));
        assert_eq!(t.common.repeat_times, 255);
        assert_eq!(t.common.data.get("flag"), Some(&1));
        assert_eq!(t.common.data.get("playerId"), Some(&2));
        assert_eq!(t.common.data.get("value"), Some(&10_000));
    }

    /// Неизвестное значение comparison в Java даёт `null` (не сырое число).
    #[test]
    fn generic_unknown_comparison_is_none() {
        let data = [200, 0, 1, 2, 0, 0, 0, 0];
        let triggers = parse(&[record(
            TRIGGER_GENERIC,
            data,
            1,
            0,
            0,
            target_type::PLAYER_MANA as u8,
            0,
        )]);
        let Trigger::Generic(t) = &triggers[0] else {
            panic!("expected generic");
        };
        assert_eq!(t.comparison, None);
    }

    /// `KwdFile.java:2538-2559`: события без параметров.
    #[test]
    fn generic_event_without_parameters() {
        let triggers = parse(&[record(
            TRIGGER_GENERIC,
            [0; 8],
            9,
            0,
            0,
            target_type::CREATURE_KILLED as u8,
            1,
        )]);
        let Trigger::Generic(t) = &triggers[0] else {
            panic!("expected generic");
        };
        assert_eq!(t.trigger_type, target_type::CREATURE_KILLED);
        assert_eq!(t.comparison, None);
        assert!(t.common.data.is_empty());
    }

    /// `KwdFile.java:2396-2398` + `2864-2869`: NONE не разбирается (default),
    /// поэтому в данных ничего не сохраняется.
    #[test]
    fn generic_none_type_has_no_parameters() {
        let triggers = parse(&[record(
            TRIGGER_GENERIC,
            [1, 2, 3, 4, 5, 6, 7, 8],
            1,
            0,
            0,
            target_type::NONE as u8,
            0,
        )]);
        let Trigger::Generic(t) = &triggers[0] else {
            panic!("expected generic");
        };
        assert_eq!(t.trigger_type, target_type::NONE);
        assert!(t.common.data.is_empty());
    }

    /// `KwdFile.java:2795-2802`: CREATE_CREATURE с позицией.
    #[test]
    fn action_create_creature_parameters() {
        let mut data = [0u8; 8];
        data[..6].copy_from_slice(&[1, 2, 3, 4, 10, 0]); // creature/player/level/flag/posX
        data[6..].copy_from_slice(&20u16.to_le_bytes()); // posY
        let triggers = parse(&[record(TRIGGER_ACTION, data, 3, 0, 0, action_type::CREATE_CREATURE as u8, 0)]);
        let Trigger::Action(t) = &triggers[0] else {
            panic!("expected action");
        };
        assert_eq!(t.action_type, action_type::CREATE_CREATURE);
        for (key, value) in [
            ("creatureId", 1),
            ("playerId", 2),
            ("level", 3),
            ("flag", 4),
            ("posX", 10),
            ("posY", 20),
        ] {
            assert_eq!(t.common.data.get(key), Some(&value), "{key}");
        }
    }

    /// `KwdFile.java:2851-2854`: неизвестный тип действия читается как 8
    /// нулевых байтов и запись всё равно попадает в результат.
    #[test]
    fn action_unknown_type_is_kept() {
        let triggers = parse(&[record(TRIGGER_ACTION, [0; 8], 4, 0, 0, 250, 7)]);
        let Trigger::Action(t) = &triggers[0] else {
            panic!("expected action");
        };
        assert_eq!(t.action_type, 250);
        assert_eq!(t.common.id, 4);
        assert_eq!(t.common.repeat_times, 7);
        assert!(t.common.data.is_empty());
    }

    /// `KwdFile.java:2515-2527`: PLAYER_SLAPS читает comparison, 1 пропуск,
    /// flag, playerId и value.
    #[test]
    fn generic_player_slaps_layout() {
        let data = [6, 0, 0, 3, 0x2A, 0, 0, 0];
        let triggers = parse(&[record(
            TRIGGER_GENERIC,
            data,
            1,
            0,
            0,
            target_type::PLAYER_SLAPS as u8,
            0,
        )]);
        let Trigger::Generic(t) = &triggers[0] else {
            panic!("expected generic");
        };
        assert_eq!(t.comparison, Some(comparison_type::NOT_EQUAL_TO));
        assert_eq!(t.common.data.get("flag"), Some(&0));
        assert_eq!(t.common.data.get("playerId"), Some(&3));
        assert_eq!(t.common.data.get("value"), Some(&42));
    }

    /// `KwdFile.java:2702-2708`: DISPLAY_SLAB_OWNER читает available и 7
    /// нулевых байтов.
    #[test]
    fn action_display_slab_owner_layout() {
        let triggers = parse(&[record(
            TRIGGER_ACTION,
            [1, 0, 0, 0, 0, 0, 0, 0],
            1,
            0,
            0,
            action_type::DISPLAY_SLAB_OWNER as u8,
            0,
        )]);
        let Trigger::Action(t) = &triggers[0] else {
            panic!("expected action");
        };
        assert_eq!(t.common.data.get("available"), Some(&1));
        assert_eq!(t.common.data.len(), 1);
    }

    /// `KwdFile.java:2709-2715`: ZOOM_TO_ACTION_POINT читает targetId и 7
    /// нулевых байтов.
    #[test]
    fn action_zoom_to_action_point_layout() {
        let triggers = parse(&[record(
            TRIGGER_ACTION,
            [9, 0, 0, 0, 0, 0, 0, 0],
            2,
            0,
            0,
            action_type::ZOOM_TO_ACTION_POINT as u8,
            0,
        )]);
        let Trigger::Action(t) = &triggers[0] else {
            panic!("expected action");
        };
        assert_eq!(t.common.data.get("targetId"), Some(&9));
    }

    /// `KwdFile.java:2788-2793`: ROTATE_AROUND_ACTION_POINT читает два байта,
    /// угол u16 и время u32.
    #[test]
    fn action_rotate_around_action_point_layout() {
        let mut data = [0u8; 8];
        data[..2].copy_from_slice(&[4, 1]); // actionPointId, available
        data[2..4].copy_from_slice(&90u16.to_le_bytes()); // angle
        data[4..].copy_from_slice(&500u32.to_le_bytes()); // time
        let triggers = parse(&[record(
            TRIGGER_ACTION,
            data,
            7,
            8,
            0,
            action_type::ROTATE_AROUND_ACTION_POINT as u8,
            0,
        )]);
        let Trigger::Action(t) = &triggers[0] else {
            panic!("expected action");
        };
        assert_eq!(t.common.data.get("actionPointId"), Some(&4));
        assert_eq!(t.common.data.get("available"), Some(&1));
        assert_eq!(t.common.data.get("angle"), Some(&90));
        assert_eq!(t.common.data.get("time"), Some(&500));
        assert_eq!((t.common.id, t.common.id_next), (7, 8));
    }

    /// Короткая запись не паникует: порт терпимее Java, которая бросила бы
    /// исключение индексации; недостающие параметры читаются как 0.
    #[test]
    fn short_record_does_not_panic() {
        let body = vec![0u8; 4];
        let mut raw = TRIGGER_GENERIC.to_le_bytes().to_vec();
        raw.extend_from_slice(&(body.len() as u32).to_le_bytes());
        raw.extend_from_slice(&body);
        let triggers = parse(&[raw]);
        assert!(matches!(triggers[0], Trigger::Generic(_)));
    }

    /// `KwdFile.java:2864-2869`: неизвестный тег триггера пропускается и НЕ
    /// попадает в результат (`trigger` остаётся null).
    #[test]
    fn unknown_trigger_tag_is_skipped() {
        let triggers = parse(&[
            record(999, [0; 8], 1, 0, 0, 0, 0),
            record(TRIGGER_GENERIC, [0; 8], 2, 0, 0, target_type::NONE as u8, 0),
        ]);
        assert_eq!(triggers.len(), 1);
        assert_eq!(triggers[0].id(), 2);
    }
}
