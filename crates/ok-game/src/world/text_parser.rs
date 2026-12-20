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
    /// Локализация id строки бандла `Text.str` (параметры, чьё значение в
    /// Java — сама строка бандла). Без неё остаётся числовой id.
    pub localize: Option<&'a dyn Fn(u16) -> String>,
}

impl RoomText<'_> {
    /// Строка бандла по id, если локализатор передан.
    fn localized(&self, id: u16) -> String {
        match self.localize {
            Some(localize) => localize(id),
            None => id.to_string(),
        }
    }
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
            TextParameter::PrisonStatus => self.localized(if capacities.prison_open { 2454 } else { 2455 }),
            // The pay-out lever can't be pulled yet, so the Casino is a generous one
            TextParameter::CasinoPayout => self.localized(2508),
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

/// Подсказка задачи для `WORK` (`TaskComponent` + `getTaskTooltip`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskTooltip {
    /// `TaskComponent` нет: Java проваливается из `WORK` в `WANDER`.
    None,
    /// Задача есть, но её тип в `getTaskTooltip` отдаёт пустую строку.
    NoText,
    /// Id текста задачи.
    Text(u16),
}

/// `CreatureTextParser.getStatusText`: id текста активности по состоянию
/// (`WORK` отдаёт подсказку задачи отдельно).
///
/// Часть состояний Java в порте живёт полями существа, а не `AiState`:
/// у них отдельные входы — [`creature_activity_text_id_for_fields`].
pub fn creature_activity_text_id(ai_state: Option<AiState>) -> Option<u16> {
    Some(match ai_state? {
        AiState::Idle => 2599,
        AiState::Wander => 2628,
        AiState::Work => return None,
        AiState::Flee => 2658,
        AiState::MeleeAttack | AiState::CastSpell | AiState::Fight => 2651,
        AiState::Stunned => 2597,
        AiState::Follow => 2675,
        AiState::CallToArms => 2648,
        AiState::Sleeping => 2672,
        AiState::HeroRecuperating => 2667,
        AiState::Eating => 2630,
        _ => return None,
    })
}

/// `getStatusText` для состояний, которые в порте не отдельный `AiState`:
/// мёртв (2598), без сознания/тащат (2655), пленник (2674), жертва пыток
/// (2635), отдыхает (2667), блуждает (2628).
///
/// `task_text` — подсказка текущей задачи для `WORK` (её считает
/// [`creature_task_text_id`] по задаче существа). Как и в Java, `WORK`
/// без задачи проваливается в ветку `WANDER` и даёт 2628.
///
/// Порядок как в Java-`switch`: состояние автомата важнее флагов, но
/// названные состояния там и есть флаги (`DRAGGED`/`UNCONSCIOUS` идут по
/// `CreatureFall`/здоровью, `IMPRISONED`/`TORTURED` — компонентам).
#[allow(clippy::too_many_arguments)] // Порт одного switch с флагами компонентов.
pub fn creature_activity_text_id_for_fields(
    ai_state: Option<AiState>,
    task_text: TaskTooltip,
    dead: bool,
    unconscious: bool,
    dragged: bool,
    imprisoned: bool,
    tortured: bool,
    recuperating: bool,
    wandering: bool,
) -> Option<u16> {
    // Состояния `CreatureState`, которых в порте нет отдельным `AiState`:
    // смерть, нокаут/переноска, плен, пытки.
    if dead {
        return Some(2598);
    }
    if dragged || unconscious {
        return Some(2655);
    }
    if imprisoned {
        return Some(2674);
    }
    if tortured {
        return Some(2635);
    }
    match ai_state {
        Some(AiState::Work) => {
            // `case WORK`: подсказка задачи, иначе fallthrough в WANDER.
            return match task_text {
                TaskTooltip::Text(id) => Some(id),
                // `getTaskTooltip` вернул пустую строку.
                TaskTooltip::NoText => None,
                TaskTooltip::None => Some(2628),
            };
        }
        Some(state) => {
            if let Some(id) = creature_activity_text_id(Some(state)) {
                return Some(id);
            }
        }
        None => {}
    }
    if wandering {
        return Some(2628);
    }
    if recuperating {
        return Some(2667);
    }
    None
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

/// `RoomIconTextParser`: параметры подсказки иконки комнаты.
pub struct RoomIconText<'a> {
    pub room: &'a ok_assets::kwd::catalog::Room,
}

impl RoomIconText<'_> {
    /// Замена параметра без `&mut` (для заменителя окна).
    pub fn replacement(&self, parameter: TextParameter) -> String {
        let mut clone = RoomIconText { room: self.room };
        clone.get_replacement(parameter)
    }
}

