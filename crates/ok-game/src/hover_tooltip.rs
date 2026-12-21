//! Подсказка под курсором (`PlayerInteractionState.isInteractable`,
//! `getTileTooltip`, `getRoomTooltip` и `getTooltip` контролов вида).
//!
//! Java держит `interactiveControl` (существо/объект/дверь/ловушка под лучом)
//! и в каждом кадре пишет текст в `Label tooltip` верхней панели HUD:
//! - у контрола своя подсказка (`getTooltip(playerId)`), у кроватей и мебели
//!   её нет (`null`) и берётся подсказка тайла под ним;
//! - без контрола (курсор на карте) — подсказка тайла под указателем;
//! - подсказка тайла: туман (348), комната (`getRoomTooltip`) или террейн
//!   (`MapTileTextParser`).
//!
//! Строки берутся из бандла `Interface/Texts/Text.str` (`Utils.
//! getMainTextResourceBundle`), параметры `%N` подставляют парсеры из
//! `crate::world::text_parser`.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use std::{collections::HashMap, sync::Arc};

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;
use crate::text_parameters::{
    parse_text, unsupported_parameter_message, TextParameter, TextReplacer,
};
use crate::world::{
    creature_activity_text_id_for_fields, creature_tooltip_text_id, door_tooltip_text,
    map_tile_tooltip_text_id, object_tooltip_text_id, parse_map_tile_text, parse_room_text,
    room_status_text_id, trap_tooltip_text, RoomCapacities, RoomText, TooltipText, World,
};

/// Заменитель параметров подсказки: поддерживаемые значения по параметру,
/// остальные дают сообщение `TextUtils.getUnsupportedParameterMessage`
/// (как парсеры Java для неподхваченных параметров).
pub struct TooltipReplacer<'a> {
    parser: &'a str,
    values: Vec<(TextParameter, String)>,
}

impl<'a> TooltipReplacer<'a> {
    pub fn new(parser: &'a str) -> Self {
        TooltipReplacer {
            parser,
            values: Vec::new(),
        }
    }

    pub fn with(mut self, parameter: TextParameter, value: impl Into<String>) -> Self {
        self.values.push((parameter, value.into()));
        self
    }

    /// Запустить `parse_text` с накопленными значениями.
    pub fn parse(&mut self, text: &str) -> String {
        parse_text(text, self)
    }
}

impl TextReplacer for TooltipReplacer<'_> {
    fn get_replacement(&mut self, parameter: TextParameter) -> String {
        if let Some((_, value)) = self.values.iter().find(|(p, _)| *p == parameter) {
            return value.clone();
        }
        unsupported_parameter_message(parameter, self.parser)
    }
}

/// `KwdFile.ROOM_DUNGEON_HEART_ID`/`ROOM_PORTAL_ID`.
const ROOM_DUNGEON_HEART_ID: u8 = 5;
const ROOM_PORTAL_ID: u8 = 3;

/// Текст основного бандла `Text.str` по id (`Utils.getMainTextResourceBundle`).
#[derive(Clone, Default)]
pub struct MainTexts {
    entries: Arc<HashMap<u32, String>>,
}

impl MainTexts {
    pub fn new(entries: HashMap<u32, String>) -> Self {
        Self { entries: Arc::new(entries) }
    }

    /// Загрузить `Data/Text/Default/Text.str` установки DK2.
    pub fn load(dk2_root: &std::path::Path) -> Self {
        let path = dk2_root.join("Data").join("Text").join("Default").join("Text.str");
        match ok_assets::str::StrFile::open(&path) {
            Ok(file) => Self::new(
                file.entries
                    .into_iter()
                    .filter_map(|(index, text)| u32::try_from(index).ok().map(|index| (index, text)))
                    .collect(),
            ),
            Err(error) => {
                log::warn!("подсказки: бандл {}: {error}", path.display());
                Self::new(HashMap::new())
            }
        }
    }

    /// `ResourceBundle.getString(key)`; `None` — строки нет.
    pub fn get(&self, id: u32) -> Option<&str> {
        self.entries.get(&id).map(String::as_str)
    }
}

/// Что под курсором: цель наведения и её подсказка.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hovered {
    Creature(crate::world::WorldCreatureId),
    Object(crate::world::WorldObjectId),
    StoredGold { room: u32, tile: (u16, u16) },
    Door(crate::world::WorldDoorId),
    Trap(usize),
}

impl Hovered {
    /// The same typed identity is used to preview a spell and to submit it.
    pub fn spell_entity(self) -> crate::world::SpellEntity {
        use crate::world::SpellEntity;
        match self {
            Self::Creature(id) => SpellEntity::Creature(id),
            Self::Object(id) => SpellEntity::Object(id),
            Self::Door(id) => SpellEntity::Door(id),
            Self::Trap(index) => SpellEntity::Trap(index),
            Self::StoredGold { room, tile } => SpellEntity::StoredGold { room, tile },
        }
    }
}

