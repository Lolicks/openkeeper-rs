//! Порт `Variable` (`toniarts.openkeeper.tools.convert.map.Variable`):
//! секции VARIABLES (GlobalVariables.kwd + карты).
//!
//! Каждая запись: [id i32][значение i32][unknown1 i32][unknown2 i32].
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;

use super::{KwdError, KwdHeader};
use crate::bytes::ByteReader;

pub use super::misc_type::MiscType;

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

/// Порт `Variable.CreatureStats.StatType` — id статов уровня.
pub mod creature_stat_type {
    pub const HEIGHT_TILES: i32 = 0;
    pub const HEALTH: i32 = 1;
    pub const FEAR: i32 = 2;
    pub const THREAT: i32 = 3;
    pub const MELEE_DAMAGE: i32 = 4;
    pub const PAY: i32 = 5;
    pub const MAX_GOLD_HELD: i32 = 6;
    pub const INITIAL_GOLD_HELD: i32 = 7;
    pub const UNKNOWN_8: i32 = 8;
    pub const HUNGER_FILL_CHICKENS: i32 = 9;
    pub const MANA_GENERATED_BY_PRAYER_PER_SECOND: i32 = 10;
    pub const UNKNOWN_11: i32 = 11;
    pub const UNKNOWN_12: i32 = 12;
    pub const EXPERIENCE_POINTS_FOR_NEXT_LEVEL: i32 = 13;
    pub const UNKNOWN_14: i32 = 14;
    pub const EXPERIENCE_POINTS_PER_SECOND: i32 = 15;
    pub const EXPERIENCE_POINTS_FROM_TRAINING_PER_SECOND: i32 = 16;
    pub const RESEARCH_POINTS_PER_SECOND: i32 = 17;
    pub const MANUFACTURE_POINTS_PER_SECOND: i32 = 18;
    pub const DECOMPOSE_VALUE: i32 = 19;
    pub const UNKNOWN_20: i32 = 20;
    pub const SPEED_TILES_PER_SECOND: i32 = 21;
    pub const RUN_SPEED_TILES_PER_SECOND: i32 = 22;
    pub const UNKNOWN_23: i32 = 23;
    pub const TORTURE_TIME_TO_CONVERT_SECONDS: i32 = 24;
    pub const UNKNOWN_25: i32 = 25;
    pub const UNKNOWN_26: i32 = 26;
    pub const POSSESSION_MANA_COST_PER_SECOND: i32 = 27;
    pub const OWN_LAND_HEALTH_INCREASE_PER_SECOND: i32 = 28;
    pub const UNKNOWN_29: i32 = 29;
    pub const DISTANCE_CAN_HEAR_TILES: i32 = 30;
    pub const MELEE_RECHARGE_TIME_SECONDS: i32 = 31;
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

/// Порт `Variable.Availability.AvailabilityType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum AvailabilityType {
    Room = 1,
    Creature = 2,
    Trap = 3,
    Door = 4,
    Spell = 5,
}

/// Порт `Variable.Availability.AvailabilityValue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum AvailabilityValue {
    Unavailable = 1,
    Researchable = 2,
    Available = 3,
    UnavailableRoom = 4,
}

impl Availability {
    pub fn availability_type(&self) -> Option<AvailabilityType> {
        match self.r#type {
            1 => Some(AvailabilityType::Room),
            2 => Some(AvailabilityType::Creature),
            3 => Some(AvailabilityType::Trap),
            4 => Some(AvailabilityType::Door),
            5 => Some(AvailabilityType::Spell),
            _ => None,
        }
    }

    pub fn availability_value(&self) -> Option<AvailabilityValue> {
        match self.value {
            1 => Some(AvailabilityValue::Unavailable),
            2 => Some(AvailabilityValue::Researchable),
            3 => Some(AvailabilityValue::Available),
            4 => Some(AvailabilityValue::UnavailableRoom),
            _ => None,
        }
    }
}

/// Порт `Variable.ResearchOrder.ResearchOrderType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ResearchOrderType {
    Room = 1,
    Door = 2,
    Trap = 3,
    Spell = 4,
}

/// Порт `ResearchOrder`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ResearchOrder {
    /// Порт `ResearchOrderType` (сырое значение).
    pub r#type: i32,
    pub type_id: i32,
    pub research_points: i32,
}

impl ResearchOrder {
    /// Неизвестные типы сохраняются при чтении, но Java сопоставляет их с `null`.
    pub fn order_type(&self) -> Option<ResearchOrderType> {
        match self.r#type {
            1 => Some(ResearchOrderType::Room),
            2 => Some(ResearchOrderType::Door),
            3 => Some(ResearchOrderType::Trap),
            4 => Some(ResearchOrderType::Spell),
            _ => None,
        }
    }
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

