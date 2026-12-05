//! Порт `Variable.MiscVariable.MiscType`.
//!
//! Значения повторяют id из секции `VARIABLES`; порядок — порядок
//! объявления оригинала. [`MiscType::from_value`] соответствует
//! `ConversionUtils.parseEnum` (неизвестный id → `None`).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

macro_rules! misc_types {
    ($($variant:ident = $id:literal),+ $(,)?) => {
        /// Порт `Variable.MiscVariable.MiscType`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(i32)]
        pub enum MiscType {
            $($variant = $id),+
        }

        impl MiscType {
            /// Все значения в порядке объявления оригинала.
            pub const ALL: &'static [MiscType] = &[$(MiscType::$variant),+];

            /// Порт `ConversionUtils.parseEnum`: неизвестный id → `None`.
            pub fn from_value(value: i32) -> Option<Self> {
                match value {
                    $($id => Some(MiscType::$variant),)+
                    _ => None,
                }
            }

            /// Порт `IValueEnum.getValue`.
            pub const fn value(self) -> i32 {
                self as i32
            }
        }
    };
}

misc_types! {
    EntranceGenerationSpeedSeconds = 3,
    ClaimTileHealth = 4,
    AttackTileHealth = 5,
    RepairTileHealth = 6,
    MineGoldHealth = 7,
    DigRockHealth = 8,
    DigOwnWallHealth = 9,
    DigEnemyWallHealth = 10,
    FillInHealth = 11,
    ReinforceWallHealth = 12,
    RepairWallHealth = 13,
    ConvertRoomHealth = 14,
    AttackRoomHealth = 15,
    RepairRoomHealth = 16,
    ChickenGenerationTimePerHatchery = 18,
    GoldMinedFromGems = 20,
    TimeBetweenReattemptingHungerSeconds = 21,
    TimeBetweenReattemptingSleepSeconds = 22,
    DeadBodyDiesAfterSeconds = 23,
    MaxGoldPerTreasuryTile = 24,
    DecomposeValueNeededForVampire = 25,
    CreatureDyingStateDurationSeconds = 26,
    SpecialIncreaseGoldAmount = 27,
    SpecialIncreaseManaAmount = 28,
    ImpIdleDelayBeforeReevaluationSeconds = 30,
    DelayBeforePayReevaluationSeconds = 31,
    MaxGoldPileOutsideTreasury = 32,
    PayDayFrequencySeconds = 33,
    MotionlessWhileResearchingSeconds = 34,
    MotionlessWhileManufacturingSeconds = 35,
    StateCounterDelayBeforeReattemptEating = 36,
    StateCounterWhileGuarding = 37,
    MotionlessWhilePrayingSeconds = 38,
    MotionlessInPrisonSeconds = 39,
    MotionlessWhileTrainingSeconds = 40,
    MotionlessInCasinoSeconds = 41,
    ExcessManaDecreaseRatePerSecond = 42,
    DefaultHorizontalTerrainWibble = 45,
    DefaultVerticalTerrainWibble = 46,
    RebelMaxFollowers = 47,
    RebelLeavingPercentage = 48,
    RebelBecomeGoodPercentage = 49,
    RebelDefectPercentage = 50,
    TimeBeforeFirstPayDaySeconds = 51,
    DefaultTorchLightRed = 52,
    DefaultTorchLightGreen = 53,
    DefaultTorchLightBlue = 54,
    PrisonModifyCreatureHealthPerSecond = 55,
    DefaultCellingHeightTiles = 67,
    PayDayCutOffTimeSeconds = 68,
    CasinoModifyCreatureGoldPerSecond = 70,
    CasinoBigWinKeeperLossPercentage = 71,
    CreaturesSupportedByFirstPortal = 73,
    ModifyHealthOfCreatureInLairPerSecond = 75,
    ModifyAngerOfCreatureInLairPerSecond = 76,
    ModifyCreatureStats = 77,
    ModifyAngerInCompanyOfHatedCreaturesPerSecond = 78,
    ForceAppliedToSlappedCreature = 79,
    CannotSleepModifyCreatureHealthPerSecond = 82,
    CannotLeaveModifyCreatureHealthPerSecond = 83,
    PlayerRescanIntervalSeconds = 84,
    PlayerRescanRange = 85,
    MaxFreeRangeChickensPerPlayer = 86,
    WoodBridgeLifeOnLavaSeconds = 87,
    CreatureSleepsWhenBelowPercentHealth = 88,
    DoorPickedTimeSeconds = 93,
    MinimumImpThreshold = 94,
    TimeBeforeFreeImpGeneratedSeconds = 95,
    CreatureStunnedTimeSeconds = 96,
    CreatureStunnedEffectDelaySeconds = 97,
    FirstPersonStatIncreasePercentage = 98,
    ManaCostInFirstPersonPerSecond = 100,
    HealthDecreaseWhenOnFirePerSecond = 101,
    ModifyCreatureAngerWhilePrayingPerSecond = 102,
    RoomSellValuePercentageOfCost = 104,
    DoorSellValuePercentageOfCost = 105,
    TrapSellValuePercentageOfCost = 106,
    InsufficientManaImpEvaluationPeriodSeconds = 110,
    DeathWhenPossessingManaReduction = 111,
    PercentageOfManaGainedBySacrificing = 112,
    PossessionFriendlyStatIncreasePercentage = 113,
    PossessionFriendlyHealthIncreasePercentage = 114,
    ModifyCreatureHealthWhilePrayingPerSecond = 115,
    HypnotismManaDrainPerSecond = 116,
    LowManaWarningThreshold = 125,
    TrainingRoomMaxExperienceLevel = 126,
    StunnedDamageIncreasePercentage = 127,
    MaxNumberOfThingsInHand = 128,
    RubberBandAreaLimit = 129,
    GravityConstant = 130,
    DungeonHeartHealthRegenerationPerSecond = 131,
    EPLossSecondWhileNotTraining = 132,
    ModifyAngerWhileSolitaryInPitPerSecond = 133,
    ModifyAngerOfCombatPitVictor = 134,
    ModifyAngerOfPitSpectatorPerSecond = 135,
    ConvertNeutralRoomHealth = 136,
    ManufacturePointLossWhileNoWorkersPerSecond = 138,
    CasinoBigWinnerIncreasedHappinessPercentage = 139,
    DecreaseEntrancePercentageOfLastSackedCreatureType = 140,
    IncreaseEntrancePercentageOfNewCreatureTypes = 141,
    IncreasedWorkRatePercentageOfPlayersTorturedCreatureTypes = 142,
    IncreasedWorkRatePercentageWhenCasinoBigWinOccurs = 143,
    ImpPopCountdownTimeSeconds = 144,
    NumberOfRandomWallDeteriorationsPerSecond = 145,
    WallDeteriorationDamage = 146,
    WallDamageFromShot = 147,
    PercentageChanceOfKillingCreatureInPit = 148,
    ModifyPlayerGoldWhileTrainingPerSecond = 149,
    SkeletonArmyDurationSeconds = 150,
    OvercrowdingJailBreakPercentagePerExtraCreature = 151,
    MaxTimeInGuardRoomBeforeWanderingToGuardPostSeconds = 152,
    AmountOfGoldStolenInFirstPerson = 154,
    BoulderDeteriorationDamagePercentagePerSecond = 155,
    DrunkenDurationSeconds = 156,
    BoulderInitialHealth = 157,
    BoulderSpeedTilesPerSecond = 158,
    BoulderToCreatureDamagePercentage = 159,
    BoulderSpeedToHealthRatio = 160,
    BoulderFearAmount = 161,
    BoulderFearRange = 162,
    DrunkChancePercentagePerDrink = 163,
    IncreasedWorkRatePecentageFromSlapping = 164,
    IncreasedWorkRateDurationFromSlappingSeconds = 165,
    DungeonHeartMaxManaIncrease = 166,
    DungeonHeartManaGenerationIncreasePerSecond = 167,
    TremorDamagePerTerrainTilePerSecond = 168,
    ExternalGuardingDurationSeconds = 169,
    MinimumJobDurationSeconds = 170,
    CreatureCriticalHealthPercentageOfMax = 173,
    DungeonHeartObjectHealth = 174,
    ClaimNeutralManaVaultHealth = 175,
    ClaimEnemyManaVaultHealth = 176,
    CreaturesSupportedPerAdditionalPortal = 177,
    MaxGoldPerDungeonHeartTile = 178,
    ImpExperienceGainPerSecond = 179,
    DungeonHeartClaimScanRadiusTiles = 180,
    StunTimePercentageIncreaseWhenHit = 181,
    CallToArmsFightDistanceTiles = 182,
    DungeonHeartReportingDistanceTiles = 183,
    DwarfDiggingMultiplier = 184,
    TriggerTrapTriggerSpeedTilesPerSecond = 185,
    FirstPersonAccuracyAngleDegrees = 187,
    SpecialReceiveImpsAmount = 188,
    DungeonHeartCreatureGatheringDistanceTiles = 189,
    GuardRoomReportingDistanceTiles = 190,
    GuardPostReportingDistanceTiles = 191,
    CombatPitMaxExperienceLevel = 192,
    TimeInHandBeforeCreaturesBecomeAngrySeconds = 193,
    SlapWorkFasterDurationSeconds = 194,
    SlapSpeedUpDurationSeconds = 195,
    TortureSpeedUpDurationSeconds = 196,
    CasinoWinSpeedUpDurationSeconds = 197,
    CriticalHealthPercentageForHeroLair = 198,
    GamblingModifyCreatureMoneySmilesPerSecond = 199,
    GamblingModifyCreatureMoneyMoneyPerSecond = 200,
    GamblingModifyCreatureAngerSmilesPerSecond = 201,
    GamblingModifyCreatureAngerMoneyPerSecond = 202,
    GamblingDelayBeforeBecomingFearlessSeconds = 203,
    GamblingFearlessDurationSeconds = 204,
    GamblingCreatureJackpotChanceSmilesPerSecond = 205,
    GamblingCreatureJackpotChanceMoneyPerSecond = 206,
    GamblingJackpotPayTimeLimit = 207,
    GamblingJackpotPayTimeLimitMissedAngerPercentageModifier = 208,
    GamblingJackpotBasicAmount = 209,
    FirstPersonRechargeModifyPercentage = 210,
    BackOffMinimumDurationSeconds = 211,
    BackOffMaximumDurationSeconds = 212,
    GoodCreaturesChaseEnemyDurationSeconds = 213,
    EvilCreaturesChaseEnemyDurationSeconds = 214,
    MusicLevelTwoThreatThreshold = 215,
    MusicLevelThreeThreatThreshold = 216,
    MusicLevelFourThreatThreshold = 217,
    TimeBeforeDungeonHeartConstructionBegins = 218,
    DefaultTorchLightIntensity = 219,
    DefaultTorchLightRadiusTiles = 220,
    DefaultTorchLightHeightTiles = 221,
    MaximumManaThreshold = 222,
    MaximumGroupNumberOfFollowers = 223,
    CombatPitMeleeDamageModifierPercentage = 225,
    UpgradedPossessionCostPercentage = 226,
    UpgradedCallToArmsCostPercentage = 227,
    MpdScoreHeroKilled = 228,
    MpdScoreLandOwned = 229,
    MpdScoreGoldSlabsMined = 230,
    MpdScoreItemManufactured = 231,
    MpdScoreCreatureEntered = 232,
    TortureChanceOfDyingWhenConverted = 234,
    MaximumManaGainPerSecond = 235,
    ClaimScanLightRed = 236,
    ClaimScanLightGreen = 237,
    ClaimScanLightBlue = 238,
    PitPercentageDamageTakenOfNormalCombat = 239,
    BoulderSlapDamage = 240,
    // How far short of the gold it can carry a worker counts as full: it stops
    // mining and takes the gold home, and picks up no loose gold.
    WorkerFullGoldMargin = 74,
    LevelRating = 241,
    AverageTime = 242,
    Unknown233 = 233,
    Unknown61 = 61,
    Unknown62 = 62,
    Unknown63 = 63,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_value_round_trips() {
        assert_eq!(MiscType::ALL.len(), 200);

        let mut ids = HashSet::new();
        for &misc_type in MiscType::ALL {
            assert_eq!(MiscType::from_value(misc_type.value()), Some(misc_type));
            assert!(
                ids.insert(misc_type.value()),
                "duplicate id {}",
                misc_type.value()
            );
        }
    }

    #[test]
    fn unknown_values_are_rejected() {
        assert_eq!(MiscType::from_value(0), None);
        assert_eq!(MiscType::from_value(1), None);
        assert_eq!(MiscType::from_value(999), None);
    }

    #[test]
    fn key_values_match_original() {
        assert_eq!(MiscType::ClaimTileHealth.value(), 4);
        assert_eq!(MiscType::MineGoldHealth.value(), 7);
        assert_eq!(MiscType::GoldMinedFromGems.value(), 20);
        assert_eq!(MiscType::WorkerFullGoldMargin.value(), 74);
        assert_eq!(
            MiscType::TimeBeforeDungeonHeartConstructionBegins.value(),
            218
        );
        assert_eq!(MiscType::MaximumManaThreshold.value(), 222);
        assert_eq!(MiscType::LevelRating.value(), 241);
        assert_eq!(MiscType::AverageTime.value(), 242);
    }
}
