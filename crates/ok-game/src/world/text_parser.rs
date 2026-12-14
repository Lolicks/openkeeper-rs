//! Порт `toniarts.openkeeper.view.text.*`: подсказки под курсором.
//!
//! `MapTileTextParser` выбирает id текста тайла, `RoomTextParser`,
//! `CreatureTextParser` и `IconTextParser` подставляют параметры `%N` в
//! строки бандла `Interface/Texts/Text.str` (`TextParserService`
//! объединяет их). Рендер-часть (наведение, `MapHoverHint`) живёт в
//! `ok-render`.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::terrain::Terrain;

use super::research_work::AiState;
use super::NEUTRAL_PLAYER_ID;
use crate::keeper::GOOD_PLAYER_ID;
use crate::text_parameters::{parse_text, unsupported_parameter_message, TextParameter, TextReplacer};

/// `MapTileTextParser`: terrains, for which DK II picks its own tooltip.
pub const DIRT_PATH: u8 = 3;
pub const CLAIMED_PATH: u8 = 8;
pub const REINFORCED_WALL: u8 = 9;
pub const FOG_OF_WAR: u8 = 27;
pub const EDGE_OF_MAP: u8 = 30;
pub const CLAIMED_MANA_VAULT: u8 = 32;
pub const CLAIM_SCAN: u8 = 38;

/// `MapTileTextParser.getTooltipTextId`: id текста подсказки тайла
/// (0 — подсказки нет).
pub fn map_tile_tooltip_text_id(terrain: &Terrain, owner_id: u8, player_id: u8) -> u16 {
    let own = owner_id == player_id;
    match terrain.terrain_id {
        // You cannot build on this unclaimed terrain
        DIRT_PATH => 2797,
        CLAIMED_PATH => {
            if own {
                2798
            } else {
                2487
            }
        }
        REINFORCED_WALL => {
            if own {
                terrain.tooltip_string_id
            } else {
                2481
            }
        }
        // Fog of War, DK II never explores the map edge (sub_42D4A0)
        EDGE_OF_MAP => 348,
        CLAIMED_MANA_VAULT => {
            if own {
                2799
            } else {
                2501
            }
        }
        // This area has not yet been explored
        FOG_OF_WAR | CLAIM_SCAN => 2473,
        _ => terrain.tooltip_string_id,
    }
}

/// `MapTileTextParser.getReplacement`: `HEALTH_PERCENTAGE`, `MANA_GAIN`,
/// `GOLD` тайла.
pub fn parse_map_tile_text(
    text: &str,
    health_percent: i32,
    mana_gain: i32,
    gold: i32,
) -> String {
    struct Replacer {
        health_percent: i32,
        mana_gain: i32,
        gold: i32,
    }
    impl TextReplacer for Replacer {
        fn get_replacement(&mut self, parameter: TextParameter) -> String {
            match parameter {
                TextParameter::HealthPercentage => self.health_percent.to_string(),
                TextParameter::ManaGain => self.mana_gain.to_string(),
                TextParameter::Gold => self.gold.to_string(),
                other => unsupported_parameter_message(other, "MapTileTextParser"),
            }
        }
    }
    let mut replacer = Replacer {
        health_percent,
        mana_gain,
        gold,
    };
    parse_text(text, &mut replacer)
}

/// `RoomTextParser.ROOM_IDS`: параметр → room id (счётчик комнат игрока).
pub fn room_id_for_parameter(parameter: TextParameter) -> Option<u8> {
    Some(match parameter {
        TextParameter::PortalCount => 3,
        TextParameter::LairCount => 2,
        TextParameter::HatcheryCount => 4,
        TextParameter::TreasuryCount => 1,
        TextParameter::LibraryCount => 6,
        TextParameter::TrainingRoomCount => 7,
        TextParameter::WorkshopCount => 10,
        TextParameter::GuardRoomCount => 9,
        TextParameter::CombatPitCount => 16,
        TextParameter::TortureChamberCount => 12,
        TextParameter::PrisonCount | TextParameter::PrisonCountAlternative => 11,
        TextParameter::GraveyardCount => 14,
        TextParameter::TempleCount => 13,
        TextParameter::CasinoCount => 15,
        _ => return None,
    })
}

