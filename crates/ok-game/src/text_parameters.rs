//! Порт `toniarts.openkeeper.utils.TextParameter` и `TextUtils.parseText`:
//! подстановка параметров `%N` в строки интерфейса из бандла `Text.str`.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

/// Параметр текста (`TextParameter`), id совпадает с номером в `%N`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextParameter {
    Name,
    Cost,
    SpellLevel,
    ClaimedLandMana,
    ManaSources,
    TemplePrayers,
    ImpUpkeep,
    TrapUpkeep,
    SpellManaUsage,
    DungeonHeartHealth,
    PaydayCost,
    IdleCreatureCount,
    ClaimedLandManaGain,
    ManaSourceGain,
    TemplePrayerGain,
    ImpUpkeepLoss,
    TrapOrDoorCost,
    SpellManaCost,
    CurrentDungeonHeartHealth,
    CurrentPaydayCost,
    RoomCost,
    RoomSizeHint,
    HornyTalismanManaCost,
    SpecialCount,
    ManaUsage,
    ManaCostToFire,
    CreatureDescription,
    CreatureFightStyle,
    CreatureInstanceName,
    CreatureName,
    CreatureActivity,
    CreatureStatus,
    CreatureMood,
    CreatureBloodType,
    CreaturePay,
    CreatureGold,
    HealthPercentage,
    RoomUsedCapacity,
    RoomMaxCapacity,
    DungeonHeartMana,
    DungeonHeartMaxMana,
    AttractedCreatureCount,
    PortalCreatureCapacity,
    PortalCount,
    LairCount,
    HatcheryCount,
    TreasuryCount,
    LibraryCount,
    TrainingRoomCount,
    WorkshopCount,
    GuardRoomCount,
    PatrolRouteCount,
    CombatPitCount,
    TortureChamberCount,
    SkeletonCount,
    MaxSkeletonCount,
    PrisonStatus,
    PrisonCount,
    VampireCount,
    MaxVampireCount,
    GraveyardCount,
    TempleCount,
    CasinoCount,
    RoomName,
    RoomUserCount,
    ManaGain,
    Gold,
    EntityName,
    WorkshopItemNumber,
    WorkshopQueueSize,
    TrapTriggerState,
    State,
    EntityGold,
    CreatureEfficiency,
    TreasuryGold,
    TreasuryMaxGold,
    LibraryResearcherCount,
    LibraryMaxResearcherCount,
    WorkshopUsedCapacity,
    WorkshopMaxCapacity,
    GuardRoomGuardCount,
    GuardRoomMaxGuardCount,
    PrisonerCount,
    MaxPrisonerCount,
    PrisonCountAlternative,
    GraveyardMaxVampireCount,
    CasinoPayout,
    CreatureLevel,
    BonusPackNumber,
    CryptStatus,
}

impl TextParameter {
    /// Все параметры в порядке объявления (`TextParameter.values()`).
    pub const ALL: [TextParameter; 90] = [
        Self::Name,
        Self::Cost,
        Self::SpellLevel,
        Self::ClaimedLandMana,
        Self::ManaSources,
        Self::TemplePrayers,
        Self::ImpUpkeep,
        Self::TrapUpkeep,
        Self::SpellManaUsage,
        Self::DungeonHeartHealth,
        Self::PaydayCost,
        Self::IdleCreatureCount,
        Self::ClaimedLandManaGain,
        Self::ManaSourceGain,
        Self::TemplePrayerGain,
        Self::ImpUpkeepLoss,
        Self::TrapOrDoorCost,
        Self::SpellManaCost,
        Self::CurrentDungeonHeartHealth,
        Self::CurrentPaydayCost,
        Self::RoomCost,
        Self::RoomSizeHint,
        Self::HornyTalismanManaCost,
        Self::SpecialCount,
        Self::ManaUsage,
        Self::ManaCostToFire,
        Self::CreatureDescription,
        Self::CreatureFightStyle,
        Self::CreatureInstanceName,
        Self::CreatureName,
        Self::CreatureActivity,
        Self::CreatureStatus,
        Self::CreatureMood,
        Self::CreatureBloodType,
        Self::CreaturePay,
        Self::CreatureGold,
        Self::HealthPercentage,
        Self::RoomUsedCapacity,
        Self::RoomMaxCapacity,
        Self::DungeonHeartMana,
        Self::DungeonHeartMaxMana,
        Self::AttractedCreatureCount,
        Self::PortalCreatureCapacity,
        Self::PortalCount,
        Self::LairCount,
        Self::HatcheryCount,
        Self::TreasuryCount,
        Self::LibraryCount,
        Self::TrainingRoomCount,
        Self::WorkshopCount,
        Self::GuardRoomCount,
        Self::PatrolRouteCount,
        Self::CombatPitCount,
        Self::TortureChamberCount,
        Self::SkeletonCount,
        Self::MaxSkeletonCount,
        Self::PrisonStatus,
        Self::PrisonCount,
        Self::VampireCount,
        Self::MaxVampireCount,
        Self::GraveyardCount,
        Self::TempleCount,
        Self::CasinoCount,
        Self::RoomName,
        Self::RoomUserCount,
        Self::ManaGain,
        Self::Gold,
        Self::EntityName,
        Self::WorkshopItemNumber,
        Self::WorkshopQueueSize,
        Self::TrapTriggerState,
        Self::State,
        Self::EntityGold,
        Self::CreatureEfficiency,
        Self::TreasuryGold,
        Self::TreasuryMaxGold,
        Self::LibraryResearcherCount,
        Self::LibraryMaxResearcherCount,
        Self::WorkshopUsedCapacity,
        Self::WorkshopMaxCapacity,
        Self::GuardRoomGuardCount,
        Self::GuardRoomMaxGuardCount,
        Self::PrisonerCount,
        Self::MaxPrisonerCount,
        Self::PrisonCountAlternative,
        Self::GraveyardMaxVampireCount,
        Self::CasinoPayout,
        Self::CreatureLevel,
        Self::BonusPackNumber,
        Self::CryptStatus,
    ];

