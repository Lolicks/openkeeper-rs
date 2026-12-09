//! Порт `Variable` (`toniarts.openkeeper.tools.convert.map.Variable`):
//! секции VARIABLES (GlobalVariables.kwd + карты).
//!
//! Каждая запись: [id i32][значение i32][unknown1 i32][unknown2 i32].
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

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
///
/// Java-класс лежит в `HashSet`, и его `equals`/`hashCode` сравнивают только
/// `value` и `unknown1` (Variable.java:714-735): `variableId` и `unknown2`
/// игнорируются. Поэтому `PartialEq`/`Hash` реализованы вручную, а не через
/// `derive` (иначе дубликаты не отбрасывались бы).
#[derive(Debug, Clone, Copy, Default)]
pub struct UnknownVariable {
    pub variable_id: i32,
    pub value: i32,
    pub unknown1: i32,
    pub unknown2: i32,
}

impl PartialEq for UnknownVariable {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value && self.unknown1 == other.unknown1
    }
}

impl Eq for UnknownVariable {}

impl Hash for UnknownVariable {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
        self.unknown1.hash(state);
    }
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
    /// Порт `variables` (MiscVariable по id) для известных `MiscType`.
    pub variables: BTreeMap<i32, MiscVariable>,
    /// Порт `variables.put(null, ...)`: Java `parseEnum` для неизвестного
    /// `MiscType` возвращает `null`, поэтому все неизвестные переменные
    /// схлопываются в одну запись (побеждает последняя). Здесь она хранится
    /// отдельно (с сохранением сырого id последней записи), чтобы не менять
    /// тип публичной карты `variables`. См. `KwdFile.readVariables`.
    pub unknown_misc_variable: Option<MiscVariable>,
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

    /// Порт `variables.get(null)` — единственная запись для неизвестных
    /// `MiscType` (Java хранит их под `null`-ключом).
    pub fn unknown_misc(&self) -> Option<&MiscVariable> {
        self.unknown_misc_variable.as_ref()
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
                let alliance = PlayerAlliance {
                    player_id_one: reader.read_i32()?,
                    player_id_two: reader.read_i32()?,
                    unknown1: reader.read_i32()?,
                };
                // Java: playerAlliances — HashSet, повторный равный элемент не
                // добавляется (PlayerAlliance.equals сравнивает все три поля).
                if !vars.player_alliances.contains(&alliance) {
                    vars.player_alliances.push(alliance);
                }
            }
            var_id::UNKNOWN_0 | var_id::UNKNOWN_77 => {
                let unknown = UnknownVariable {
                    variable_id: id,
                    value: reader.read_i32()?,
                    unknown1: reader.read_i32()?,
                    unknown2: reader.read_i32()?,
                };
                // Java: unknownVariables — HashSet; equals/hashCode игнорируют
                // variableId и unknown2 (см. impl для UnknownVariable).
                if !vars.unknown_variables.contains(&unknown) {
                    vars.unknown_variables.push(unknown);
                }
            }
            _ => {
                let value = reader.read_i32()?;
                let unknown1 = reader.read_i32()?;
                let unknown2 = reader.read_i32()?;
                let misc = MiscVariable::with_raw(id, value, unknown1, unknown2);
                if MiscType::from_value(id).is_some() {
                    vars.variables.insert(id, misc);
                } else {
                    // Java `parseEnum` → null-ключ: все неизвестные MiscType
                    // схлопываются в одну запись в Map, побеждает последняя.
                    vars.unknown_misc_variable = Some(misc);
                }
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

    // --- Паритет с Java HashMap/HashSet в readVariables -------------------

    use crate::kwd::MapDataType;

    fn header(item_count: u32, data_size: u32) -> KwdHeader {
        KwdHeader {
            id: MapDataType::VARIABLES,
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

    fn record(id: i32, a: i32, b: i32, c: i32) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&id.to_le_bytes());
        out[4..8].copy_from_slice(&a.to_le_bytes());
        out[8..12].copy_from_slice(&b.to_le_bytes());
        out[12..16].copy_from_slice(&c.to_le_bytes());
        out
    }

    fn parse_vars(records: &[[u8; 16]]) -> Variables {
        let mut data = Vec::new();
        for r in records {
            data.extend_from_slice(r);
        }
        let h = header(records.len() as u32, data.len() as u32);
        let mut vars = Variables::default();
        read_variables(&h, &mut ByteReader::new(&data), &mut vars).unwrap();
        vars
    }

    #[test]
    fn unknown_misc_types_collapse_like_java_null_key() {
        // Java: parseEnum → null → variables.put(null, ...): одна запись,
        // побеждает последняя.
        let vars = parse_vars(&[
            record(999, 10, 0, 0),
            record(1000, 20, 0, 0),
        ]);
        assert!(
            vars.variables.is_empty(),
            "неизвестные MiscType не должны попадать в карту по сырому id"
        );
        let unknown = vars.unknown_misc().expect("null-key entry");
        assert_eq!(unknown.value, 20.0);
        assert_eq!(unknown.variable_id, 1000, "сохранён сырой id последней");
    }

    #[test]
    fn repeated_misc_variable_overrides_by_id() {
        // Java: variables.put(key, ...) в HashMap — запись с тем же MiscType
        // заменяется (вторая секция VARIABLES переопределяет GlobalVariables).
        let id = MiscType::ClaimTileHealth.value();
        let vars = parse_vars(&[record(id, 825, 0, 0), record(id, 900, 1, 2)]);
        let variable = vars.variables.get(&id).expect("known");
        assert_eq!(variable.value, 900.0);
        assert_eq!(variable.unknown1, 1);
        assert_eq!(vars.variables.len(), 1);
    }

    #[test]
    fn known_misc_type_stays_in_raw_id_map() {
        let id = MiscType::ClaimTileHealth.value();
        let vars = parse_vars(&[record(id, 825, 0, 0)]);
        assert!(vars.unknown_misc().is_none());
        assert_eq!(vars.variables.get(&id).expect("known").value, 825.0);
    }

    #[test]
    fn player_alliances_behave_like_hash_set() {
        let id = var_id::PLAYER_ALLIANCE;
        let vars = parse_vars(&[
            record(id, 1, 2, 3),
            record(id, 1, 2, 3), // дубликат
            record(id, 1, 2, 4), // отличается unknown1
        ]);
        assert_eq!(vars.player_alliances.len(), 2);
        assert!(vars
            .player_alliances
            .contains(&PlayerAlliance {
                player_id_one: 1,
                player_id_two: 2,
                unknown1: 3,
            }));
    }

    #[test]
    fn unknown_variables_behave_like_hash_set_with_java_equals() {
        // Unknown.equals игнорирует variableId и unknown2: записи с разными
        // id/unknown2, но одинаковыми value+unknown1 — дубликаты.
        let vars = parse_vars(&[
            record(var_id::UNKNOWN_0, 5, 7, 1),
            record(var_id::UNKNOWN_77, 5, 7, 2), // равен первой по Java
            record(var_id::UNKNOWN_0, 6, 7, 1),  // другой value
        ]);
        assert_eq!(vars.unknown_variables.len(), 2);
        assert!(vars.unknown_variables.contains(&UnknownVariable {
            variable_id: 123, // игнорируется
            value: 5,
            unknown1: 7,
            unknown2: 999, // игнорируется
        }));
    }
}