/// Подсказка контрола вида: `Some(text)`; `None` — своей подсказки нет, как
/// `getTooltip` двери/ловушки/объекта/существа в Java (`null`/"").
pub fn control_tooltip(
    world: &World,
    kwd: &KwdFile,
    texts: &MainTexts,
    hovered: Hovered,
    player_id: u8,
) -> Option<String> {
    if let Hovered::Trap(index) = hovered {
        if !world.traps().get(index)?.is_shown_to(player_id) {
            return None;
        }
    }
    match hovered {
        Hovered::Creature(id) => creature_tooltip(world, kwd, texts, id, player_id),
        Hovered::Object(id) => object_tooltip(world, kwd, texts, id),
        Hovered::StoredGold { room, tile } => world.stored_gold_at(room, tile).and_then(|gold| {
            let template = texts.get(2543)?;
            let mut replacer = TooltipReplacer::new("EntityTextParser")
                .with(TextParameter::EntityGold, gold.to_string());
            Some(parse_text(template, &mut replacer))
        }),
        Hovered::Door(id) => door_tooltip(world, kwd, texts, id, player_id),
        Hovered::Trap(index) => trap_tooltip(world, kwd, texts, index, player_id),
    }
    .or_else(|| {
        let point = match hovered {
            Hovered::Creature(id) => {
                let creature = world.creature(id)?;
                crate::movement::position_tile(creature.pose.position)?
            }
            Hovered::Object(id) => {
                let object = world.object(id)?;
                crate::movement::position_tile([object.position[0], object.position[2]])?
            }
            Hovered::StoredGold { tile, .. } => tile,
            Hovered::Door(id) => world.door(id)?.point,
            Hovered::Trap(index) => world.traps().get(index)?.point?,
        };
        // «No tooltip of its own (creature beds), show the one of the tile
        // it stands on».
        tile_tooltip(world, kwd, texts, point, player_id)
    })
}

/// `getTileTooltip`: подсказка тайла карты. Тексты — из основного бандла
/// `Text.str` (`Utils.getMainTextResourceBundle`).
pub fn tile_tooltip(
    world: &World,
    kwd: &KwdFile,
    texts: &MainTexts,
    point: (u16, u16),
    player_id: u8,
) -> Option<String> {
    let tile = world.tile(point.0, point.1)?;
    if !world.is_explored(point.0, point.1) {
        return texts.get(348).map(str::to_string);
    }
    let terrain = world.terrain(kwd, tile)?;
    if terrain.has_flag(terrain_flag::ROOM) {
        return room_tooltip(world, kwd, texts, tile, player_id);
    }
    let text_id = map_tile_tooltip_text_id(terrain, tile.owner_id, player_id);
    if text_id == 0 {
        return Some(String::new());
    }
    let template = texts.get(u32::from(text_id))?.to_string();
    Some(parse_map_tile_text(
        &template,
        tile_health_percent(tile),
        i32::from(tile.mana_gain),
        tile.gold,
    ))
}

/// `getRoomTooltip`: текст комнаты, на тайле которой стоит курсор.
fn room_tooltip(
    world: &World,
    kwd: &KwdFile,
    texts: &MainTexts,
    tile: &crate::world::TileState,
    player_id: u8,
) -> Option<String> {
    let room_index = tile.room_id?;
    let room = world.rooms.get(room_index as usize)?;
    // Владелец проверяется по тайлу, не по комнате (`getRoomTooltip`).
    if tile.owner_id != player_id {
        return texts.get(2471).map(str::to_string);
    }
    let definition = kwd.rooms.as_ref()?.get(&room.room_id)?;
    let mut bundle_key = room_status_text_id(definition.room_id)
        .unwrap_or(definition.tooltip_string_id);
    // `kwdFile.getDungeonHeart() == room` / `getPortal() == room` по id:
    // DK II игнорирует хранимые подсказки этих комнат.
    let is_dungeon_heart = room.room_id == ROOM_DUNGEON_HEART_ID;
    if is_dungeon_heart {
        bundle_key = 2579;
    } else if room.room_id == ROOM_PORTAL_ID {
        bundle_key = 2790;
    }
    let template = texts.get(u32::from(bundle_key))?.to_string();
    let localize = |id: u16| texts.get(u32::from(id)).unwrap_or_default().to_string();
    let mut replacer = RoomText {
        world,
        owner_id: tile.owner_id,
        capacities: room_capacities(world, kwd, room_index),
        localize: Some(&localize),
    };
    Some(parse_room_text(
        &template,
        is_dungeon_heart,
        room.destroyed,
        &mut replacer,
    ))
}