/// Хранилища комнаты, которые показывает `RoomTextParser`
/// (`IRoomInformation.getUsedCapacity(...)` и `getMaxCapacity(...)`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoomCapacities {
    pub health_percent: i32,
    pub used: i32,
    pub max: i32,
    pub used_spell_book: i32,
    pub max_spell_book: i32,
    pub used_gold: i32,
    pub max_gold: i32,
    pub used_researcher: i32,
    pub max_researcher: i32,
    pub prison_open: bool,
}

/// Данные для `RoomTextParser`.
pub struct RoomText<'a> {
    pub world: &'a super::World,
    /// Владелец комнаты: счётчики и мана его хранителя.
    pub owner_id: u8,
    pub capacities: RoomCapacities,
}

impl TextReplacer for RoomText<'_> {
    fn get_replacement(&mut self, parameter: TextParameter) -> String {
        if let Some(room_id) = room_id_for_parameter(parameter) {
            return self.world.room_type_count(self.owner_id, room_id).to_string();
        }
        let capacities = self.capacities;
        let keeper = self.world.keeper(self.owner_id);
        match parameter {
            TextParameter::HealthPercentage => capacities.health_percent.to_string(),
            // Библиотека показывает место на полках, исследователи — отдельно.
            TextParameter::RoomUsedCapacity => {
                if capacities.max_spell_book > 0 {
                    capacities.used_spell_book.to_string()
                } else {
                    capacities.used.to_string()
                }
            }
            TextParameter::RoomMaxCapacity => {
                if capacities.max_spell_book > 0 {
                    capacities.max_spell_book.to_string()
                } else {
                    capacities.max.to_string()
                }
            }
            TextParameter::TreasuryGold => capacities.used_gold.to_string(),
            TextParameter::TreasuryMaxGold => capacities.max_gold.to_string(),
            TextParameter::LibraryResearcherCount => capacities.used_researcher.to_string(),
            TextParameter::LibraryMaxResearcherCount => capacities.max_researcher.to_string(),
            TextParameter::GuardRoomGuardCount
            | TextParameter::PrisonerCount
            | TextParameter::WorkshopUsedCapacity => capacities.used.to_string(),
            TextParameter::GuardRoomMaxGuardCount
            | TextParameter::MaxPrisonerCount
            | TextParameter::MaxSkeletonCount
            | TextParameter::GraveyardMaxVampireCount
            | TextParameter::WorkshopMaxCapacity => capacities.max.to_string(),
            // Open. / Closed.
            TextParameter::PrisonStatus => (if capacities.prison_open { 2454 } else { 2455 }).to_string(),
            // The pay-out lever can't be pulled yet, so the Casino is a generous one
            TextParameter::CasinoPayout => 2508.to_string(),
            // `GuardPostCounter`: посты охраны игрока (ловушки с флагом
            // `GUARD_POST`), как в Java.
            TextParameter::PatrolRouteCount => self.world.guard_post_count(self.owner_id).to_string(),
            TextParameter::DungeonHeartMana => keeper.map_or(0, |k| k.mana()).to_string(),
            TextParameter::DungeonHeartMaxMana => keeper.map_or(0, |k| k.max_mana()).to_string(),
            TextParameter::AttractedCreatureCount => {
                keeper.map_or(0, |k| k.attracted_creatures()).to_string()
            }
            TextParameter::PortalCreatureCapacity => {
                keeper.map_or(0, |k| k.portal_creature_capacity()).to_string()
            }
            other => unsupported_parameter_message(other, "RoomTextParser"),
        }
    }
}

/// `RoomTextParser.parseText` (разрушенное Сердце текста не имеет).
pub fn parse_room_text(text: &str, is_dungeon_heart: bool, destroyed: bool, replacer: &mut RoomText) -> String {
    if is_dungeon_heart && destroyed {
        return String::new();
    }
    parse_text(text, replacer)
}

/// `CreatureTextParser.getStatusText`: id текста активности по состоянию
/// (`WORK` отдаёт подсказку задачи отдельно).
pub fn creature_activity_text_id(ai_state: Option<AiState>) -> Option<u16> {
    Some(match ai_state? {
        AiState::Idle => 2599,
        AiState::Work => return None,
        AiState::Flee => 2658,
        AiState::MeleeAttack | AiState::CastSpell | AiState::Fight => 2651,
        AiState::Stunned => 2597,
        AiState::Follow => 2675,
        AiState::CallToArms => 2648,
        AiState::Sleeping => 2672,
        AiState::HeroRecuperating => 2667,
        AiState::Eating => 2630,
        // DEAD, UNCONSCIOUS/DRAGGED, IMPRISONED, TORTURED, RECUPERATING,
        // WANDER-блуждание и прочие состояния Java живут в порте полями
        // существа, а не отдельным AiState.
        _ => return None,
    })
}