    /// `TextParameter.getId`: id параметра (1..=90, без пропусков).
    pub fn id(self) -> u32 {
        // ALL идёт по порядку id, поэтому позиция и есть id - 1.
        let index = Self::ALL.iter().position(|&p| p == self).unwrap_or(0);
        index as u32 + 1
    }

    /// `TextParameter.fromId`.
    pub fn from_id(id: u32) -> Option<Self> {
        id.checked_sub(1)
            .and_then(|index| Self::ALL.get(index as usize))
            .copied()
    }
}

/// Замена параметра (`TextReplacer.getReplacement`).
pub trait TextReplacer {
    fn get_replacement(&mut self, parameter: TextParameter) -> String;
}

/// `TextUtils.getUnsupportedParameterMessage`.
pub fn unsupported_parameter_message(parameter: TextParameter, parser: &str) -> String {
    log::warn!(
        "Text parameter {} is not supported by {}",
        parameter.id(),
        parser
    );
    format!("Parameter {} not implemented!", parameter.id())
}

/// `TextUtils.parseText`: подставляет `%(N|%)` через заменитель.
///
/// Неизвестный номер остаётся как был (`%N`), `%%` даёт `%`.
pub fn parse_text(text: &str, replacer: &mut dyn TextReplacer) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(stripped) = after.strip_prefix('%') {
            out.push('%');
            rest = stripped;
            continue;
        }
        let digits = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
        if digits == 0 {
            // Одиночный `%` не по шаблону: Java-регэксп его не находит.
            out.push('%');
            rest = after;
            continue;
        }
        let id: u32 = after[..digits].parse().unwrap_or(u32::MAX);
        match TextParameter::from_id(id) {
            Some(parameter) => out.push_str(&replacer.get_replacement(parameter)),
            None => {
                log::warn!("Unknown text parameter ID {id}");
                out.push('%');
                out.push_str(&after[..digits]);
            }
        }
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl TextReplacer for Echo {
        fn get_replacement(&mut self, parameter: TextParameter) -> String {
            format!("<{}>", parameter.id())
        }
    }

    #[test]
    fn ids_round_trip_through_all() {
        for (index, parameter) in TextParameter::ALL.into_iter().enumerate() {
            assert_eq!(parameter.id(), index as u32 + 1);
            assert_eq!(TextParameter::from_id(index as u32 + 1), Some(parameter));
        }
        assert_eq!(TextParameter::from_id(0), None);
        assert_eq!(TextParameter::from_id(91), None);
    }

    #[test]
    fn replaces_known_parameters_and_percent() {
        let mut echo = Echo;
        assert_eq!(
            parse_text("100%%: %1 и %90", &mut echo),
            "100%: <1> и <90>"
        );
    }

    #[test]
    fn unknown_parameter_is_kept() {
        let mut echo = Echo;
        assert_eq!(parse_text("x %99 y", &mut echo), "x %99 y");
        assert_eq!(parse_text("x % y", &mut echo), "x % y");
    }
}
