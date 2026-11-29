//! Порт `Variable` (`toniarts.openkeeper.tools.convert.map.Variable`):
//! секции VARIABLES (GlobalVariables.kwd + карты).
//!
//! Каждая запись: [id i32][значение i32][unknown1 i32][unknown2 i32].
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;

use super::{KwdError, KwdHeader};
use crate::bytes::ByteReader;

/// Константы `Variable.*` — id типов переменных.
pub mod var_id {
    pub const UNKNOWN_0: i32 = 0;
    pub const CREATURE_POOL: i32 = 1;
    pub const AVAILABILITY: i32 = 2;
    pub const RESEARCH_ORDER: i32 = 17;
    pub const SACRIFICES_ID: i32 = 43;
    pub const CREATURE_STATS_ID: i32 = 65;
    pub const PLAYER_ALLIANCE: i32 = 66;
    pub const UNKNOWN_77: i32 = 77;
    pub const CREATURE_FIRST_PERSON_ID: i32 = 224;
}

/// Порт `Variable.CreaturePool`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CreaturePool {
    pub creature_id: i32,
    pub value: i32,
    pub player_id: i32,
}

/// Порт `Variable.Availability` (типы/значения — сырые).
#[derive(Debug, Clone, Copy, Default)]
pub struct Availability {
    /// Порт `AvailabilityType` (сырое значение).
    pub r#type: u16,
    pub player_id: u16,
    pub type_id: i32,
    /// Порт `AvailabilityValue` (сырое значение).
    pub value: i32,
}

/// Порт `ResearchOrder` (типы — сырые).
#[derive(Debug, Clone, Copy, Default)]
pub struct ResearchOrder {
    /// Порт `ResearchOrderType` (сырое значение).
    pub r#type: i32,
    pub type_id: i32,
    pub research_points: i32,
}

/// Порт `Variable.Sacrifice` (типы — сырые).
#[derive(Debug, Clone, Copy, Default)]
pub struct Sacrifice {
    pub type1: u8,
    pub id1: u8,
    pub type2: u8,
    pub id2: u8,
    pub type3: u8,
    pub id3: u8,
    /// Порт `SacrificeRewardType` (сырое значение).
    pub reward_type: u8,
    pub speech_id: u8,
    pub reward_value: i32,
}

/// Порт `Variable.CreatureStats` (типы статов — сырые).
#[derive(Debug, Clone, Copy, Default)]
pub struct CreatureStats {
    /// Порт `StatType` (сырое значение).
    pub stat_id: i32,
    pub value: i32,
    pub level: i32,
}

/// Порт `Variable.PlayerAlliance`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PlayerAlliance {
    pub player_id_one: i32,
    pub player_id_two: i32,
    pub unknown1: i32,
}

/// Порт `Variable.Unknown`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct UnknownVariable {
    pub variable_id: i32,
    pub value: i32,
    pub unknown1: i32,
    pub unknown2: i32,
}

/// Порт `Variable.MiscVariable` (`MiscType` — сырой id).
#[derive(Debug, Clone, Copy, Default)]
pub struct MiscVariable {
    pub variable_id: i32,
    pub value: i32,
    pub unknown1: i32,
    pub unknown2: i32,
}

/// Порт набора переменных уровня (`initVariables` + `readVariables`).
///
/// GlobalVariables.kwd читается первым, файл карты переопределяет его.
#[derive(Debug, Clone, Default)]
pub struct Variables {
    /// Порт `variables` (MiscVariable по id).
    pub variables: BTreeMap<i32, MiscVariable>,
    /// Порт `availabilities`.
    pub availabilities: Vec<Availability>,
    /// Порт `researchOrder` — порядок = порядок записей.
    pub research_order: Vec<ResearchOrder>,
    /// Порт `creaturePools`: playerId → creatureId → пул.
    pub creature_pools: BTreeMap<i32, BTreeMap<i32, CreaturePool>>,
    /// Порт `creatureStatistics`: level → statId → статы.
    pub creature_statistics: BTreeMap<i32, BTreeMap<i32, CreatureStats>>,
    /// Порт `creatureFirstPersonStatistics`.
    pub creature_first_person_statistics: BTreeMap<i32, CreatureStats>,
    /// Порт `sacrifices`.
    pub sacrifices: Vec<Sacrifice>,
    /// Порт `playerAlliances`.
    pub player_alliances: Vec<PlayerAlliance>,
    /// Порт `unknownVariables`.
    pub unknown_variables: Vec<UnknownVariable>,
}