/// `TaskType` оригинала в объёме `getTaskTooltip`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatureTaskKind {
    None,
    ClaimLair,
    CaptureEnemyCreature,
    CarryCreatureToJail,
    CarryCreatureToLair,
    CarryGoldToTreasury,
    CarryObjectToStorage,
    ClaimRoom,
    ClaimTile,
    ClaimWall,
    DigTile,
    FetchObject,
    FetchCorpse,
    CarryCorpseToGraveyard,
    GoToLocation,
    GoToSleep,
    KillPlayer,
    RepairWall,
    RescueCreature,
    Research,
    Manufacture,
    FetchTrapCrate,
    DeliverTrapCrate,
    FetchDoorCrate,
    DeliverDoorCrate,
    GoToEat,
    Train,
    Pray,
    Sulk,
    Leave,
    Rebel,
}

/// `CreatureTextParser.getTaskTooltip`: id текста по типу задачи.
/// `DIG_TILE` смотрит золото тайла (2605 жила / 2600 копание).
pub fn creature_task_text_id(task: CreatureTaskKind, tile_gold: i32) -> Option<u16> {
    Some(match task {
        CreatureTaskKind::ClaimLair => 2627,
        CreatureTaskKind::CaptureEnemyCreature => 2621,
        CreatureTaskKind::CarryCreatureToJail | CreatureTaskKind::CarryCreatureToLair => 2619,
        CreatureTaskKind::CarryGoldToTreasury => 2786,
        CreatureTaskKind::CarryObjectToStorage => 2609,
        CreatureTaskKind::ClaimRoom => 2602,
        CreatureTaskKind::ClaimTile => 2601,
        CreatureTaskKind::ClaimWall => 2603,
        CreatureTaskKind::DigTile => {
            if tile_gold > 0 {
                2605
            } else {
                2600
            }
        }
        CreatureTaskKind::FetchObject => 2608,
        CreatureTaskKind::FetchCorpse | CreatureTaskKind::CarryCorpseToGraveyard => 2618,
        CreatureTaskKind::GoToLocation => 2670,
        CreatureTaskKind::GoToSleep => 2671,
        CreatureTaskKind::KillPlayer => 2645,
        CreatureTaskKind::RepairWall => 2604,
        CreatureTaskKind::RescueCreature => 2617,
        CreatureTaskKind::Research => 2625,
        CreatureTaskKind::Manufacture => 2624,
        CreatureTaskKind::FetchTrapCrate => 2612,
        CreatureTaskKind::DeliverTrapCrate => 2613,
        CreatureTaskKind::FetchDoorCrate => 2615,
        CreatureTaskKind::DeliverDoorCrate => 2616,
        CreatureTaskKind::GoToEat => 2668,
        CreatureTaskKind::Train => 2633,
        CreatureTaskKind::Pray => 2632,
        CreatureTaskKind::Sulk => 2673,
        CreatureTaskKind::Leave => 2649,
        CreatureTaskKind::Rebel => 2599,
        CreatureTaskKind::None => return None,
    })
}

/// `CreatureViewControl.getTooltip`: свои существа, герои и нейтралы
/// имеют подсказку, чужие существа других хранителей — пустую строку.
/// Ещё не подключено к подсказке окна: парсер текста вызывается рендером
/// только когда наведение будет перенесено целиком (см. `docs/port-gap.md`).
#[allow(dead_code)]
pub fn creature_tooltip_text_id(owner_id: u8, player_id: u8) -> Option<u16> {
    if owner_id == player_id {
        Some(2841)
    } else if i16::from(owner_id) == GOOD_PLAYER_ID {
        Some(2412)
    } else if owner_id == NEUTRAL_PLAYER_ID {
        Some(2415)
    } else {
        None
    }
}

/// `ObjectViewControl.getTooltipKey`: id текста подсказки объекта
/// (`None` — своей подсказки нет, у кроватей и мебели).
#[allow(dead_code)] // См. [`creature_tooltip_text_id`].
pub fn object_tooltip_text_id(object_id: u8, gold_type: bool, tooltip_string_id: u16) -> Option<u16> {
    if gold_type {
        // Кучи золота: отдельная (1) и комнатная.
        return Some(if object_id == 1 { 2544 } else { 2543 });
    }
    // Text 0 is "Jelly", the objects that have it have no tooltip.
    (tooltip_string_id != 0).then_some(tooltip_string_id)
}