/// Порт `ConversionUtils.FLOAT`: делитель fixed-point значений.
const CONVERSION_FLOAT: f32 = 4096.0;

/// Порт `Variable.MiscVariable`.
///
/// Java хранит id как `MiscType` (null для неизвестных). В Rust id остаётся
/// сырым, чтобы не терять неизвестные переменные; [`MiscType::from_value`]
/// даёт именованное значение.
#[derive(Debug, Clone, Copy, Default)]
pub struct MiscVariable {
    pub variable_id: i32,
    /// Порт `getValue`: значение после конверсии `setValue`.
    pub value: f32,
    pub unknown1: i32,
    pub unknown2: i32,
}

impl MiscVariable {
    /// Порт `setVariableId` + `setValue`: id задаётся до значения, поэтому
    /// конверсия зависит от типа переменной.
    pub fn with_raw(variable_id: i32, raw_value: i32, unknown1: i32, unknown2: i32) -> Self {
        Self {
            variable_id,
            value: convert_value(variable_id, raw_value),
            unknown1,
            unknown2,
        }
    }

    /// Порт `getValue`.
    pub fn get_value(&self) -> f32 {
        self.value
    }
}

/// Порт `MiscVariable.setValue`: особые случаи конверсии оригинала.
fn convert_value(variable_id: i32, value: i32) -> f32 {
    match MiscType::from_value(variable_id) {
        Some(MiscType::LevelRating) => (value >> 12) as f32,
        Some(
            MiscType::BoulderDeteriorationDamagePercentagePerSecond
            | MiscType::BoulderSpeedTilesPerSecond
            | MiscType::TriggerTrapTriggerSpeedTilesPerSecond
            | MiscType::DefaultTorchLightRadiusTiles
            | MiscType::DefaultTorchLightHeightTiles,
        ) => value as f32 / CONVERSION_FLOAT,
        _ => value as f32,
    }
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

impl Variables {
    /// Порт `gameSettings.get(MiscType)`.
    pub fn misc(&self, misc_type: MiscType) -> Option<&MiscVariable> {
        self.variables.get(&misc_type.value())
    }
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
                vars.creature_first_person_statistics
                    .insert(stats.stat_id, stats);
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
                let value = reader.read_i32()?;
                let unknown1 = reader.read_i32()?;
                let unknown2 = reader.read_i32()?;
                let misc = MiscVariable::with_raw(id, value, unknown1, unknown2);
                vars.variables.insert(id, misc);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn misc_value_uses_java_conversions() {
        // LEVEL_RATING: value >> 12.
        let rating = MiscVariable::with_raw(MiscType::LevelRating.value(), 100_000, 0, 0);
        assert_eq!(rating.get_value(), (100_000 >> 12) as f32);

        // Пять fixed-point переменных делятся на ConversionUtils.FLOAT.
        for misc_type in [
            MiscType::BoulderDeteriorationDamagePercentagePerSecond,
            MiscType::BoulderSpeedTilesPerSecond,
            MiscType::TriggerTrapTriggerSpeedTilesPerSecond,
            MiscType::DefaultTorchLightRadiusTiles,
            MiscType::DefaultTorchLightHeightTiles,
        ] {
            let variable = MiscVariable::with_raw(misc_type.value(), 6144, 0, 0);
            assert_eq!(variable.get_value(), 1.5, "{misc_type:?}");
        }

        // Обычная переменная остаётся целым значением во float.
        let claim = MiscVariable::with_raw(MiscType::ClaimTileHealth.value(), 825, 0, 0);
        assert_eq!(claim.get_value(), 825.0);

        // Неизвестный id: parseEnum вернул бы null, значение просто во float.
        let unknown = MiscVariable::with_raw(999, 123, 0, 0);
        assert_eq!(unknown.get_value(), 123.0);
    }

    #[test]
    fn misc_lookup_uses_raw_id() {
        let mut vars = Variables::default();
        vars.variables.insert(
            MiscType::MaximumManaThreshold.value(),
            MiscVariable::with_raw(MiscType::MaximumManaThreshold.value(), 200_000, 0, 0),
        );

        assert_eq!(
            vars.misc(MiscType::MaximumManaThreshold)
                .unwrap()
                .get_value(),
            200_000.0
        );
        assert!(vars.misc(MiscType::ClaimTileHealth).is_none());
    }
}