/// Порт `KwdFile.readVariables(KwdHeader, IResourceReader)`.
pub fn read_variables(
    header: &KwdHeader,
    r: &mut ByteReader,
    vars: &mut Variables,
) -> Result<(), KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);

    for _ in 0..header.item_count {
        if reader.remaining() == 0 {
            log::warn!("Variables end prematurely!");
            break;
        }
        let id = reader.read_i32()?;

        match id {
            var_id::CREATURE_POOL => {
                let pool = CreaturePool {
                    creature_id: reader.read_i32()?,
                    value: reader.read_i32()?,
                    player_id: reader.read_i32()?,
                };
                vars.creature_pools
                    .entry(pool.player_id)
                    .or_default()
                    .insert(pool.creature_id, pool);
            }
            var_id::AVAILABILITY => {
                let availability = Availability {
                    r#type: reader.read_u16()?,
                    player_id: reader.read_u16()?,
                    type_id: reader.read_i32()?,
                    value: reader.read_i32()?,
                };
                vars.availabilities.push(availability);
            }
            var_id::RESEARCH_ORDER => {
                vars.research_order.push(ResearchOrder {
                    r#type: reader.read_i32()?,
                    type_id: reader.read_i32()?,
                    research_points: reader.read_i32()?,
                });
            }
            var_id::SACRIFICES_ID => {
                vars.sacrifices.push(Sacrifice {
                    type1: reader.read_u8()?,
                    id1: reader.read_u8()?,
                    type2: reader.read_u8()?,
                    id2: reader.read_u8()?,
                    type3: reader.read_u8()?,
                    id3: reader.read_u8()?,
                    reward_type: reader.read_u8()?,
                    speech_id: reader.read_u8()?,
                    reward_value: reader.read_i32()?,
                });
            }
            var_id::CREATURE_STATS_ID => {
                let stats = CreatureStats {
                    stat_id: reader.read_i32()?,
                    value: reader.read_i32()?,
                    level: reader.read_i32()?,
                };
                vars.creature_statistics
                    .entry(stats.level)
                    .or_default()
                    .insert(stats.stat_id, stats);
            }
            var_id::CREATURE_FIRST_PERSON_ID => {
                let stats = CreatureStats {
                    stat_id: reader.read_i32()?,
                    value: reader.read_i32()?,
                    level: reader.read_i32()?,
                };
                vars.creature_first_person_statistics.insert(stats.stat_id, stats);
            }
            var_id::PLAYER_ALLIANCE => {
                vars.player_alliances.push(PlayerAlliance {
                    player_id_one: reader.read_i32()?,
                    player_id_two: reader.read_i32()?,
                    unknown1: reader.read_i32()?,
                });
            }
            var_id::UNKNOWN_0 | var_id::UNKNOWN_77 => {
                vars.unknown_variables.push(UnknownVariable {
                    variable_id: id,
                    value: reader.read_i32()?,
                    unknown1: reader.read_i32()?,
                    unknown2: reader.read_i32()?,
                });
            }
            _ => {
                let misc = MiscVariable {
                    variable_id: id,
                    value: reader.read_i32()?,
                    unknown1: reader.read_i32()?,
                    unknown2: reader.read_i32()?,
                };
                vars.variables.insert(id, misc);
            }
        }
    }
    Ok(())
}