/// Результат `DoorViewControl`/`TrapViewControl.getTooltip`: id текста или
/// строка с параметром имени (`"%" + ENTITY_NAME.getId()`, id 68), которую
/// подставляет парсер двери/ловушки.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooltipText {
    Id(u16),
    EntityName,
}

/// `DoorViewControl.getTooltip`: чертёж (2512), чужая дверь (имя),
/// баррикада (2536) или обычная дверь (2532).
#[allow(dead_code)] // См. [`creature_tooltip_text_id`].
pub fn door_tooltip_text(blueprint: bool, is_owner: bool, is_barricade: bool) -> TooltipText {
    TooltipText::Id(if blueprint {
        2512
    } else if !is_owner {
        // `%68`: имя сущности подставляет `DoorTextParser`.
        return TooltipText::EntityName;
    } else if is_barricade {
        2536
    } else {
        2532
    })
}

/// `TrapViewControl.getTooltip`: чертёж (2512), чужая ловушка (имя), пост
/// охраны (2538) или обычная ловушка (2527).
#[allow(dead_code)] // См. [`creature_tooltip_text_id`].
pub fn trap_tooltip_text(blueprint: bool, is_owner: bool, is_guard_post: bool) -> TooltipText {
    TooltipText::Id(if blueprint {
        2512
    } else if !is_owner {
        return TooltipText::EntityName;
    } else if is_guard_post {
        2538
    } else {
        2527
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::terrain::terrain_flag;

    fn terrain(id: u8, tooltip: u16) -> Terrain {
        Terrain {
            terrain_id: id,
            tooltip_string_id: tooltip,
            ..Terrain::default()
        }
    }

    #[test]
    fn map_tile_tooltip_follows_dk2_overrides() {
        assert_eq!(map_tile_tooltip_text_id(&terrain(DIRT_PATH, 7), 1, 1), 2797);
        assert_eq!(map_tile_tooltip_text_id(&terrain(CLAIMED_PATH, 7), 1, 1), 2798);
        assert_eq!(map_tile_tooltip_text_id(&terrain(CLAIMED_PATH, 7), 2, 1), 2487);
        assert_eq!(map_tile_tooltip_text_id(&terrain(REINFORCED_WALL, 7), 1, 1), 7);
        assert_eq!(map_tile_tooltip_text_id(&terrain(REINFORCED_WALL, 7), 2, 1), 2481);
        assert_eq!(map_tile_tooltip_text_id(&terrain(EDGE_OF_MAP, 7), 1, 1), 348);
        assert_eq!(map_tile_tooltip_text_id(&terrain(CLAIMED_MANA_VAULT, 7), 1, 1), 2799);
        assert_eq!(map_tile_tooltip_text_id(&terrain(CLAIMED_MANA_VAULT, 7), 2, 1), 2501);
        assert_eq!(map_tile_tooltip_text_id(&terrain(FOG_OF_WAR, 7), 1, 1), 2473);
        assert_eq!(map_tile_tooltip_text_id(&terrain(CLAIM_SCAN, 7), 1, 1), 2473);
        assert_eq!(map_tile_tooltip_text_id(&terrain(5, 123), 1, 1), 123);
        let _ = terrain_flag::SOLID;
    }

    #[test]
    fn map_tile_text_substitutes_parameters() {
        assert_eq!(
            parse_map_tile_text("hp %37 mana %66 gold %67", 80, 4, 250),
            "hp 80 mana 4 gold 250"
        );
        // Неизвестный параметр остаётся как был.
        assert_eq!(parse_map_tile_text("%99", 0, 0, 0), "%99");
    }

    #[test]
    fn creature_activity_and_task_texts() {
        assert_eq!(creature_activity_text_id(Some(AiState::Idle)), Some(2599));
        assert_eq!(creature_activity_text_id(Some(AiState::Work)), None);
        assert_eq!(creature_activity_text_id(Some(AiState::Fight)), Some(2651));
        assert_eq!(creature_activity_text_id(None), None);
        assert_eq!(creature_task_text_id(CreatureTaskKind::DigTile, 10), Some(2605));
        assert_eq!(creature_task_text_id(CreatureTaskKind::DigTile, 0), Some(2600));
        assert_eq!(creature_task_text_id(CreatureTaskKind::None, 0), None);
    }
}