impl TextReplacer for RoomIconText<'_> {
    fn get_replacement(&mut self, parameter: TextParameter) -> String {
        match parameter {
            TextParameter::Name => self.room.name_string_id.to_string(),
            TextParameter::Cost | TextParameter::RoomCost => self.room.cost.to_string(),
            TextParameter::RoomSizeHint => {
                // Размер подсказки: 1x1, 3x3 и 5x5 имеют свои тексты.
                match (
                    self.room.recommended_size_x,
                    self.room.recommended_size_y,
                ) {
                    (1, 1) => "2199".to_string(),
                    (3, 3) => "2200".to_string(),
                    (5, 5) => "2201".to_string(),
                    (x, y) => format!("No size hint for {x} x {y}"),
                }
            }
            other => unsupported_parameter_message(other, "RoomIconTextParser"),
        }
    }
}

/// `SpellIconTextParser`: имя, цена маны и уровень заклинания.
pub struct SpellIconText<'a> {
    pub spell: &'a ok_assets::kwd::catalog2::KeeperSpell,
    /// `manaCost` заклинания в текущем состоянии игры (у Create Imp зависит
    /// от числа бесов).
    pub mana_cost: i32,
    pub upgraded: bool,
}

impl TextReplacer for SpellIconText<'_> {
    fn get_replacement(&mut self, parameter: TextParameter) -> String {
        match parameter {
            TextParameter::Name => self.spell.name_string_id.to_string(),
            TextParameter::Cost => self.mana_cost.to_string(),
            TextParameter::SpellLevel => (if self.upgraded { "2" } else { "1" }).to_string(),
            other => unsupported_parameter_message(other, "SpellIconTextParser"),
        }
    }
}

/// `TrapIconTextParser`: имя, цена, мана.
pub struct TrapIconText<'a> {
    pub trap: &'a ok_assets::kwd::catalog2::Trap,
}

impl TextReplacer for TrapIconText<'_> {
    fn get_replacement(&mut self, parameter: TextParameter) -> String {
        match parameter {
            TextParameter::Name => self.trap.name_string_id.to_string(),
            TextParameter::Cost | TextParameter::TrapOrDoorCost => {
                self.trap.gold_cost.to_string()
            }
            TextParameter::ManaUsage => self.trap.mana_usage.to_string(),
            TextParameter::ManaCostToFire => self.trap.mana_cost_to_fire.to_string(),
            other => unsupported_parameter_message(other, "TrapIconTextParser"),
        }
    }
}

/// `DoorIconTextParser`: имя и цена двери, мана её ловушки-«тrap type».
pub struct DoorIconText<'a> {
    pub door: &'a ok_assets::kwd::catalog2::Door,
    pub trap: Option<&'a ok_assets::kwd::catalog2::Trap>,
}