/// Вместимости комнаты для `RoomTextParser` (`IRoomInformation`).
fn room_capacities(world: &World, kwd: &KwdFile, room_index: u32) -> RoomCapacities {
    world.room_text_capacities(kwd, room_index)
}

/// `MapTileInformation.getHealthPercent`: `Math.round(health / maxHealth * 100)`.
fn tile_health_percent(tile: &crate::world::TileState) -> i32 {
    health_percent(crate::movement::Health {
        current: tile.health,
        maximum: tile.max_health,
    })
}

/// `CreatureViewControl.getTooltip`: имя существа, вид, активность, задача,
/// настроение, эффективность.
fn creature_tooltip(
    world: &World,
    kwd: &KwdFile,
    texts: &MainTexts,
    id: crate::world::WorldCreatureId,
    player_id: u8,
) -> Option<String> {
    let creature = world.creature(id)?;
    let def = kwd.creatures.as_ref()?.get(&creature.creature_id)?;
    // Чужие существа других хранителей: Java возвращает пустую строку, а не
    // null, поэтому подсказка тайла под ними НЕ показывается.
    let Some(text_id) = creature_tooltip_text_id(creature.owner_id, player_id) else {
        return Some(String::new());
    };
    let template = texts.get(u32::from(text_id))?.to_string();
    let activity = {
        // `TaskComponent` нужен только копанию: золото тайла цели.
        let dig_gold = creature
            .dig_work()
            .and_then(|work| world.tile(work.tile.0, work.tile.1))
            .map_or(0, |tile| tile.gold);
        let task_text = if world.gold_work_target(id).is_some() {
            crate::world::TaskTooltip::Text(2786) // Java CARRY_GOLD_TO_TREASURY.
        } else {
            creature.task_tooltip(dig_gold)
        };
        creature_activity_text_id_for_fields(
            creature.ai_state(),
            task_text,
            creature.condition == crate::world::CreatureCondition::Dead,
            creature.condition == crate::world::CreatureCondition::Unconscious,
            creature.hauled_by().is_some(),
            creature.is_imprisoned(),
            creature.is_tortured(),
            creature.is_recuperating(),
            // `WANDER`: в порте блуждание живёт внутри IDLE (идёт по маршруту).
            creature.ai_state() == Some(crate::world::AiState::Idle)
                && creature.navigation().is_some(),
        )
        .and_then(|id| texts.get(u32::from(id)))
        .unwrap_or("")
        .to_string()
    };
    let mood = creature
        .mood()
        .map(|mood| {
            let threshold =
                crate::world::CreatureMood::runtime_threshold(i32::from(def.attributes.unhappy_threshold));
            match mood.state(threshold) {
                0 => 1981,
                1 => 1983,
                _ => 1985,
            }
        })
        .and_then(|id| texts.get(id))
        .unwrap_or("")
        .to_string();
    let mut replacer = TooltipReplacer::new("CreatureTextParser")
        .with(TextParameter::CreatureInstanceName, creature.name())
        .with(
            TextParameter::CreatureName,
            texts.get(u32::from(def.name_string_id)).unwrap_or(""),
        )
        .with(TextParameter::CreatureActivity, activity)
        // `getStatusText` CREATURE_STATUS в Java — FIXME, пустая строка.
        .with(TextParameter::CreatureStatus, "")
        .with(TextParameter::CreatureMood, mood)
        .with(TextParameter::CreatureEfficiency, creature.efficiency.to_string());
    // `EntityTextParser` (родитель `CreatureTextParser`): здоровье и золото.
    if let Some(health) = creature.health {
        replacer = replacer.with(TextParameter::HealthPercentage, health_percent(health).to_string());
    }
    replacer = replacer.with(TextParameter::EntityGold, creature.gold.to_string());
    Some(parse_text(&template, &mut replacer))
}

/// `Math.round((float) health / maxHealth * 100)`.
fn health_percent(health: crate::movement::Health) -> i32 {
    if health.maximum <= 0 {
        return 0;
    }
    (health.current as f32 / health.maximum as f32 * 100.0).round() as i32
}