impl TextReplacer for DoorIconText<'_> {
    fn get_replacement(&mut self, parameter: TextParameter) -> String {
        match parameter {
            TextParameter::Name => self.door.name_string_id.to_string(),
            TextParameter::Cost => self.door.gold_cost.to_string(),
            TextParameter::ManaUsage => {
                self.trap.map_or(0, |trap| trap.mana_usage).to_string()
            }
            TextParameter::ManaCostToFire => {
                self.trap.map_or(0, |trap| trap.mana_cost_to_fire).to_string()
            }
            other => unsupported_parameter_message(other, "DoorIconTextParser"),
        }
    }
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

    /// `WORK` без задачи проваливается в `WANDER` (2628), мёртвый и
    /// без сознания имеют свои тексты раньше состояния.
    #[test]
    fn creature_activity_for_fields() {
        let none = TaskTooltip::None;
        let idle = creature_activity_text_id_for_fields(
            Some(AiState::Idle), none, false, false, false, false, false, false, false,
        );
        assert_eq!(idle, Some(2599));
        let work = creature_activity_text_id_for_fields(
            Some(AiState::Work), none, false, false, false, false, false, false, false,
        );
        assert_eq!(work, Some(2628));
        let work_task = creature_activity_text_id_for_fields(
            Some(AiState::Work), TaskTooltip::Text(2625), false, false, false, false, false,
            false, false,
        );
        assert_eq!(work_task, Some(2625));
        // Задача без текста: пусто, без провала в WANDER.
        let work_no_text = creature_activity_text_id_for_fields(
            Some(AiState::Work), TaskTooltip::NoText, false, false, false, false, false,
            false, false,
        );
        assert_eq!(work_no_text, None);
        let dead = creature_activity_text_id_for_fields(
            Some(AiState::Idle), none, true, false, false, false, false, false, false,
        );
        assert_eq!(dead, Some(2598));
        let knocked_out = creature_activity_text_id_for_fields(
            None, none, false, true, false, false, false, false, false,
        );
        assert_eq!(knocked_out, Some(2655));
        let wandering = creature_activity_text_id_for_fields(
            None, none, false, false, false, false, false, false, true,
        );
        assert_eq!(wandering, Some(2628));
        let recuperating = creature_activity_text_id_for_fields(
            None, none, false, false, false, false, false, true, false,
        );
        assert_eq!(recuperating, Some(2667));
    }

    /// Владелец комнаты получает статусный текст DK II, Сердце и Портал
    /// перекрывают его своими, чужая комната — 2471.
    #[test]
    fn room_status_texts() {
        let status = crate::world::room_status_text_id;
        assert_eq!(status(1), Some(2581));
        assert_eq!(status(15), Some(2781));
        assert_eq!(status(2), None);
    }

    /// Параметры иконок вкладок: имя/цена/размер комнаты, мана и уровень
    /// заклинания, мана двери из её ловушки.
    #[test]
    fn icon_text_parsers() {
        let mut room_text = RoomIconText {
            room: &ok_assets::kwd::catalog::Room {
                name_string_id: 12,
                cost: 34,
                recommended_size_x: 3,
                recommended_size_y: 3,
                ..ok_assets::kwd::catalog::Room::default()
            },
        };
        assert_eq!(room_text.replacement(TextParameter::Name), "12");
        assert_eq!(room_text.replacement(TextParameter::Cost), "34");
        assert_eq!(room_text.replacement(TextParameter::RoomSizeHint), "2200");
        assert_eq!(
            room_text.get_replacement(TextParameter::RoomSizeHint),
            "2200"
        );

        let mut spell_text = SpellIconText {
            spell: &ok_assets::kwd::catalog2::KeeperSpell {
                name_string_id: 56,
                ..ok_assets::kwd::catalog2::KeeperSpell::default()
            },
            mana_cost: 789,
            upgraded: true,
        };
        assert_eq!(spell_text.get_replacement(TextParameter::Name), "56");
        assert_eq!(spell_text.get_replacement(TextParameter::Cost), "789");
        assert_eq!(spell_text.get_replacement(TextParameter::SpellLevel), "2");

        let trap = ok_assets::kwd::catalog2::Trap {
            name_string_id: 90,
            gold_cost: 100,
            mana_usage: 5,
            mana_cost_to_fire: 7,
            ..ok_assets::kwd::catalog2::Trap::default()
        };
        let mut trap_text = TrapIconText { trap: &trap };
        assert_eq!(trap_text.get_replacement(TextParameter::Cost), "100");
        assert_eq!(trap_text.get_replacement(TextParameter::ManaUsage), "5");
        let door = ok_assets::kwd::catalog2::Door {
            name_string_id: 91,
            gold_cost: 200,
            ..ok_assets::kwd::catalog2::Door::default()
        };
        let mut door_text = DoorIconText {
            door: &door,
            trap: Some(&trap),
        };
        assert_eq!(door_text.get_replacement(TextParameter::Name), "91");
        assert_eq!(door_text.get_replacement(TextParameter::Cost), "200");
        assert_eq!(door_text.get_replacement(TextParameter::ManaUsage), "5");
        assert_eq!(door_text.get_replacement(TextParameter::ManaCostToFire), "7");
    }

    #[test]
    fn tooltip_text_ids() {
        // Локальный хранитель KEEPER1 (3), герои (1), нейтралы (2).
        assert_eq!(creature_tooltip_text_id(3, 3), Some(2841));
        assert_eq!(creature_tooltip_text_id(1, 3), Some(2412));
        assert_eq!(creature_tooltip_text_id(2, 3), Some(2415));
        assert_eq!(creature_tooltip_text_id(4, 3), None);
        assert_eq!(object_tooltip_text_id(1, true, 0), Some(2544));
        assert_eq!(object_tooltip_text_id(9, true, 0), Some(2543));
        assert_eq!(object_tooltip_text_id(9, false, 0), None);
        assert_eq!(object_tooltip_text_id(9, false, 77), Some(77));
        assert_eq!(door_tooltip_text(true, true, false), TooltipText::Id(2512));
        assert_eq!(door_tooltip_text(false, false, false), TooltipText::EntityName);
        assert_eq!(door_tooltip_text(false, true, true), TooltipText::Id(2536));
        assert_eq!(door_tooltip_text(false, true, false), TooltipText::Id(2532));
        assert_eq!(trap_tooltip_text(true, true, false), TooltipText::Id(2512));
        assert_eq!(trap_tooltip_text(false, false, false), TooltipText::EntityName);
        assert_eq!(trap_tooltip_text(false, true, true), TooltipText::Id(2538));
        assert_eq!(trap_tooltip_text(false, true, false), TooltipText::Id(2527));
    }
}