/// `ObjectViewControl.getTooltip` + `EntityTextParser`: id из
/// `getTooltipKey`, параметры здоровья и золота объекта.
fn object_tooltip(
    world: &World,
    kwd: &KwdFile,
    texts: &MainTexts,
    id: crate::world::WorldObjectId,
) -> Option<String> {
    let object = world.object(id)?;
    let definition = kwd.objects.as_ref().and_then(|objects| objects.get(&object.object_id));
    // `OBJECT_TYPE_GOLD`: куча золота (золото вне хранилища или в Сердце).
    let gold_type = object.loose_gold.is_some();
    let tooltip_string_id = definition.map_or(0, |def| def.tooltip_string_id);
    let text_id = object_tooltip_text_id(object.object_id, gold_type, tooltip_string_id)?;
    let template = texts.get(u32::from(text_id))?.to_string();
    let mut replacer = TooltipReplacer::new("EntityTextParser");
    if let Some(health) = object.health {
        replacer = replacer.with(TextParameter::HealthPercentage, health_percent(health).to_string());
    }
    if let Some(gold) = object.loose_gold {
        replacer = replacer.with(TextParameter::EntityGold, gold.to_string());
    }
    Some(parse_text(&template, &mut replacer))
}

/// `DoorViewControl.getTooltip` + `DoorTextParser`: имя двери (`%68`) или
/// id текста; `STATE` (2515/2516) тоже поддерживается.
fn door_tooltip(
    world: &World,
    kwd: &KwdFile,
    texts: &MainTexts,
    id: crate::world::WorldDoorId,
    player_id: u8,
) -> Option<String> {
    let door = world.door(id)?;
    let definition = kwd.doors.as_ref()?.get(&door.door_id)?;
    let is_owner = door.owner_id == player_id;
    let is_barricade = ok_assets::kwd::catalog2::door_flag::IS_BARRICADE & definition.flags != 0;
    let template = match door_tooltip_text(door.blueprint, is_owner, is_barricade) {
        TooltipText::Id(text_id) => texts.get(u32::from(text_id))?.to_string(),
        TooltipText::EntityName => {
            let id = TextParameter::EntityName.id();
            format!("%{id}")
        }
    };
    let mut replacer = TooltipReplacer::new("DoorTextParser")
        .with(
            TextParameter::EntityName,
            texts
                .get(u32::from(definition.name_string_id))
                .unwrap_or(&definition.name),
        )
        .with(
            TextParameter::State,
            texts.get(if door.locked { 2516 } else { 2515 }).unwrap_or(""),
        );
    if let Some(health) = door.health {
        replacer = replacer.with(TextParameter::HealthPercentage, health_percent(health).to_string());
    }
    Some(parse_text(&template, &mut replacer))
}

/// `TrapViewControl.getTooltip` + `TrapTextParser`: у геройских ловушек нет
/// строки имени (0 — «Jelly»), показывается имя из каталога.
fn trap_tooltip(
    world: &World,
    kwd: &KwdFile,
    texts: &MainTexts,
    index: usize,
    player_id: u8,
) -> Option<String> {
    let trap = world.traps().get(index)?;
    let definition = kwd.traps.as_ref()?.get(&trap.trap_id)?;
    let is_owner = trap.owner_id == player_id;
    let is_guard_post = ok_assets::kwd::catalog2::trap_flag::GUARD_POST & definition.flags != 0;
    let template = match trap_tooltip_text(trap.blueprint, is_owner, is_guard_post) {
        TooltipText::Id(text_id) => texts.get(u32::from(text_id))?.to_string(),
        TooltipText::EntityName => {
            let id = TextParameter::EntityName.id();
            format!("%{id}")
        }
    };
    // «The hero traps have no name text, text 0 is "Jelly"».
    let name = if definition.name_string_id == 0 {
        definition.name.as_str()
    } else {
        texts
            .get(u32::from(definition.name_string_id))
            .unwrap_or(&definition.name)
    };
    let mut replacer = TooltipReplacer::new("TrapTextParser")
        .with(TextParameter::EntityName, name)
        .with(TextParameter::ManaUsage, u32::from(definition.mana_usage).to_string())
        .with(TextParameter::ManaCostToFire, definition.mana_cost_to_fire.to_string())
        .with(
            TextParameter::State,
            texts
                .get(if ok_assets::kwd::catalog2::trap_flag::REVEAL_WHEN_FIRED & definition.flags != 0 {
                    2514
                } else {
                    2513
                })
                .unwrap_or(""),
        );
    if trap.max_health > 0 {
        replacer = replacer.with(
            TextParameter::HealthPercentage,
            health_percent(crate::movement::Health {
                current: trap.health,
                maximum: trap.max_health,
            })
            .to_string(),
        );
    }
    Some(parse_text(&template, &mut replacer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_texts_lookup() {
        let texts = MainTexts::new(HashMap::from([(348u32, "Неизвестно".to_string())]));
        assert_eq!(texts.get(348), Some("Неизвестно"));
        assert_eq!(texts.get(1), None);
    }
}
