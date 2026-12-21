//! Порт `KeeperAiSystem` (ядро) — OpenKeeper, GPL-3.0-or-later.
//!
//! Компьютерный хранитель играет теми же действиями, что и игрок:
//! отмечает тайлы, строит комнаты, копает золото, кастует заклинания.
//! Каждый такт — `speed` действий по задачам `PLAN → FIND_ROOM_SITE
//! → TAG_ROOM → BUILD_ROOM`, отдельно `GO_TO_GOLD → DIG_PATH →
//! TAG_GOLD`. Пути копаются по тайлам с обходом скалы по краю.
//!
//! Не перенесено отдельными кусками: `KeeperAiBattles` (ответ на
//! атаки, боевые заклинания, отступление), `KeeperAiInvasions`
//! (нападения), `KeeperAiCreatures` (настроения, рука, пленники),
//! `KeeperAiTraps` (ловушки и двери); журнал решений (`logDecisions`).
//! Просьбы `RoomWanted` от существ кладутся в очередь ИИ
//! (`publish_room_wanted`) и там же публикуются адресату игровым
//! событием `GameEventType::RoomWanted` — расширение порта
//! (наблюдаемость по аудиту): в Java это внутреннее событие шины
//! `EventBus` только для ИИ, варианта `GameEventType` для него нет.


use ok_assets::kwd::catalog::{room_flag, Ai, Room};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::position_tile;
use crate::navigation::{ground_walker_navigable, JavaRandom, PathFinder, Point, CARDINAL};
use crate::researchable::ResearchableType;

use super::pay::misc_value;
use super::tile_work;
use super::{GameEvent, GameEventType, ThingFlag, World, WorldObjectId};

/// `KeeperAiSystem.TASK_TIME_OUT_SECONDS` (тайм-аут задачи в тактах — ниже).
const TASK_TIME_OUT_SECONDS: i32 = 420;
/// `KeeperAiSystem.UNTAG_GOLD_SECONDS`.
const UNTAG_GOLD_SECONDS: i32 = 60;
/// `KeeperAiSystem.FAILED_TARGET_WAIT_SECONDS`.
const FAILED_TARGET_WAIT_SECONDS: i32 = 120;
/// `KeeperAiSystem.SMALLEST_ROOM_SIDE`.
const SMALLEST_ROOM_SIDE: i32 = 3;
/// `KeeperAiSystem.CREATE_IMP_DISTANCE_FROM_HEART`.
const CREATE_IMP_DISTANCE_FROM_HEART: i32 = 2;
/// `KeeperAiSystem.SPELL_SIGHT_OF_EVIL`.
const SPELL_SIGHT_OF_EVIL: i16 = 1;
/// `KeeperAiSystem.SPELL_CREATE_GOLD`.
const SPELL_CREATE_GOLD: i16 = 13;
/// `KeeperAiSystem.SIGHT_OF_EVIL_RANDOM_PERCENTAGE`.
const SIGHT_OF_EVIL_RANDOM_PERCENTAGE: u32 = 2;
/// `KeeperAiSystem.SIGHT_OF_EVIL_ENEMY_LAND_PERCENTAGE`.
const SIGHT_OF_EVIL_ENEMY_LAND_PERCENTAGE: u32 = 20;
/// `KeeperAiSystem.GOLD_TILES_TO_TAG`.
const GOLD_TILES_TO_TAG: usize = 49;
/// `KeeperAiSystem.WALL_TILES_TO_DIG`.
const WALL_TILES_TO_DIG: i32 = 24;
/// HEADINGS: N, E, S, W.
const HEADINGS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
#[allow(dead_code)] // Журнал решений Keeper AI ещё не перенесён.
const DIRECTIONS: [&str; 4] = ["north", "west", "south", "east"];
const LAST_ROOM: u8 = 26;
const ROOM_NOT_RESEARCHED: u8 = 229;
/// Комнаты, которые компьютерный игрок не строит (`ROOMS_NOT_BUILT`).
const ROOMS_NOT_BUILT: [u8; 6] = [3, 5, 8, 9, 17, 22];
/// Комнаты, для которых сообщает о нехватке места (`ROOMS_TO_GROW`).
const ROOMS_TO_GROW: [u8; 7] = [1, 2, 11, 14, 6, 7, 10];
/// Спецпредметы, которые берёт компьютерный игрок (`SPECIALS_USED`).
const SPECIALS_USED: [u8; 12] = [117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 128, 129];
/// Типы просьб комнат (`ObjectType` для `RoomWanted`).
pub(super) const WANTED_GOLD: u8 = 0;
pub(super) const WANTED_LAIR: u8 = 1;
pub(super) const WANTED_FOOD: u8 = 2;
pub(super) const WANTED_RESEARCHER: u8 = 3;
pub(super) const WANTED_TRAINEE: u8 = 4;
pub(super) const WANTED_MANUFACTURER: u8 = 5;
pub(super) const WANTED_PRISONER: u8 = 6;
pub(super) const WANTED_TORTUREE: u8 = 7;
pub(super) const WANTED_WORSHIPPER: u8 = 8;
pub(super) const WANTED_GAMBLER: u8 = 9;

/// Комната, которую просят существа, по типу хранилища (`ROOMS_WANTED`):
/// золото, логово, еда, исследователь, тренирующийся, производитель,
/// пленник, жертва пыток, молящийся, игрок, страж (`WANTED_GUARD` из
/// `guard.rs`; комната 9 — `ROOM_GUARD_ROOM` в Java).
const ROOMS_WANTED: [(u8, u8); 11] = [
    (0, 1),
    (1, 2),
    (2, 4),
    (3, 6),
    (4, 7),
    (5, 10),
    (6, 11),
    (7, 12),
    (8, 13),
    (9, 15),
    (10, 9),
];
/// Длительность просьбы комнаты в минутах игры (`ROOM_ASK_MINUTES`).
fn room_ask_minutes(room_id: u8) -> i32 {
    match room_id {
        1 => 224,
        2 | 4 => 96,
        11 | 14 => 320,
        _ => 160,
    }
}
/// Идеальный сосед комнаты (`IDEAL_NEIGHBOURS`).
fn ideal_neighbour(room_id: u8) -> Option<u8> {
    Some(match room_id {
        1 => 5,
        2 => 4,
        4 => 2,
        6 => 2,
        7 => 5,
        10 => 5,
        11 => 7,
        12 => 11,
        13 => 12,
        14 => 12,
        15 => 1,
        16 => 11,
        _ => return None,
    })
}

/// Задача компьютерного хранителя (`KeeperAi.Task`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeeperAiTask {
    Plan,
    FindRoomSite,
    TagRoom,
    BuildRoom,
    Finish,
    GoToGold,
    TagGold,
    DigPath,
}

/// Состояние компьютерного хранителя (`KeeperAi`).
#[derive(Debug, Clone)]
pub struct KeeperAiState {
    pub task: KeeperAiTask,
    pub next_task: KeeperAiTask,
    pub task_ticks: i32,
    pub untag_ticks: i32,
    /// Тайлы золота по меткам, новейший первый (49).
    pub gold_tags: [Option<Point>; GOLD_TILES_TO_TAG],
    pub room_id: u8,
    pub wanted_room_id: u8,
    pub room_wanted: bool,
    pub wanted_room_expand: bool,
    /// Очередь комнат по просьбам существ, 0 — конец (32).
    pub room_asks: [u8; 32],
    /// Тики до истечения просьбы по id комнаты (32).
    pub room_ask_ticks: [i32; 32],
    pub portals: i32,
    pub direction: usize,
    pub current: Option<Point>,
    pub target: Option<Point>,
    pub wall_following: bool,
    pub wall_on_left: bool,
    pub wall_heading: usize,
    pub wall_start: Option<Point>,
    pub wall_exit: Option<Point>,
    pub corner: Option<Point>,
    pub opposite_corner: Option<Point>,
    pub gold_tiles: usize,
    pub gold_attempt_target: Option<Point>,
    pub gold_attempt_work_at_start: i32,
    pub gold_attempt_looked: bool,
    pub gold_deposits: [Option<Point>; 4],
    pub call_to_arms: bool,
    pub call_to_arms_tile: Option<Point>,
    pub call_to_arms_ticks: i32,
    pub cannot_attack_ticks: i32,
    /// Атаки к ответу кольцом (3) — `KeeperAiBattles` следующим куском.
    pub attacks: i32,
    pub first_attack: i32,
    pub attack_needs: [i32; 3],
    pub attack_tiles: [Option<Point>; 3],
    pub attacker_id: u8,
    pub attack_look_ticks: i32,
    pub invasion_target_id: u8,
    pub rally_tile: Option<Point>,
    pub failed_targets: [Option<Point>; 4],
    pub failed_target_ticks: [i32; 4],
    pub room_sites_not_found: i32,
}

impl Default for KeeperAiState {
    fn default() -> Self {
        Self {
            task: KeeperAiTask::Plan,
            next_task: KeeperAiTask::Plan,
            task_ticks: 0,
            untag_ticks: 0,
            gold_tags: [None; GOLD_TILES_TO_TAG],
            room_id: 0,
            wanted_room_id: 0,
            room_wanted: false,
            wanted_room_expand: false,
            room_asks: [0; 32],
            room_ask_ticks: [0; 32],
            portals: 0,
            direction: 0,
            current: None,
            target: None,
            wall_following: false,
            wall_on_left: false,
            wall_heading: 0,
            wall_start: None,
            wall_exit: None,
            corner: None,
            opposite_corner: None,
            gold_tiles: 0,
            gold_attempt_target: None,
            gold_attempt_work_at_start: 0,
            gold_attempt_looked: false,
            gold_deposits: [None; 4],
            call_to_arms: false,
            call_to_arms_tile: None,
            call_to_arms_ticks: 0,
            cannot_attack_ticks: 0,
            attacks: 0,
            first_attack: 0,
            attack_needs: [0; 3],
            attack_tiles: [None; 3],
            attacker_id: 0,
            attack_look_ticks: 0,
            invasion_target_id: 0,
            rally_tile: None,
            failed_targets: [None; 4],
            failed_target_ticks: [0; 4],
            room_sites_not_found: 0,
        }
    }
}

/// Центр комнаты как тайл (`RoomInstance.center` даёт `(i32, i32)`).
/// Тайл комнаты для ИИ: `RoomInstance.getReferenceTile()` (не геометрический
/// центр — у Порталов, Сердца и ворот героев он другой).
fn centre_point(room: &super::RoomInstance) -> Option<Point> {
    room.reference_tile()
}

fn point_distance_sq(a: Point, b: Point) -> i32 {
    let dx = i32::from(a.0) - i32::from(b.0);
    let dy = i32::from(a.1) - i32::from(b.1);
    dx * dx + dy * dy
}

fn heading(from: Point, to: Point) -> usize {
    if (i32::from(to.1) - i32::from(from.1)).abs() < (i32::from(to.0) - i32::from(from.0)).abs() {
        if to.0 < from.0 { 3 } else { 1 }
    } else if to.1 < from.1 {
        0
    } else {
        2
    }
}

fn move_point(p: Point, heading: usize) -> (i32, i32) {
    let (dx, dy) = HEADINGS[heading];
    (i32::from(p.0) + dx, i32::from(p.1) + dy)
}

/// Пресеты компьютерных типов (`AiPresets.create` + `getTypeOnMap`).
#[allow(clippy::field_reassign_with_default)] // Поля заполняются по порядку AiPresets.create.
pub(super) fn ai_preset(kwd: &KwdFile, type_raw: u8, map_name: &str) -> Ai {
    let (becomes, types): (u8, &[u8]) = match map_name {
        "Spiral" | "Pass" => (1, &[0, 3, 4]),
        "Caverns" => (2, &[0, 1, 3, 4, 6, 7]),
        "Clover" => (2, &[0, 1, 3, 6, 7]),
        "Olympia" => (0, &[2]),
        "OnSlaught" => (0, &[6, 3, 8, 7, 2, 4, 5]),
        "Siege" => (0, &[5, 7, 8]),
        "Frosty's Castle" => (0, &[4, 6, 8]),
        "Frosty's Lair" => (0, &[0, 5]),
        "Frosty's Realm" => (0, &[6]),
        "Furnace" => (0, &[6]),
        "No Mans Land" => (0, &[4, 6]),
        _ => (type_raw, &[]),
    };
    let becomes = if types.contains(&type_raw) { becomes } else { type_raw };
    let i = (becomes as usize).min(8);
    let at = |table: &[i32; 9]| table[i] as u8;
    let at16 = |table: &[i32; 9]| table[i] as u16;
    let _ = types;
    let mut ai = Ai::default();
    ai.ai_type = ok_assets::kwd::catalog::AiType::from_raw(becomes);
    ai.min_time_before_placing_researched_room = at(&[0, 15, 30, 0, 15, 30, 0, 15, 30]);
    ai.build_bigger_lair_after_claiming_portal = [1, 0, 0, 0, 0, 0, 0, 0, 0][i] == 1;
    ai.default_size = at(&[25, 16, 9, 25, 16, 12, 25, 16, 12]);
    ai.tiles_left_between_rooms = at(&[2, 1, 0, 1, 1, 1, 1, 1, 1]);
    ai.distance_between_rooms_that_should_be_close = at(&[0, 0, 1, 0, 0, 1, 0, 1, 1]);
    ai.corridor_style = at(&[1, 0, 0, 1, 0, 2, 2, 2, 0]);
    ai.when_more_space_in_room_required = at(&[0, 0, 1, 0, 0, 1, 0, 0, 1]);
    ai.dig_to_neutral_rooms_within_tiles_of_heart = at(&[25, 20, 40, 25, 20, 15, 15, 14, 13]);
    ai.dig_to_neutral_rooms_within_tiles_of_claimed_area = at(&[4, 3, 5, 3, 3, 3, 2, 2, 1]);
    // Порядок строительства: первые 15 комнат по id, которые можно
    // строить или которые порталы.
    let mut order: Vec<u8> = Vec::new();
    if let Some(rooms) = &kwd.rooms {
        let mut by_id: Vec<&Room> = rooms.values().collect();
        by_id.sort_by_key(|room| room.room_id);
        for room in by_id {
            if order.len() < 15
                && (room.has_flag(room_flag::BUILDABLE) || room.room_id == 3 || room.room_id == 25)
            {
                order.push(room.room_id);
            }
        }
    }
    ai.build_order = {
        let mut out = [0u8; 15];
        for (index, room_id) in order.iter().enumerate() {
            out[index] = *room_id;
        }
        out
    };
    ai.trap_use_style = 2;
    ai.door_trap_preference = 2;
    ai.door_usage = at(&[0, 0, 1, 0, 0, 1, 0, 2, 1]);
    ai.boulder_traps_on_long_corridors = [1, 1, 0, 1, 1, 0, 1, 1, 0][i] == 1;
    ai.boulder_traps_on_route_to_breach_points = [1, 1, 0, 1, 0, 0, 1, 1, 0][i] == 1;
    ai.chance_of_looking_to_use_traps_and_doors = at(&[99, 70, 30, 99, 50, 25, 99, 50, 25]);
    ai.attack_when_number_of_creatures_is_at_least = at(&[15, 10, 5, 15, 15, 15, 4, 4, 4]);
    let max_level = misc_value(kwd, MiscType::CombatPitMaxExperienceLevel).max(0.0) as u8;
    ai.min_level_for_creatures =
        at(&[8, 5, 0, 8, 5, 2, 0, 0, 0]).min(max_level);
    let require = [1, 1, 0, 1, 1, 1, 1, 1, 1][i] == 1;
    ai.require_min_level_for_creatures = require;
    ai.require_total_threat_greater_than_the_enemy = require;
    ai.total_threat_greater_than_the_enemy = at(&[20, 125, 0, 100, 100, 100, 200, 200, 200]);
    ai.first_attempt_to_breach_room = at(&[2, 0, 3, 2, 1, 3, 2, 1, 3]);
    ai.first_dig_to_enemy_point = at(&[3, 3, 2, 0, 1, 2, 0, 3, 2]);
    ai.breach_at_points_simultaneously = at(&[2, 1, 1, 2, 1, 1, 1, 1, 1]);
    ai.use_percentage_of_total_creatures_in_first_fight_after_breach =
        at(&[50, 75, 100, 50, 40, 30, 40, 20, 10]);
    ai.only_attack_attackers = [0, 0, 0, 0, 0, 1, 1, 1, 1][i] == 1;
    ai.never_attack = [0, 0, 0, 0, 0, 0, 0, 1, 1][i] == 1;
    ai.threat_value_of_dropped_creatures_is_percentage_of_enemy_threat_value =
        at(&[125, 100, 50, 125, 110, 90, 150, 150, 150]);
    ai.spell_style = at(&[2, 2, 0, 2, 2, 2, 2, 2, 2]);
    ai.place_call_to_arms_where_threat_value_is_greater_than =
        at16(&[2000, 1500, 1000, 2150, 2000, 2500, 2000, 2500, 3500]);
    ai.attempt_to_imprison_percentage_of_enemy_creatures = at(&[5, 5, 0, 15, 8, 25, 15, 20, 25]);
    ai.pull_creatures_from_fight_if_outnumbered_and_unable_to_drop_reinforcements =
        [1, 1, 0, 1, 1, 0, 1, 1, 1][i] == 1;
    ai.if_creature_health_is_percentage_and_not_in_own_room_move_to_lair_or_temple =
        at(&[10, 10, 10, 20, 20, 20, 30, 30, 30]);
    ai.remove_call_to_arms_after_seconds = 240;
    ai.remove_call_to_arms_if_less_than_enemy_creatures = at(&[1, 1, 1, 2, 2, 2, 5, 5, 5]);
    ai.remove_call_to_arms_if_less_than_enemy_creatures_within_tiles = 5;
    ai.remove_call_to_arms_if_total_creatures_less_than = at(&[10, 5, 1, 10, 10, 10, 4, 4, 4]);
    ai.wait_seconds_after_previous_attack_before_attacking_again = 90;
    ai.try_to_make_unhappy_ones_happy = [1, 0, 0, 1, 0, 0, 1, 0, 0][i] == 1;
    ai.try_to_make_angry_ones_happy = [1, 1, 0, 1, 1, 0, 1, 1, 0][i] == 1;
    ai.dispose_of_angry_creatures = [0, 0, 1, 0, 0, 1, 0, 0, 1][i] == 1;
    ai.disposal_method = at(&[1, 1, 0, 1, 1, 0, 1, 1, 0]);
    ai.dispose_of_rubbish_creatures_if_better_ones_come_along = [1, 0, 0, 1, 0, 0, 1, 0, 0][i] == 1;
    ai.maximum_number_of_imps = at(&[20, 15, 10, 15, 10, 5, 12, 8, 4]);
    ai.use_sight_of_evil = at(&[2, 1, 2, 2, 1, 2, 2, 1, 1]);
    ai.use_spells_in_battle = 2;
    ai.use_lightning_if_enemy_is_in_water = [1, 0, 0, 1, 0, 0, 1, 0, 0][i] == 1;
    ai.spells_power_preference = 2;
    ai.use_call_to_arms = at(&[1, 1, 2, 0, 0, 2, 0, 1, 2]);
    ai.likelyhood_to_moving_creatures_to_library_for_researching =
        at(&[0, 1, 2, 0, 1, 2, 0, 1, 2]);
    ai.mine_gold_until_gold_held_is_greater_than = at16(&[9000, 6000, 6000, 9000, 6000, 6000, 9000, 6000, 6000]);
    ai.explore_up_to_tiles_to_find_specials = at(&[10, 8, 15, 8, 5, 2, 5, 4, 3]);
    ai.chance_of_finding_specials_when_exploring = at(&[90, 50, 20, 90, 50, 20, 90, 50, 20]);
    ai.imps_to_tiles_ratio = at(&[15, 25, 35, 15, 20, 25, 15, 15, 15]);
    ai.fate_of_imprisoned_creatures = at(&[0, 2, 1, 0, 2, 1, 0, 3, 1]);
    ai.starting_mana = 100;
    ai.speed = 1;
    ai.openness = at(&[50, 50, 50, 20, 20, 20, 15, 15, 15]);
    ai.mana_value = 100;
    ai.gold_value = 100;
    ai.build_area_end_x = (kwd.map.as_ref().map_or(0, |map| map.width) as u16).saturating_sub(1);
    ai.build_area_end_y = (kwd.map.as_ref().map_or(0, |map| map.height) as u16).saturating_sub(1);
    ai
}

impl World {
    /// Публикация `RoomWanted`: просьба кладётся в очередь хранителя для
    /// ИИ и дополнительно публикуется игровым событием этому хранителю.
    ///
    /// В Java `RoomWanted` — не `GameEventType`, а внутреннее событие шины
    /// `ServerEvents.ROOM_WANTED` (`EventBus`), которое слушает только
    /// `KeeperAiSystem`; игроку такого события там нет. Публикация
    /// `GameEventType::RoomWanted` адресату — расширение порта
    /// (наблюдаемость, по аудиту), а не поведение Java. Субъект прост:
    /// тип комнаты из `ROOMS_WANTED` по виду просьбы, 0 — вид не картируется.
    pub(super) fn publish_room_wanted(&mut self, player_id: u8, kind: u8) {
        self.room_wanted.entry(player_id).or_default().push(kind);
        let room_id = ROOMS_WANTED
            .iter()
            .find(|&&(wanted_kind, _)| wanted_kind == kind)
            .map_or(0, |&(_, room_id)| room_id);
        let mut event = GameEvent::new(GameEventType::RoomWanted).to_player(player_id);
        event.subject_kind = Some(ThingFlag::Room);
        event.subject_id = i32::from(room_id);
        self.emit_game_event(event);
    }

    pub(super) fn ai_heart_point(&self, player_id: u8) -> Option<Point> {
        self.keeper(player_id)?
            .dungeon_heart_location()
            .and_then(|(x, y)| u16::try_from(x).ok().zip(u16::try_from(y).ok()))
    }

    /// Инициализация компьютерных хранителей (`KeeperAiSystem` ctor):
    /// пресеты по типам или атрибуты уровня, стартовая мана.
    pub(super) fn init_keeper_ai(&mut self, kwd: &KwdFile, skirmish: bool) {
        let level_name = kwd.level.as_ref().map_or("", |level| level.name.as_str());
        let players_ks: Vec<u8> = self.players.iter().copied().collect();
        for player_id in players_ks {
            if skirmish && i16::from(player_id) == crate::keeper::KEEPER1_ID {
                continue;
            }
            let Some(keeper) = self.keeper(player_id) else { continue };
            let from_level = kwd
                .players
                .as_ref()
                .and_then(|players| players.values().find(|p| p.player_id == player_id));
            let is_ai_type = keeper.is_ai();
            let level_ai = from_level.map(|p| p.ai);
            if !is_ai_type && level_ai.is_some_and(|is_ai| !is_ai) {
                continue;
            }
            if !is_ai_type && from_level.is_none() {
                continue;
            }
            let ai = if is_ai_type {
                ai_preset(kwd, keeper.ai_type().value(), level_name)
            } else {
                from_level.map(|p| p.ai_attributes.clone()).unwrap_or_default()
            };
            if is_ai_type {
                let mana = ai.starting_mana as i32;
                if let Some(keeper) = self.keeper_mut(player_id) {
                    keeper.set_mana(keeper.mana() + mana);
                }
            }
            let portals = self.count_portals(player_id);
            self.keeper_ai_attrs.insert(player_id, ai);
            self.keeper_ai
                .entry(player_id)
                .or_insert_with(|| KeeperAiState { portals, ..KeeperAiState::default() });
        }
    }

    fn count_portals(&self, player_id: u8) -> i32 {
        let mut portals = self.room_type_count(player_id, 3) as i32
            + self.room_type_count(player_id, 25) as i32;
        for room in &self.rooms {
            if (room.room_id == 3 || room.room_id == 25)
                && room.owner_id == super::NEUTRAL_PLAYER_ID
                && !room.destroyed
            {
                portals += 1;
            }
        }
        portals
    }

    /// Порт `KeeperAiSystem.processTick` (без Battles/Invasions/
    /// Creatures/Traps — отдельными кусками).
    pub(super) fn tick_keeper_ai(&mut self, kwd: &KwdFile) {
        // Броски ИИ хранителей в Java идут через статический
        // `Utils.getRandom()` (`KeeperAiSystem.java:415-1365`,
        // `KeeperAiCreatures.java:480-565`) — отдельный поток `utils_random`,
        // не `FastMath.rand` и не `room_rng` такта. Генератор вынимается
        // из мира на время такта, чтобы не занимать заём `self`.
        let mut rng = std::mem::replace(&mut self.utils_random, JavaRandom::new(0));
        self.ai_apply_changes();
        let tps = self.logic_ticks_per_second();
        let player_ids: Vec<u8> = self.keeper_ai.keys().copied().collect();
        for player_id in player_ids {
            let heart_alive = self.keeper(player_id).is_some_and(|keeper| {
                !keeper.is_destroyed()
                    && keeper.dungeon_heart_location().is_some()
            });
            if !heart_alive || !self.keeper_ai_attrs.contains_key(&player_id) {
                continue;
            }
            let Some(mut state) = self.keeper_ai.remove(&player_id) else {
                continue;
            };
            let ai = self.keeper_ai_attrs[&player_id].clone();
            self.process_keeper(kwd, player_id, &ai, &mut state, tps, &mut rng);
            self.keeper_ai.insert(player_id, state);
        }
        self.utils_random = rng;
    }

    fn process_keeper(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        tps: u16,
        rng: &mut JavaRandom,
    ) {
        let tps_i = i32::from(tps);
        let mut actions = i32::from(ai.speed);
        state.task_ticks += 1;
        if state.task_ticks > TASK_TIME_OUT_SECONDS * tps_i {
            if state.task == KeeperAiTask::DigPath {
                self.remember_failed_target(state, tps_i, state.target);
            }
            self.set_task(state, KeeperAiTask::Plan);
            state.wall_following = false;
            state.next_task = KeeperAiTask::Plan;
        }
        if state.untag_ticks > 0 {
            state.untag_ticks -= 1;
            if state.untag_ticks == 0 {
                self.finish_gold_attempt(state, kwd);
                self.untag_gold(kwd, player_id, state);
            }
        }
        if state.call_to_arms_ticks > 0 {
            state.call_to_arms_ticks -= 1;
        }
        if state.cannot_attack_ticks > 0 {
            state.cannot_attack_ticks -= 1;
        }
        for ticks in &mut state.failed_target_ticks {
            if *ticks > 0 {
                *ticks -= 1;
            }
        }
        self.ask_for_rooms(kwd, player_id, state, tps_i);
        self.ai_answer_moods(kwd, player_id, ai, rng);

        // Взгляд на атаку занимает весь ход при ответе.
        if state.attack_look_ticks > 0 {
            state.attack_look_ticks -= 1;
        }
        self.ai_look_for_attack(kwd, player_id, ai, state, tps_i, rng);
        if actions > 0 && self.ai_respond_to_attack(kwd, player_id, state) {
            actions = 0;
        }
        // Призыв к оружию на пути к врагу (KeeperAiInvasions).
        if actions > 0 && self.ai_invasion_call_to_arms(kwd, player_id, ai, state, rng) {
            actions -= 1;
        }
        // Флаг Призыва к оружию снимается только с действием в запасе.
        if actions > 0 {
            self.ai_lift_call_to_arms(kwd, player_id, ai, state, tps_i);
        }
        let creature_level = if self.keeper(player_id).is_some_and(|keeper| keeper.is_ai()) {
            i32::from(ai.min_level_for_creatures)
        } else {
            0
        };
        if actions > 0 && self.ai_retreat_injured(kwd, player_id, ai, creature_level) {
            actions -= 1;
        }

        // Спецпредмет на своей земле (без действия).
        self.ai_use_special(kwd, player_id);
        // На половине тактов, пока войско не готово, — в тренировки.
        if rng.next_int(100) < 50
            && actions > 0
            && !self.ai_is_army_ready(kwd, player_id, ai, creature_level)
        {
            actions = self.ai_drop_into_training(kwd, player_id, creature_level, actions, rng);
        }
        // На десятой части тактов — ловушки и двери.
        if actions > 0 && rng.next_int(100) < 10 {
            actions = self.ai_place_traps_and_doors(kwd, player_id, ai, actions, rng);
        }

        // В бою — флаг/заклинания, иначе — импы.
        if self.ai_is_fighting(player_id) {
            if actions > 0
                && (self.ai_battle_call_to_arms(kwd, player_id, ai, state, tps_i)
                    || self.ai_cast_battle_spell(kwd, player_id, ai, rng))
            {
                actions -= 1;
            }
        } else if actions > 0 && self.ai_create_imp(kwd, player_id, ai, rng) {
            actions -= 1;
        }

        // Рука и работа: по настройкам — исследование и подъём праздных.
        let hand_policy = i32::from(ai.likelyhood_to_moving_creatures_to_library_for_researching);
        if actions > 0 && hand_policy <= rng.next_int(3) as i32 {
            if self.ai_has_spells_to_research(player_id) {
                self.ai_make_room_for_researcher(kwd, player_id);
            }
            if self.ai_empty_hand(kwd, player_id) {
                actions -= 1;
            }
            actions = self.ai_pick_up_idle(kwd, player_id, ai, creature_level, actions, rng);
        }
        // Праздные получают шлепок, пленник решает судьбу.
        if actions > 0 {
            actions = self.ai_slap_idle(kwd, player_id, actions, rng);
        }
        if actions > 0 {
            actions = self.ai_see_to_prisoners(kwd, player_id, ai, actions, rng);
        }
        if actions > 0 && self.ai_cast_sight_of_evil(kwd, player_id, ai, rng) {
            actions -= 1;
        }

        while actions > 0 {
            actions = match state.task {
                KeeperAiTask::Plan => {
                    let all_rooms_placed = self.ai_next_room(kwd, player_id, ai, true).is_none();
                    let mut planned = self.ai_plan_invasion(
                        kwd,
                        player_id,
                        ai,
                        state,
                        creature_level,
                        all_rooms_placed,
                        tps_i,
                        rng,
                    );
                    if !planned {
                        planned = self.ai_plan_room(kwd, player_id, ai, state, tps_i, rng);
                    }
                    if state.task == KeeperAiTask::Plan && !planned {
                        self.ai_mine_gold_if_low(kwd, player_id, ai, state, rng);
                    }
                    actions - 1
                }
                KeeperAiTask::FindRoomSite => {
                    self.ai_find_room_site(kwd, player_id, ai, state, rng, actions)
                }
                KeeperAiTask::TagRoom => self.ai_tag_room(kwd, player_id, state, tps_i, actions),
                KeeperAiTask::BuildRoom => self.ai_build_room(kwd, player_id, state, tps_i, actions),
                KeeperAiTask::Finish => {
                    self.ai_mine_gold_if_low(kwd, player_id, ai, state, rng);
                    if state.task == KeeperAiTask::Finish {
                        self.set_task(state, KeeperAiTask::Plan);
                    }
                    actions - 1
                }
                KeeperAiTask::GoToGold => {
                    let target = state.target;
                    if let (Some(_), Some(nearest)) = (
                        target,
                        target.and_then(|t| self.ai_nearest_room_tile(kwd, player_id, t)),
                    ) {
                        state.current = Some(nearest);
                        self.set_task(state, KeeperAiTask::DigPath);
                        state.next_task = KeeperAiTask::TagGold;
                    }
                    actions - 1
                }
                KeeperAiTask::TagGold => self.ai_tag_gold(kwd, player_id, state, tps_i, actions),
                KeeperAiTask::DigPath => self.ai_dig_path(kwd, player_id, ai, state, tps_i, actions, rng),
            };
        }
    }

    fn set_task(&self, state: &mut KeeperAiState, task: KeeperAiTask) {
        state.task = task;
        state.task_ticks = 0;
    }

    /// `KeeperAiSystem.createImp`.
    fn ai_create_imp(&mut self, kwd: &KwdFile, player_id: u8, ai: &Ai, rng: &mut JavaRandom) -> bool {
        let keeper = self.keeper(player_id);
        let imps = self
            .creatures
            .iter()
            .filter(|c| c.owner_id == player_id && c.worker && !c.removed)
            .count() as i32;
        let tiles_per_imp = i32::from(ai.imps_to_tiles_ratio);
        if imps >= i32::from(ai.maximum_number_of_imps)
            || tiles_per_imp == 0
            || imps >= self.ai_owned_tiles(player_id) / tiles_per_imp
        {
            return false;
        }
        let Some(spell) = kwd
            .keeper_spells
            .as_ref()
            .and_then(|spells| {
                spells
                    .values()
                    .find(|s| s.flags & ok_assets::kwd::catalog2::keeper_spell_flag::CREATE_WORKER != 0)
            })
        else {
            return false;
        };
        let spell_id = spell.keeper_spell_id as i16;
        let available = self
            .keeper(player_id)
            .and_then(|keeper| keeper.available_researchable(ResearchableType::Spell, spell_id))
            .is_some_and(|entity| entity.is_discovered());
        if !available {
            return false;
        }
        let Some(heart) = self.ai_heart_point(player_id) else {
            return false;
        };
        let dx = if rng.next_boolean() { CREATE_IMP_DISTANCE_FROM_HEART } else { -CREATE_IMP_DISTANCE_FROM_HEART };
        let dy = if rng.next_boolean() { CREATE_IMP_DISTANCE_FROM_HEART } else { -CREATE_IMP_DISTANCE_FROM_HEART };
        let tile = (heart.0 as i32 + dx, heart.1 as i32 + dy);
        let (Ok(x), Ok(y)) = (u16::try_from(tile.0), u16::try_from(tile.1)) else {
            return false;
        };
        let mana_before = keeper.map_or(0, |keeper| keeper.mana());
        self.cast_keeper_spell(kwd, player_id, spell_id, (x, y), super::spells::KeeperSpellTarget::NONE, self.game_time);
        self.keeper(player_id).is_some_and(|keeper| keeper.mana() < mana_before)
    }

    fn ai_owned_tiles(&self, player_id: u8) -> i32 {
        self.tiles
            .iter()
            .filter(|tile| tile.owner_id == player_id)
            .count() as i32
    }

    /// `KeeperAiSystem.castSightOfEvil`.
    fn ai_cast_sight_of_evil(&mut self, kwd: &KwdFile, player_id: u8, ai: &Ai, rng: &mut JavaRandom) -> bool {
        let policy = ai.use_sight_of_evil;
        if policy == 0 {
            return false;
        }
        // Как в Java: сначала бросаются тайл (x, y) и 100-бросок, затем
        // проверки (порядок бросков важен для общего потока случайности).
        let tile = (
            rng.next_int(self.width as u32) as u16,
            rng.next_int(self.height as u32) as u16,
        );
        let owner = self.tile(tile.0, tile.1).map_or(0, |t| t.owner_id);
        let roll = rng.next_int(100);
        let proceed = if policy == 1 {
            roll < SIGHT_OF_EVIL_RANDOM_PERCENTAGE
        } else {
            roll < SIGHT_OF_EVIL_ENEMY_LAND_PERCENTAGE
                // `ownerId < Player.GOOD_PLAYER_ID` (0) отсекается: у
                // нейтрального/неприсвоенного тайла владелец 0.
                && i16::from(owner) >= crate::keeper::GOOD_PLAYER_ID
                && self.keeper(player_id).is_some_and(|keeper| keeper.is_enemy(i16::from(owner)))
        };
        if !proceed {
            return false;
        }
        let available = self
            .keeper(player_id)
            .and_then(|keeper| keeper.available_researchable(ResearchableType::Spell, SPELL_SIGHT_OF_EVIL))
            .is_some_and(|entity| entity.is_discovered());
        if !available {
            return false;
        }
        let mana_before = self.keeper(player_id).map_or(0, |keeper| keeper.mana());
        self.cast_keeper_spell(kwd, player_id, SPELL_SIGHT_OF_EVIL, tile, super::spells::KeeperSpellTarget::NONE, self.game_time);
        self.keeper(player_id).is_some_and(|keeper| keeper.mana() < mana_before)
    }

    /// `KeeperAiSystem.useSpecial`: последний по id спецпредмет на
    /// своей земле из разрешённого набора поднимается рукой.
    fn ai_use_special(&mut self, kwd: &KwdFile, player_id: u8) {
        let mut special: Option<WorldObjectId> = None;
        for (id, object) in self.objects() {
            let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                continue;
            };
            let is_special = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object.object_id))
                .is_some_and(|def| def.has_flag(ok_assets::kwd::catalog::object_flag::OBJECT_TYPE_SPECIAL));
            if !is_special || !SPECIALS_USED.contains(&object.object_id) {
                continue;
            }
            if self.tile(tile.0, tile.1).is_some_and(|t| t.owner_id == player_id)
                && special.is_none_or(|current| id.0 > current.0) {
                    special = Some(id);
                }
        }
        if let Some(object) = special {
            self.activate_special_object(kwd, player_id, object);
        }
    }

    /// `KeeperAiSystem.askForRooms` (без производителей событий:
    /// очередь пока пуста, ведётся только учёт тиков и очистка).
    fn ask_for_rooms(&mut self, kwd: &KwdFile, player_id: u8, state: &mut KeeperAiState, tps: i32) {
        for ticks in &mut state.room_ask_ticks {
            if *ticks > 0 {
                *ticks -= 1;
            }
        }
        let mut asks: Vec<u8> = Vec::new();
        if let Some(queue) = self.room_wanted.get_mut(&player_id) {
            asks.append(queue);
        }
        let mut count = state.room_asks.iter().take_while(|&&id| id != 0).count();
        for ask in asks {
            if let Some(&(_, room_id)) = ROOMS_WANTED.iter().find(|&&(kind, _)| kind == ask) {
                if (room_id as usize) < state.room_ask_ticks.len()
                    && state.room_ask_ticks[room_id as usize] == 0
                    && self.room_type_count(player_id, room_id) == 0
                {
                    state.room_ask_ticks[room_id as usize] = room_ask_minutes(room_id) * 60 * tps;
                    if count < state.room_asks.len() {
                        state.room_asks[count] = room_id;
                        count += 1;
                    }
                }
            }
        }
        // Протухшие или удовлетворённые просьбы уходят из очереди.
        let mut i = 0;
        while i < state.room_asks.len() && state.room_asks[i] != 0 {
            let room_id = state.room_asks[i];
            let expired = (room_id as usize) < state.room_ask_ticks.len()
                && state.room_ask_ticks[room_id as usize] == 0;
            if expired || self.ai_hold_wanted_room(kwd, player_id, state, room_id) {
                state.room_asks.copy_within(i + 1.., i);
                let last = state.room_asks.len() - 1;
                state.room_asks[last] = 0;
            } else {
                i += 1;
            }
        }
    }

    /// `KeeperAiSystem.holdWantedRoom`.
    fn ai_hold_wanted_room(&self, kwd: &KwdFile, player_id: u8, state: &mut KeeperAiState, room_id: u8) -> bool {
        if state.room_wanted && state.wanted_room_id == 3 {
            state.room_wanted = false;
        }
        let available = kwd
            .rooms
            .as_ref()
            .and_then(|rooms| rooms.get(&room_id))
            .and_then(|_room| {
                self.keeper(player_id)
                    .and_then(|keeper| keeper.available_researchable(ResearchableType::Room, i16::from(room_id)))
            })
            .is_some_and(|entity| entity.is_discovered());
        if !available {
            return true;
        }
        if state.room_wanted {
            return false;
        }
        if state.room_id != room_id {
            state.wanted_room_id = room_id;
            state.wanted_room_expand = false;
            state.room_wanted = true;
        }
        true
    }

    /// `KeeperAiSystem.wantMoreSpace`.
    fn ai_want_more_space(&mut self, kwd: &KwdFile, player_id: u8, ai: &Ai, state: &mut KeeperAiState) {
        let policy = ai.when_more_space_in_room_required;
        if policy == 2 || (state.room_wanted && state.wanted_room_id != 3) {
            return;
        }
        let portals = self.count_portals(player_id);
        let mut room_id: u8 = if portals > state.portals && ai.build_bigger_lair_after_claiming_portal {
            2
        } else {
            0
        };
        state.portals = portals;
        if room_id == 0 {
            for &candidate in &ROOMS_TO_GROW {
                if candidate == 1 && self.ai_tagged_gold(kwd, player_id).iter().any(|&tile| {
                    self.tile(tile.0, tile.1)
                        .and_then(|t| self.terrain(kwd, t))
                        .is_some_and(|terrain| terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE))
                }) {
                    continue;
                }
                let full = self
                    .rooms
                    .iter()
                    .filter(|room| {
                        room.room_id == candidate
                            && room.owner_id == player_id
                            && !room.destroyed
                    })
                    .any(|room| self.room_is_full_capacity(kwd, room));
                if full {
                    room_id = candidate;
                }
            }
        }
        if room_id == 0 {
            return;
        }
        let discovered = self
            .keeper(player_id)
            .and_then(|keeper| keeper.available_researchable(ResearchableType::Room, i16::from(room_id)))
            .is_some_and(|entity| entity.is_discovered());
        if discovered {
            state.wanted_room_id = room_id;
            state.wanted_room_expand = policy == 0;
            state.room_wanted = true;
        }
    }

    /// Вместимость комнаты по её типу (`isFullCapacity`).
    fn room_is_full_capacity(&self, _kwd: &KwdFile, room: &super::RoomInstance) -> bool {
        let room_index = self
            .rooms
            .iter()
            .position(|candidate| std::ptr::eq(candidate, room))
            .unwrap_or(usize::MAX) as u32;
        // Известные контроллеры вместимости; остальные не полны.
        match room.room_id {
            1 => self
                .treasuries
                .rooms
                .get(&room_index)
                .is_some_and(|treasury| treasury.used_capacity() >= treasury.max_capacity()),
            11 => self.prison_is_full(room_index),
            _ => false,
        }
    }

    /// `KeeperAiSystem.getNextRoom`.
    fn ai_next_room(&self, kwd: &KwdFile, player_id: u8, ai: &Ai, researched: bool) -> Option<u8> {
        let mut room_ids: Vec<u8> = ai.build_order.iter().copied().filter(|&id| id != 0).collect();
        let base = (room_ids.len() as u8) + 1;
        for room_id in base..=LAST_ROOM {
            room_ids.push(room_id);
        }
        if !researched
            && !room_ids.is_empty() {
                room_ids.remove(0);
            }
        for room_id in room_ids {
            if ROOMS_NOT_BUILT.contains(&room_id) {
                continue;
            }
            let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)) else {
                continue;
            };
            let _ = room;
            let discovered = self
                .keeper(player_id)
                .and_then(|keeper| keeper.available_researchable(ResearchableType::Room, i16::from(room_id)))
                .is_some_and(|entity| entity.is_discovered());
            if discovered == researched && self.room_type_count(player_id, room_id) == 0 {
                return Some(room_id);
            }
        }
        None
    }

    fn ai_gold_held(&self, player_id: u8) -> i32 {
        self.keeper(player_id).map_or(0, |keeper| keeper.gold())
    }

    /// `KeeperAiSystem.digToNeutralRoom` (цель — центр комнаты).
    fn ai_dig_to_neutral_room(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        room_id: u8,
    ) -> bool {
        let portal = room_id == 3 || room_id == 25;
        let Some(heart) = self.ai_heart_point(player_id) else {
            return false;
        };
        let mut target: Option<Point> = None;
        let mut first: Option<Point> = None;
        for room in &self.rooms {
            let matches = if portal {
                room.room_id == 3 || room.room_id == 25
            } else {
                room.room_id == room_id
            };
            if room.owner_id != super::NEUTRAL_PLAYER_ID || room.destroyed || !matches {
                continue;
            }
            let (Some(centre), Some(tile)) = (centre_point(room), room.coordinates.first().copied())
            else {
                continue;
            };
            if self.ai_is_waiting_after_failed(state, centre) {
                continue;
            }
            if first.is_none_or(|current_first| {
                point_distance_sq(heart, tile) < point_distance_sq(heart, current_first)
            }) {
                target = Some(centre);
                first = Some(tile);
            }
        }
        let (Some(target), Some(first)) = (target, first) else {
            return false;
        };
        if i32::from(target.0) < i32::from(ai.build_area_start_x)
            || i32::from(target.0) > i32::from(ai.build_area_end_x)
            || i32::from(target.1) < i32::from(ai.build_area_start_y)
            || i32::from(target.1) > i32::from(ai.build_area_end_y)
        {
            return false;
        }
        let start = self.ai_nearest_room_tile(kwd, player_id, target);
        let range = i32::from(ai.dig_to_neutral_rooms_within_tiles_of_heart);
        let far = if portal {
            start.is_some_and(|start| point_distance_sq(start, first) > range * range)
        } else {
            point_distance_sq(heart, target) >= range * range
        };
        let start = if far {
            let radius = i32::from(ai.dig_to_neutral_rooms_within_tiles_of_claimed_area) + 1;
            match self.ai_nearest_own_tile_around(player_id, target, radius) {
                Some(tile) => tile,
                None => return false,
            }
        } else {
            match start {
                Some(tile) => tile,
                None => return false,
            }
        };
        state.room_id = room_id;
        state.current = Some(start);
        self.set_task(state, KeeperAiTask::DigPath);
        state.target = Some(target);
        state.next_task = KeeperAiTask::Finish;
        true
    }

    fn ai_is_waiting_after_failed(&self, state: &KeeperAiState, target: Point) -> bool {
        state
            .failed_targets
            .iter()
            .zip(&state.failed_target_ticks)
            .any(|(failed, ticks)| *ticks > 0 && *failed == Some(target))
    }

    fn remember_failed_target(&self, state: &mut KeeperAiState, tps: i32, target: Option<Point>) {
        let Some(target) = target else { return };
        let mut slot = 0usize;
        for i in 0..state.failed_targets.len() {
            if state.failed_targets[i] == Some(target) {
                slot = i;
                break;
            }
            if state.failed_target_ticks[i] < state.failed_target_ticks[slot] {
                slot = i;
            }
        }
        state.failed_targets[slot] = Some(target);
        state.failed_target_ticks[slot] = FAILED_TARGET_WAIT_SECONDS * tps;
    }

    fn ai_nearest_own_tile_around(&self, player_id: u8, centre: Point, distance: i32) -> Option<Point> {
        let mut nearest: Option<Point> = None;
        for x in i32::from(centre.0) - distance..=i32::from(centre.0) + distance {
            for y in i32::from(centre.1) - distance..=i32::from(centre.1) + distance {
                let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                    continue;
                };
                if (x as i32 - i32::from(centre.0)).abs().max((y as i32 - i32::from(centre.1)).abs())
                    != distance
                {
                    continue;
                }
                let owned = self.tile(x, y).is_some_and(|t| t.owner_id == player_id);
                if owned
                    && nearest.is_none_or(|current| {
                        point_distance_sq((x, y), centre) < point_distance_sq(current, centre)
                    })
                {
                    nearest = Some((x, y));
                }
            }
        }
        nearest
    }

    /// `KeeperAiSystem.planRoom`.
    fn ai_plan_room(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        tps: i32,
        rng: &mut JavaRandom,
    ) -> bool {
        let _ = tps;
        state.room_id = 0;
        self.ai_want_more_space(kwd, player_id, ai, state);
        if !state.room_wanted {
            state.wanted_room_id = self.ai_next_room(kwd, player_id, ai, true).unwrap_or_else(|| {
                if self.ai_next_room(kwd, player_id, ai, false).is_some() {
                    ROOM_NOT_RESEARCHED
                } else {
                    3
                }
            });
            state.room_wanted = true;
        }
        let room_id = state.wanted_room_id;
        let expand = state.wanted_room_expand;
        state.wanted_room_expand = false;
        if room_id == 3 {
            state.room_wanted = false;
        } else {
            state.wanted_room_id = 3;
        }
        if !expand && self.ai_dig_to_neutral_room(kwd, player_id, ai, state, room_id) {
            return true;
        }
        let room = if room_id == 3 {
            None
        } else {
            kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id))
        };
        if (room_id != ROOM_NOT_RESEARCHED && room.is_none()) || ai.default_size < 1 {
            return false;
        }
        if let Some(room) = room {
            if i32::from(room.cost) * i32::from(ai.default_size) > self.ai_gold_held(player_id) {
                self.ai_mine_gold(kwd, player_id, ai, state);
                return false;
            }
        }
        state.room_id = room_id;
        if expand {
            let own_rooms: Vec<u32> = self
                .rooms
                .iter()
                .enumerate()
                .filter(|(_, room)| room.room_id == room_id && room.owner_id == player_id)
                .map(|(index, _)| index as u32)
                .collect();
            if let Some(&first_room) = own_rooms.first() {
                let site = self.ai_room_site_expand(kwd, player_id, ai, first_room);
                if let Some((corner, opposite)) = site {
                    state.corner = Some(corner);
                    state.opposite_corner = Some(opposite);
                    self.set_task(state, KeeperAiTask::TagRoom);
                    return true;
                }
            }
        }
        let Some(heart) = self.ai_heart_point(player_id) else { return false };
        let preferred = preferred_direction(room_id, heart, self.width, self.height);
        let mut direction = preferred;
        if !is_core_room(room_id) {
            direction = (direction + rng.next_int(3) as usize - 1) & 3;
        }
        state.direction = direction;
        state.current = None;
        if ai.distance_between_rooms_that_should_be_close == 0 {
            if let Some(neighbour_id) = ideal_neighbour(room_id) {
                let neighbours: Vec<Point> = self
                    .rooms
                    .iter()
                    .filter(|room| {
                        room.room_id == neighbour_id
                            && room.owner_id == player_id
                            && !room.destroyed
                    })
                    .filter_map(centre_point)
                    .collect();
                if !neighbours.is_empty() {
                    state.current =
                        Some(neighbours[rng.next_int(neighbours.len() as u32) as usize]);
                }
            }
        }
        if state.current.is_none() {
            state.current = Some(self.ai_random_room_location(kwd, player_id, heart, rng));
        }
        self.set_task(state, KeeperAiTask::FindRoomSite);
        true
    }

    fn ai_random_room_location(&self, kwd: &KwdFile, player_id: u8, heart: Point, rng: &mut JavaRandom) -> Point {
        let rooms: Vec<Point> = self
            .rooms
            .iter()
            .filter(|room| {
                room.owner_id == player_id
                    && !room.destroyed
                    && kwd
                        .rooms
                        .as_ref()
                        .and_then(|rooms| rooms.get(&room.room_id))
                        .is_some_and(|def| def.has_flag(room_flag::PLACEABLE_ON_LAND))
            })
            .filter_map(|room| centre_point(room).or_else(|| room.coordinates.first().copied()))
            .collect();
        if rooms.is_empty() {
            return heart;
        }
        rooms[rng.next_int(rooms.len() as u32) as usize]
    }

    /// `KeeperAiSystem.findGold` + `mineGold` (последний взгляд на швы).
    fn ai_find_gold(&self, kwd: &KwdFile, player_id: u8, state: &KeeperAiState) -> [Option<Point>; 4] {
        let width = self.width as usize;
        let height = self.height as usize;
        let mut seen = vec![vec![false; height]; width];
        let mut nearest: [Option<Point>; 4] = [None; 4];
        let mut distances = [i32::MAX; 4];
        let has_gold = |world: &Self, x: i32, y: i32| -> bool {
            let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                return false;
            };
            world
                .tile(x, y)
                .and_then(|tile| world.terrain(kwd, tile))
                .is_some_and(|terrain| terrain.gold_value > 0)
        };
        for y in 0..height {
            for x in 0..width {
                if seen[x][y] || !has_gold(self, x as i32, y as i32) {
                    continue;
                }
                let mut seam: Vec<Point> = vec![(x as u16, y as u16)];
                seen[x][y] = true;
                let mut sum_x = 0i32;
                let mut sum_y = 0i32;
                let mut i = 0;
                while i < seam.len() {
                    let p = seam[i];
                    sum_x += i32::from(p.0);
                    sum_y += i32::from(p.1);
                    for (dx, dy) in CARDINAL {
                        let (nx, ny) = (i32::from(p.0) + dx, i32::from(p.1) + dy);
                        let (Ok(nx), Ok(ny)) = (u16::try_from(nx), u16::try_from(ny)) else {
                            continue;
                        };
                        if has_gold(self, nx as i32, ny as i32) && !seen[nx as usize][ny as usize] {
                            seen[nx as usize][ny as usize] = true;
                            seam.push((nx, ny));
                        }
                    }
                    i += 1;
                }
                let mean = (
                    (sum_x / seam.len() as i32) as u16,
                    (sum_y / seam.len() as i32) as u16,
                );
                let Some(middle) = self.ai_nearest_reachable_tile(kwd, mean) else {
                    continue;
                };
                if self.ai_is_waiting_after_failed(state, middle) {
                    continue;
                }
                let Some(nearest_room) = self.ai_nearest_room_tile(kwd, player_id, middle)
                else {
                    continue;
                };
                let distance = point_distance_sq(nearest_room, middle);
                for slot in 0..4 {
                    if nearest[slot].is_none() || distance < distances[slot] {
                        nearest.copy_within(slot..3, slot + 1);
                        distances.copy_within(slot..3, slot + 1);
                        nearest[slot] = Some(middle);
                        distances[slot] = distance;
                        break;
                    }
                }
            }
        }
        nearest
    }

    fn ai_nearest_reachable_tile(&self, kwd: &KwdFile, centre: Point) -> Option<Point> {
        let side = 2 * i32::from(self.width.max(self.height)) + 1;
        for index in 0..side * side {
            let tile = spiral_tile(centre, index);
            let (Ok(x), Ok(y)) = (u16::try_from(tile.0), u16::try_from(tile.1)) else {
                continue;
            };
            let passable = self
                .tile(x, y)
                .and_then(|t| self.terrain(kwd, t))
                .is_some_and(|terrain| {
                    !terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE)
                });
            if passable {
                return Some((x, y));
            }
        }
        None
    }

    fn ai_has_gold(&self, kwd: &KwdFile, tile: Point) -> bool {
        self.tile(tile.0, tile.1)
            .and_then(|t| self.terrain(kwd, t))
            .is_some_and(|terrain| terrain.gold_value > 0)
    }

    fn ai_tagged_gold(&self, kwd: &KwdFile, player_id: u8) -> Vec<Point> {
        let mut tiles = Vec::new();
        for y in 0..self.height {
            for x in 0..self.width {
                if self.is_selected(x, y, player_id) && self.ai_has_gold(kwd, (x, y)) {
                    tiles.push((x, y));
                }
            }
        }
        tiles
    }

    fn ai_nearest_room_tile(&self, kwd: &KwdFile, player_id: u8, point: Point) -> Option<Point> {
        let _ = kwd;
        let mut nearest: Option<Point> = self.ai_heart_point(player_id);
        let mut nearest_distance = i32::MAX;
        for room in &self.rooms {
            if room.owner_id != player_id || room.destroyed {
                continue;
            }
            let Some(reference) = centre_point(room).or_else(|| room.coordinates.first().copied())
            else {
                continue;
            };
            let distance = point_distance_sq(reference, point);
            if distance < nearest_distance {
                nearest_distance = distance;
                nearest = Some(reference);
            }
        }
        nearest
    }

    /// `KeeperAiSystem.mineGold`.
    fn ai_mine_gold(&mut self, kwd: &KwdFile, player_id: u8, ai: &Ai, state: &mut KeeperAiState) -> bool {
        let _ = ai;
        if !self.ai_tagged_gold(kwd, player_id).is_empty() {
            return false;
        }
        let mut gold: Option<Point> = None;
        for deposit in state.gold_deposits.into_iter().flatten() {
            if !self.ai_is_waiting_after_failed(state, deposit) {
                gold = Some(deposit);
                break;
            }
        }
        state.gold_deposits = self.ai_find_gold(kwd, player_id, state);
        if let Some(gold) = gold {
            if state.gold_attempt_target != Some(gold) {
                state.gold_attempt_target = Some(gold);
                state.gold_attempt_work_at_start = self.ai_gold_attempt_work(kwd, gold);
                state.gold_attempt_looked = false;
            }
            state.target = Some(gold);
            self.set_task(state, KeeperAiTask::GoToGold);
            state.gold_tiles = 0;
        }
        gold.is_some()
    }

    fn ai_gold_attempt_work(&self, kwd: &KwdFile, centre: Point) -> i32 {
        let mut work = 0;
        for i in 0..GOLD_TILES_TO_TAG {
            let tile = spiral_tile(centre, i as i32);
            if let (Ok(x), Ok(y)) = (u16::try_from(tile.0), u16::try_from(tile.1)) {
                if self.ai_has_gold(kwd, (x, y)) {
                    work += self.tile(x, y).map_or(0, |t| t.health);
                }
            }
        }
        work
    }

    fn finish_gold_attempt(&mut self, state: &mut KeeperAiState, kwd: &KwdFile) {
        // Java: signature takes keeperAi only; work check via kwd in helper below.
        let Some(target) = state.gold_attempt_target else {
            return;
        };
        if !state.gold_attempt_looked {
            return;
        }
        if self.ai_gold_attempt_work(kwd, target) >= state.gold_attempt_work_at_start {
            let tps = i32::from(self.logic_ticks_per_second());
            self.remember_failed_target(state, tps, Some(target));
        }
        state.gold_attempt_target = None;
        state.gold_attempt_work_at_start = 0;
        state.gold_attempt_looked = false;
    }

    /// `KeeperAiSystem.mineGoldIfLow`.
    fn ai_mine_gold_if_low(&mut self, kwd: &KwdFile, player_id: u8, ai: &Ai, state: &mut KeeperAiState, rng: &mut JavaRandom) {
        if self.ai_gold_held(player_id) < i32::from(ai.mine_gold_until_gold_held_is_greater_than)
            && !self.ai_mine_gold(kwd, player_id, ai, state)
            && self.ai_tagged_gold(kwd, player_id).is_empty()
        {
            let discovered = self
                .keeper(player_id)
                .and_then(|keeper| keeper.available_researchable(ResearchableType::Spell, SPELL_CREATE_GOLD))
                .is_some_and(|entity| entity.is_discovered());
            if discovered {
                if let Some(heart) = self.ai_heart_point(player_id) {
                    let tile = (heart.0 + 1, heart.1 + 1);
                    let mana_before = self.keeper(player_id).map_or(0, |keeper| keeper.mana());
                    self.cast_keeper_spell(kwd, player_id, SPELL_CREATE_GOLD, tile, super::spells::KeeperSpellTarget::NONE, self.game_time);
                    let _ = (mana_before, rng);
                }
            }
        }
    }

    /// `KeeperAiSystem.untagGold`.
    fn untag_gold(&mut self, kwd: &KwdFile, player_id: u8, state: &mut KeeperAiState) {
        for i in 0..state.gold_tags.len() {
            let Some(tile) = state.gold_tags[i] else { continue };
            if self.ai_has_gold(kwd, tile) && self.is_selected(tile.0, tile.1, player_id) {
                state.gold_tags.copy_within(i + 1.., 0);
                let last = state.gold_tags.len() - 1;
                state.gold_tags[last] = None;
                if let Some(tile_state) = self.tile_mut(tile.0, tile.1) {
                    tile_state.set_selected(false, player_id);
                }
                return;
            }
        }
    }

    /// Отметка прямоугольника (`KeeperAiSystem.tag`).
    fn ai_tag(&mut self, kwd: &KwdFile, player_id: u8, state: &mut KeeperAiState, from: Point, to: Point, tps: i32) {
        let x1 = from.0.min(to.0);
        let x2 = from.0.max(to.0);
        let y1 = from.1.min(to.1);
        let y2 = from.1.max(to.1);
        for x in x1..=x2 {
            for y in y1..=y2 {
                if !self.is_selected(x, y, player_id) && self.ai_has_gold(kwd, (x, y)) {
                    let tags_len = state.gold_tags.len();
                    state.gold_tags.copy_within(0..tags_len - 1, 1);
                    state.gold_tags[0] = Some((x, y));
                }
                if let Some(tile) = self.tile_mut(x, y) {
                    tile.set_selected(true, player_id);
                }
            }
        }
        state.untag_ticks = UNTAG_GOLD_SECONDS * tps;
    }

    fn ai_tag_gold(&mut self, kwd: &KwdFile, player_id: u8, state: &mut KeeperAiState, tps: i32, mut actions: i32) -> i32 {
        while actions > 0 && state.task == KeeperAiTask::TagGold {
            actions -= 1;
            let Some(target) = state.target else { break };
            let tile = spiral_tile(target, state.gold_tiles as i32);
            if let (Ok(x), Ok(y)) = (u16::try_from(tile.0), u16::try_from(tile.1)) {
                if self.ai_has_gold(kwd, (x, y)) && self.is_taggable_tile(kwd, x, y) {
                    self.ai_tag(kwd, player_id, state, (x, y), (x, y), tps);
                }
            }
            state.gold_tiles += 1;
            if state.gold_tiles == GOLD_TILES_TO_TAG {
                state.gold_attempt_looked = state.target == state.gold_attempt_target;
                self.set_task(state, KeeperAiTask::Plan);
            }
        }
        actions
    }

    fn ai_tag_room(&mut self, kwd: &KwdFile, player_id: u8, state: &mut KeeperAiState, tps: i32, actions: i32) -> i32 {
        let (Some(corner), Some(opposite)) = (state.corner, state.opposite_corner) else {
            self.set_task(state, KeeperAiTask::Plan);
            return actions - 1;
        };
        self.ai_tag(kwd, player_id, state, corner, opposite, tps);
        if state.room_id == ROOM_NOT_RESEARCHED {
            self.set_task(state, KeeperAiTask::Plan);
            return actions - 1;
        }
        self.set_task(state, KeeperAiTask::BuildRoom);
        state.current = Some(corner);
        actions - 1
    }

    /// `KeeperAiSystem.buildRoom`.
    fn ai_build_room(&mut self, kwd: &KwdFile, player_id: u8, state: &mut KeeperAiState, tps: i32, mut actions: i32) -> i32 {
        while actions > 0 {
            actions -= 1;
            let Some(current) = state.current else { return actions };
            let room_id = state.room_id;
            if state.room_id == ROOM_NOT_RESEARCHED {
                self.set_task(state, KeeperAiTask::Plan);
                return actions;
            }
            if self.is_buildable(kwd, current.0, current.1, player_id, room_id) {
                self.ai_build_tile(kwd, player_id, room_id, current);
                if !self.is_buildable(kwd, current.0, current.1, player_id, room_id) {
                    // Построено (или больше не строится здесь).
                    if state.current == Some(current) {
                        if !self.ai_advance_build_tile(state) {
                            self.set_task(state, KeeperAiTask::Finish);
                            return 0;
                        }
                        continue;
                    }
                }
                let cost = kwd
                    .rooms
                    .as_ref()
                    .and_then(|rooms| rooms.get(&room_id))
                    .map_or(0, |room| i32::from(room.cost));
                if self.ai_gold_held(player_id) < cost {
                    return actions;
                }
            }
            let tile = self.tile(current.0, current.1);
            let solid = tile
                .and_then(|t| self.terrain(kwd, t))
                .is_some_and(|terrain| terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID));
            let not_ours = tile.is_none_or(|t| t.owner_id != player_id);
            if solid || not_ours {
                if !self.is_selected(current.0, current.1, player_id)
                    && self.is_taggable_tile(kwd, current.0, current.1)
                {
                    self.ai_tag(kwd, player_id, state, current, current, tps);
                }
            } else if !self.ai_advance_build_tile(state) {
                self.set_task(state, KeeperAiTask::Finish);
                return 0;
            }
        }
        0
    }

    fn ai_advance_build_tile(&self, state: &mut KeeperAiState) -> bool {
        let (Some(current), Some(corner), Some(opposite)) =
            (state.current, state.corner, state.opposite_corner)
        else {
            return false;
        };
        if current.0 != opposite.0 {
            let step = (i32::from(opposite.0) - i32::from(corner.0)).signum();
            state.current = Some((u16::try_from(i32::from(current.0) + step).unwrap_or(current.0), current.1));
            return true;
        }
        if current.1 != opposite.1 {
            let step = (i32::from(opposite.1) - i32::from(corner.1)).signum();
            state.current = Some((corner.0, u16::try_from(i32::from(current.1) + step).unwrap_or(current.1)));
            return true;
        }
        false
    }

    /// Постройка одного тайла комнаты (`GameWorldController.build`):
    /// оплата, смена террейна, загрузка инстанса комнаты.
    fn ai_build_tile(&mut self, kwd: &KwdFile, player_id: u8, room_id: u8, tile: Point) {
        let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)).cloned() else {
            return;
        };
        if !self.pay_for_room(&room, 1, player_id) {
            return;
        }
        // Java sends the AI's paid slab through the same room controller
        // construction logic as the human keeper's slabs.
        self.build_room_tile(kwd, tile.0, tile.1, &room, player_id);
    }
}

impl World {
    /// `KeeperAiSystem.findRoomSite`.
    fn ai_find_room_site(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        rng: &mut JavaRandom,
        actions: i32,
    ) -> i32 {
        let mut size = i32::from(ai.default_size);
        let mut gap = i32::from(ai.tiles_left_between_rooms);
        for _ in 0..state.room_sites_not_found {
            if size > SMALLEST_ROOM_SIDE * SMALLEST_ROOM_SIDE {
                let side = ((size as f64).sqrt() as i32 - 1).max(SMALLEST_ROOM_SIDE);
                size = side * side;
            } else if gap > 0 {
                gap -= 1;
            }
        }
        let finder = RoomSiteFinder { world: self, kwd, player_id, ai };
        let Some(start) = state.current.or_else(|| self.ai_heart_point(player_id)) else {
            return 0;
        };
        let mut site: Option<RoomSite> = None;
        let mut try_gap = i32::from(ai.tiles_left_between_rooms);
        while site.is_none() && try_gap >= gap {
            site = finder.find(start, state.direction, size, try_gap);
            try_gap -= 1;
        }
        if let Some(site) = site {
            state.room_sites_not_found = 0;
            state.target = Some(site.entrance);
            state.corner = Some(site.corner);
            state.opposite_corner = Some(site.opposite);
            self.set_task(state, KeeperAiTask::DigPath);
            state.next_task = KeeperAiTask::TagRoom;
            return actions - 1;
        }
        let heart = self.ai_heart_point(player_id);
        let preferred = heart.map_or(state.direction, |heart| {
            preferred_direction(state.room_id, heart, self.width, self.height)
        });
        if state.direction == preferred {
            state.direction = (preferred + 1) & 3;
        } else if state.direction == (preferred + 1) & 3 {
            state.direction = (preferred + 3) & 3;
        } else if state.direction == (preferred + 3) & 3 {
            state.direction = (preferred + 2) & 3;
        } else if rng.next_int(100) > 4 {
            state.direction = preferred;
            if let Some(heart) = heart {
                state.current = Some(self.ai_random_room_location(kwd, player_id, heart, rng));
            }
        } else {
            state.room_sites_not_found += 1;
            self.set_task(state, KeeperAiTask::Plan);
        }
        0
    }

    fn ai_room_site_expand(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        room_index: u32,
    ) -> Option<(Point, Point)> {
        let finder = RoomSiteFinder { world: self, kwd, player_id, ai };
        finder.expand(&self.rooms[room_index as usize])
    }

    /// `KeeperAiSystem.digPath`.
    #[allow(clippy::too_many_arguments)]
    fn ai_dig_path(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        tps: i32,
        mut actions: i32,
        rng: &mut JavaRandom,
    ) -> i32 {
        let _ = rng;
        if state.next_task != KeeperAiTask::Plan
            && state.next_task != KeeperAiTask::Finish
            && state.target.is_some_and(|target| {
                i32::from(target.0) < i32::from(ai.build_area_start_x)
                    || i32::from(target.0) > i32::from(ai.build_area_end_x)
                    || i32::from(target.1) < i32::from(ai.build_area_start_y)
                    || i32::from(target.1) > i32::from(ai.build_area_end_y)
            })
        {
            self.set_task(state, KeeperAiTask::Finish);
            state.next_task = KeeperAiTask::Finish;
            return 0;
        }
        while actions > 0 {
            actions -= 1;
            let (Some(current), Some(target)) = (state.current, state.target) else {
                break;
            };
            if current == target {
                self.ai_finish_path(state, tps, true);
                return actions;
            }
            // Тоннель в землю врага останавливается у неё.
            if state.invasion_target_id != 0
                && self.ai_stop_tunnel(kwd, player_id, ai, state)
            {
                self.ai_finish_path(state, tps, true);
                return actions;
            }
            let Some(tile) = self.tile(current.0, current.1).cloned() else {
                self.ai_finish_path(state, tps, false);
                return actions;
            };
            let flags = self
                .terrain(kwd, &tile)
                .map_or(0, |terrain| terrain.flags);
            let water = flags & ok_assets::kwd::terrain::terrain_flag::WATER != 0;
            let lava = flags & ok_assets::kwd::terrain::terrain_flag::LAVA != 0;
            if water || lava {
                let Some(bridge_id) = self.ai_get_bridge(kwd, player_id, water) else {
                    self.ai_finish_path(state, tps, false);
                    return actions;
                };
                if self.is_buildable(kwd, current.0, current.1, player_id, bridge_id) {
                    self.ai_build_tile(kwd, player_id, bridge_id, current);
                    let bridged = self
                        .tile(current.0, current.1)
                        .and_then(|t| t.room_id)
                        .is_some();
                    if bridged && !self.ai_step_on_path(kwd, state) {
                        let reached = !state.wall_following;
                        self.ai_finish_path(state, tps, reached);
                        return actions;
                    }
                }
            } else if flags & ok_assets::kwd::terrain::terrain_flag::TAGGABLE == 0
                || !tile_work::can_damage_tile(
                    self.terrain(kwd, &tile),
                    tile.owner_id,
                    player_id,
                )
            {
                if self.ai_walk_reachable(kwd, player_id, target, current) {
                    state.current = Some(target);
                    self.ai_finish_path(state, tps, true);
                    return actions;
                }
                if !self.ai_step_on_path(kwd, state) {
                    let reached = !state.wall_following;
                    self.ai_finish_path(state, tps, reached);
                    return actions;
                }
            } else if !self.is_selected(current.0, current.1, player_id) {
                self.ai_tag(kwd, player_id, state, current, current, tps);
            }
        }
        0
    }

    fn ai_walk_reachable(&self, kwd: &KwdFile, player_id: u8, from: Point, to: Point) -> bool {
        // `KeeperAiSystem.getWalker(playerId)`: синтетический ходок игрока,
        // а не любое его существо с его же способностями.
        PathFinder::new(self, kwd, ground_walker_navigable(player_id)).is_reachable(from, to)
    }

    fn ai_get_bridge(&self, _kwd: &KwdFile, player_id: u8, water: bool) -> Option<u8> {
        for room_id in [8u8, 17u8] {
            if room_id == 8 && !water {
                continue;
            }
            let discovered = self
                .keeper(player_id)
                .and_then(|keeper| keeper.available_researchable(ResearchableType::Room, i16::from(room_id)))
                .is_some_and(|entity| entity.is_discovered());
            if discovered {
                return Some(room_id);
            }
        }
        None
    }

    /// `KeeperAiSystem.finishPath`.
    fn ai_finish_path(&self, state: &mut KeeperAiState, tps: i32, reached: bool) {
        if !reached {
            self.remember_failed_target(state, tps, state.target);
        }
        state.invasion_target_id = 0;
        state.wall_following = false;
        let next = state.next_task;
        self.set_task(state, next);
        state.next_task = KeeperAiTask::Finish;
    }

    fn ai_terrain_flags(&self, kwd: &KwdFile, p: (i32, i32)) -> u32 {
        let (Ok(x), Ok(y)) = (u16::try_from(p.0), u16::try_from(p.1)) else {
            return ok_assets::kwd::terrain::terrain_flag::SOLID
                | ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE;
        };
        self.tile(x, y)
            .and_then(|t| self.terrain(kwd, t))
            .map_or(
                ok_assets::kwd::terrain::terrain_flag::SOLID
                    | ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE,
                |terrain| terrain.flags,
            )
    }

    fn ai_is_diggable(&self, kwd: &KwdFile, p: (i32, i32)) -> bool {
        let flags = self.ai_terrain_flags(kwd, p);
        flags & ok_assets::kwd::terrain::terrain_flag::SOLID != 0
            && flags & ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE == 0
    }

    fn ai_is_rock(&self, kwd: &KwdFile, p: (i32, i32)) -> bool {
        let flags = self.ai_terrain_flags(kwd, p);
        flags & ok_assets::kwd::terrain::terrain_flag::SOLID != 0
            && flags & ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE != 0
    }

    fn ai_wall_heading(&self, kwd: &KwdFile, pos: Point, heading: usize, wall_on_left: bool) -> i32 {
        for i in -1i32..3 {
            let delta = if wall_on_left { i } else { -i };
            let next = (heading as i32 + delta).rem_euclid(4) as usize;
            let tile = move_point(pos, next);
            let flags = self.ai_terrain_flags(kwd, tile);
            if self.ai_is_diggable(kwd, tile)
                || (flags & ok_assets::kwd::terrain::terrain_flag::SOLID == 0
                    && flags & ok_assets::kwd::terrain::terrain_flag::LAVA == 0)
            {
                return next as i32;
            }
        }
        -1
    }

    fn ai_trace_wall(
        &self,
        kwd: &KwdFile,
        state: &KeeperAiState,
        mut heading: i32,
        wall_on_left: bool,
        tiles_to_dig: i32,
    ) -> (i32, i32) {
        let Some(mut pos_item) = state.current else {
            return (-1, 0);
        };
        let exit = state.wall_exit.expect("wall exit");
        let target = state.target.expect("target");
        let mut dug = 0;
        let mut nearest = i32::MAX;
        let max_steps = 4 * i32::from(self.width) * i32::from(self.height);
        let mut i = 0;
        while pos_item != exit {
            nearest = nearest.min(point_distance_sq(pos_item, target));
            if heading < 0 || i > max_steps {
                return (-1, dug);
            }
            heading = self.ai_wall_heading(kwd, pos_item, heading as usize, wall_on_left);
            if heading < 0 {
                return (-1, dug);
            }
            let (nx, ny) = move_point(pos_item, heading as usize);
            let (Ok(nx), Ok(ny)) = (u16::try_from(nx), u16::try_from(ny)) else {
                return (-1, dug);
            };
            pos_item = (nx, ny);
            if self.ai_is_diggable(kwd, (i32::from(nx), i32::from(ny))) {
                dug += 1;
                if dug > tiles_to_dig {
                    return (nearest.max(1), dug);
                }
            } else if Some(pos_item) == state.wall_start {
                return (-1, dug);
            }
            i += 1;
        }
        (0, dug)
    }

    /// `KeeperAiSystem.stepOnPath`.
    fn ai_step_on_path(&mut self, kwd: &KwdFile, state: &mut KeeperAiState) -> bool {
        let target = state.target.expect("target");
        let mut pos = state.current.expect("current");
        if !state.wall_following {
            let mut heading;
            loop {
                if pos == target {
                    return false;
                }
                heading = heading_between(pos, target);
                let (nx, ny) = move_point(pos, heading);
                pos = match (u16::try_from(nx), u16::try_from(ny)) {
                    (Ok(x), Ok(y)) => (x, y),
                    _ => return false,
                };
                let flags = self.ai_terrain_flags(kwd, (nx, ny));
                if flags & ok_assets::kwd::terrain::terrain_flag::SOLID != 0
                    || flags & ok_assets::kwd::terrain::terrain_flag::WATER != 0
                    || flags & ok_assets::kwd::terrain::terrain_flag::LAVA != 0
                {
                    break;
                }
            }
            if !self.ai_is_rock(kwd, (i32::from(pos.0), i32::from(pos.1))) {
                state.current = Some(pos);
                return true;
            }
            // Выход из скалы по прямой.
            let mut guard = 0;
            while self.ai_is_rock(kwd, (i32::from(pos.0), i32::from(pos.1))) && pos != target {
                let (nx, ny) = move_point(pos, heading_between(pos, target));
                let (Ok(nx), Ok(ny)) = (u16::try_from(nx), u16::try_from(ny)) else {
                    return false;
                };
                pos = (nx, ny);
                guard += 1;
                if guard > 10000 {
                    return false;
                }
            }
            state.wall_following = true;
            state.wall_start = state.current;
            state.wall_exit = Some(pos);
            let left = self.ai_trace_wall(kwd, state, ((heading + 1) & 3) as i32, true, WALL_TILES_TO_DIG);
            state.wall_on_left = false;
            if left.0 >= 0 {
                let right = self.ai_trace_wall(
                    kwd,
                    state,
                    ((heading + 3) & 3) as i32,
                    false,
                    if left.0 == 0 { left.1 } else { WALL_TILES_TO_DIG },
                );
                state.wall_on_left = right.0 < 0 || left.0 < right.0;
            }
            state.wall_heading = (heading + if state.wall_on_left { 1 } else { 3 }) & 3;
            pos = state.current.expect("current");
        }
        let exit = state.wall_exit.expect("wall exit");
        let max_steps = 4 * i32::from(self.width) * i32::from(self.height);
        let mut heading_i = state.wall_heading as i32;
        let mut i = 0;
        while pos != exit {
            heading_i = self.ai_wall_heading(kwd, pos, heading_i as usize, state.wall_on_left);
            if heading_i < 0 || i > max_steps {
                return false;
            }
            let (nx, ny) = move_point(pos, heading_i as usize);
            let (Ok(nx), Ok(ny)) = (u16::try_from(nx), u16::try_from(ny)) else {
                return false;
            };
            pos = (nx, ny);
            if self.ai_is_diggable(kwd, (i32::from(nx), i32::from(ny))) {
                state.current = Some(pos);
                state.wall_heading = heading_i as usize;
                return true;
            }
            if Some(pos) == state.wall_start {
                return false;
            }
            i += 1;
        }
        state.current = Some(pos);
        state.wall_following = false;
        true
    }

    /// Мебель свежепостроенной комнаты (аналог `constructObjects`
    /// для одного инстанса; при загрузке мира идёт общий путь).
    pub(super) fn construct_single_room_furniture(&mut self, kwd: &KwdFile, room_index: u32) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        let Some(room_def) = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .cloned()
        else {
            return;
        };
        if room.room_id == 5 {
            return;
        }
        if room_def.tile_construction == ok_assets::kwd::catalog::TileConstruction::Quad {
            return;
        }
        let mut library = (room.room_id == super::library::LIBRARY_ROOM_ID).then(|| {
            let mut storage = self.libraries.remove(&room_index).unwrap_or_default();
            storage.clear_furniture();
            storage
        });
        let has_floor_objects =
            room_def.objects[0] > 0 || room_def.objects[1] > 0 || room_def.objects[2] > 0;
        let floor_enabled = room_def.flags & room_flag::SPECIAL_TILES != 0
            || room.room_id == super::hatchery::HATCHERY_ROOM_ID;
        if floor_enabled && has_floor_objects {
            let min_x = room.coordinates.iter().map(|p| p.0).min().unwrap_or(0) as i32;
            let min_y = room.coordinates.iter().map(|p| p.1).min().unwrap_or(0) as i32;
            if let Some(matrix) = room.matrix() {
                let layout = super::room_object_layout(room.room_id);
                let mut object_map = vec![vec![false; matrix.height()]; matrix.width()];
                let mut index: i32 = -1;
                for x in 0..matrix.width() {
                    for y in 0..matrix.height() {
                        if !matrix.map[x][y] || !matrix.all_neighbours(x, y) {
                            continue;
                        }
                        let at = |dx: i32, dy: i32| -> bool {
                            let nx = x as i32 + dx;
                            let ny = y as i32 + dy;
                            if nx < 0 || ny < 0 {
                                return false;
                            }
                            object_map
                                .get(nx as usize)
                                .and_then(|column| column.get(ny as usize))
                                .copied()
                                .unwrap_or(false)
                        };
                        let n = at(0, -1);
                        let ne = at(1, -1);
                        let e = at(1, 0);
                        let se = at(1, 1);
                        let s = at(0, 1);
                        let sw = at(-1, 1);
                        let w = at(-1, 0);
                        let nw = at(-1, -1);
                        if layout == super::RoomObjectLayout::AllowDiagonalNeighbourOnly
                            && (n || e || s || w)
                        {
                            continue;
                        }
                        if layout == super::RoomObjectLayout::Isolated
                            && (n || e || s || w || ne || se || sw || nw)
                        {
                            continue;
                        }
                        loop {
                            if index > 1 {
                                index = -1;
                            }
                            index += 1;
                            if room_def.objects[index as usize] != 0 {
                                break;
                            }
                        }
                        object_map[x][y] = true;
                        let object_id = room_def.objects[index as usize];
                        let tile = (
                            (min_x + x as i32) as u16,
                            (min_y + y as i32) as u16,
                        );
                        let furniture_id = self.push_object(super::WorldObject {
                            object_id,
                            owner_id: 0,
                            position: [
                                f32::from(tile.0),
                                super::object_position_y(object_id),
                                f32::from(tile.1),
                            ],
                            rotation: if library.is_some()
                                && object_id == super::library::OBJECT_BOOKCASE_ID
                            {
                                f32::from(tile.1 & 1) * std::f32::consts::PI
                            } else {
                                0.0
                            },
                            additional_mesh: (library.is_some()
                                && object_id == super::library::OBJECT_BOOKCASE_ID)
                            .then(|| {
                                super::get_tile_random(
                                    (i32::from(tile.0), i32::from(tile.1)),
                                    3,
                                ) as u8
                            }),
                            library_item: None,
                            loose_gold: None,
                            loose_gold_max: None,
                            health: super::object_health(kwd, object_id),
                            damage: 0,
                            regeneration: super::object_regeneration(kwd, object_id),
                            regeneration_time: None,
                            decay: None,
                        });
                        if let Some(storage) = &mut library {
                            storage.add_shelf(tile, furniture_id);
                        }
                        if room.room_id == super::hatchery::HATCHERY_ROOM_ID {
                            self.hatcheries
                                .entry(room_index)
                                .or_insert_with(|| super::hatchery::Hatchery {
                                    last_spawn_time: 0.0,
                                    spawned: false,
                                    owner_id: room.owner_id,
                                    used_capacity: 0,
                                    max_capacity: room.coordinates.len() as i32,
                                    coops: Vec::new(),
                                })
                                .coops
                                .push(furniture_id);
                        }
                    }
                }
            }
        }
        // Мебель стен, objects[3..6].
        let mut wall_objects: Vec<u8> = Vec::with_capacity(3);
        for &object_id in &room_def.objects[3..6] {
            if object_id == 0 {
                break;
            }
            wall_objects.push(object_id);
        }
        if !wall_objects.is_empty() {
            for (p, direction) in super::find_wall_furniture_tiles(&room, &room_def) {
                let (wall_x, wall_y) = match direction {
                    super::WallDirection::North => (p.0 as i32, p.1 as i32 + 1),
                    super::WallDirection::East => (p.0 as i32 - 1, p.1 as i32),
                    super::WallDirection::South => (p.0 as i32, p.1 as i32 - 1),
                    super::WallDirection::West => (p.0 as i32 + 1, p.1 as i32),
                };
                let choice =
                    super::get_tile_random((p.0 as i32, p.1 as i32), wall_objects.len() as i32);
                let object_id = wall_objects[choice as usize];
                // Копия `TortureChamberController.constructWallObject`
                // из общего пути мира (см. `world.rs`).
                let is_torture_room =
                    room_def.name.eq_ignore_ascii_case("Torture Chamber");
                let (distance, height_above_floor) = if is_torture_room
                    && object_id == super::OBJECT_TORTURE_WHEEL_ID
                {
                    (super::WALL_WHEEL_DISTANCE, super::WALL_WHEEL_HEIGHT)
                } else if is_torture_room
                    && (object_id == super::OBJECT_TORTURE_COALS_ID
                        || object_id == super::OBJECT_TORTURE_WATER_ID)
                {
                    (super::TROUGH_DISTANCE, 0.0)
                } else {
                    (super::WALL_OBJECT_DISTANCE, 0.0)
                };
                let rotation = direction.angle() + std::f32::consts::PI;
                let furniture_id = self.push_object(super::WorldObject {
                    object_id,
                    owner_id: 0,
                    position: [
                        p.0 as f32 + (wall_x - p.0 as i32) as f32 * distance,
                        super::object_position_y(object_id) + height_above_floor,
                        p.1 as f32 + (wall_y - p.1 as i32) as f32 * distance,
                    ],
                    rotation,
                    additional_mesh: None,
                    library_item: None,
                    loose_gold: None,
                    loose_gold_max: None,
                    health: super::object_health(kwd, object_id),
                    damage: 0,
                    regeneration: super::object_regeneration(kwd, object_id),
                    regeneration_time: None,
                    decay: None,
                });
                if let Some(storage) = &mut library {
                    storage.add_wall_furniture(p, furniture_id);
                }
                if is_torture_room
                    && (object_id == super::OBJECT_TORTURE_COALS_ID
                        || object_id == super::OBJECT_TORTURE_WATER_ID)
                {
                    self.push_object(super::WorldObject {
                        object_id: super::OBJECT_TORTURE_WHEEL_ID,
                        owner_id: 0,
                        position: [
                            p.0 as f32
                                + (wall_x - p.0 as i32) as f32 * super::WALL_WHEEL_DISTANCE,
                            super::object_position_y(super::OBJECT_TORTURE_WHEEL_ID)
                                + super::WALL_WHEEL_HEIGHT,
                            p.1 as f32
                                + (wall_y - p.1 as i32) as f32 * super::WALL_WHEEL_DISTANCE,
                        ],
                        rotation,
                        additional_mesh: None,
                        library_item: None,
                        loose_gold: None,
                        loose_gold_max: None,
                        health: super::object_health(kwd, super::OBJECT_TORTURE_WHEEL_ID),
                        damage: 0,
                        regeneration: super::object_regeneration(
                            kwd,
                            super::OBJECT_TORTURE_WHEEL_ID,
                        ),
                        regeneration_time: None,
                        decay: None,
                    });
                }
            }
        }
        // Дверь и засов тюрьмы.
        if room.room_id == 11 {
            let inside = room.inside_coordinates();
            for &(x, y) in &room.coordinates {
                if inside.contains(&(x, y + 1)) {
                    for object_id in [super::OBJECT_PRISON_DOOR_ID, super::OBJECT_PRISON_DOORBAR_ID] {
                        self.push_object(super::WorldObject {
                            object_id,
                            owner_id: room.owner_id,
                            position: [x as f32, super::object_position_y(object_id), y as f32],
                            rotation: 0.0,
                            additional_mesh: None,
                            library_item: None,
                            loose_gold: None,
                            loose_gold_max: None,
                            health: super::object_health(kwd, object_id),
                            damage: 0,
                            regeneration: super::object_regeneration(kwd, object_id),
                            regeneration_time: None,
                            decay: None,
                        });
                    }
                    break;
                }
            }
        }
        if let Some(library) = library {
            self.libraries.insert(room_index, library);
        }
        if room.room_id == CASINO_ROOM_ID_CONST {
            self.construct_casino_room(kwd, room_index);
        }
        // Свежепостроенное Кладбище сразу получает склепы, как при
        // загрузке мира (`GraveyardController.constructObjects`).
        if super::graveyard::is_graveyard_room(kwd, &room) {
            self.construct_one_graveyard_crypts(kwd, room_index);
        }
        // Порт `TortureChamberController.construct`: после (пере)стройки
        // Пыточной мебель новая — `RoomTortureeControl.refreshDevices`
        // укладывает жертв с исчезнувшими устройствами заново сразу,
        // а не в такт пыток.
        if Self::is_torture_room(kwd, &room) {
            self.refresh_devices(kwd);
        }
    }

    /// Регистрация хранилищ свежепостроенной комнаты.
    pub(super) fn register_built_room(&mut self, kwd: &KwdFile, room_index: u32) {
        self.register_built_room_with(kwd, room_index, true);
    }

    /// `add_gold_capacity` ложно при перезагрузке комнаты после продажи/
    /// разрушения: там вместимость золота возвращает `restoreGoldCapacity`.
    pub(super) fn register_built_room_with(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        add_gold_capacity: bool,
    ) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        if room.room_id == super::lair::LAIR_ROOM_ID {
            self.register_lair_room(room_index);
        }
        if self.is_treasury(kwd, room_index) {
            self.register_treasury_room(kwd, room_index, add_gold_capacity);
        }
        if room.room_id == super::hatchery::HATCHERY_ROOM_ID {
            self.register_hatchery_room(room_index);
        }
        self.register_library_room(room_index);
        self.register_workshop_room(kwd, room_index);
    }
}

const CASINO_ROOM_ID_CONST: u8 = 15;

fn heading_between(from: Point, to: Point) -> usize {
    heading(from, to)
}

fn is_core_room(room_id: u8) -> bool {
    room_id <= 5
}

fn preferred_direction(room_id: u8, heart: Point, width: u16, height: u16) -> usize {
    let dx = i32::from(heart.0) - i32::from(width) / 2;
    let dy = i32::from(heart.1) - i32::from(height) / 2;
    let direction = if dy.abs() < dx.abs() {
        if dx < 1 { 1 } else { 3 }
    } else if dy > 0 {
        2
    } else {
        0
    };
    if is_core_room(room_id) {
        direction
    } else {
        (direction + 2) & 3
    }
}

/// `KeeperAiSystem.getSpiralTile`.
fn spiral_tile(centre: Point, index: i32) -> (i32, i32) {
    let mut x = i32::from(centre.0);
    let mut y = i32::from(centre.1);
    let mut dx = 0i32;
    let mut dy = 1i32;
    let mut side_x = 1i32;
    let mut side_y = 1i32;
    let mut vertical = true;
    if index > 0 {
        x += 1;
    }
    for _ in 1..index {
        if vertical {
            y += dy;
            side_y -= 1;
            if side_y == 0 {
                side_x += 1;
                side_y = side_x;
                dx = -dy;
                vertical = false;
            }
        } else {
            x += dx;
            side_x -= 1;
            if side_x == 0 {
                side_x = side_y;
                dy = dx;
                vertical = true;
            }
        }
    }
    (x, y)
}

/// `KeeperAiRoomSiteFinder` (поиск места и расширение).
struct RoomSiteFinder<'a> {
    world: &'a World,
    kwd: &'a KwdFile,
    player_id: u8,
    ai: &'a Ai,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RoomSite {
    entrance: Point,
    corner: Point,
    opposite: Point,
}

impl<'a> RoomSiteFinder<'a> {
    fn is_tagged(&self, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return false;
        };
        self.world.is_selected(x, y, self.player_id)
    }

    fn is_room(&self, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return false;
        };
        self.world.tile(x, y).and_then(|t| t.room_id).is_some()
    }

    fn is_taggable(&self, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return false;
        };
        self.world.is_taggable_tile(self.kwd, x, y)
    }

    fn terrain_flags(&self, x: i32, y: i32) -> u32 {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return ok_assets::kwd::terrain::terrain_flag::SOLID
                | ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE;
        };
        self.world
            .tile(x, y)
            .and_then(|t| self.world.terrain(self.kwd, t))
            .map_or(
                ok_assets::kwd::terrain::terrain_flag::SOLID
                    | ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE,
                |terrain| terrain.flags,
            )
    }

    fn is_blocked(&self, x: i32, y: i32) -> bool {
        let flags = self.terrain_flags(x, y);
        flags & ok_assets::kwd::terrain::terrain_flag::SOLID != 0
            && flags & ok_assets::kwd::terrain::terrain_flag::TAGGABLE == 0
    }

    fn is_free(&self, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return false;
        };
        let Some(tile) = self.world.tile(x, y) else {
            return false;
        };
        let taggable = self.is_taggable(x as i32, y as i32);
        let converts = self
            .world
            .terrain(self.kwd, tile)
            .is_some_and(tile_work::converts_at_full_health);
        taggable || converts || (tile.owner_id == self.player_id && tile.room_id.is_none())
    }

    fn is_open(&self, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return false;
        };
        self.world.is_selected(x, y, self.player_id)
            || self.terrain_flags(x as i32, y as i32)
                & ok_assets::kwd::terrain::terrain_flag::SOLID
                == 0
    }

    fn is_too_open(&self, open: i32, border: i32, gap: i32) -> bool {
        gap > 0 && border > 0 && open * 100 / border > i32::from(self.ai.openness)
    }

    fn in_build_area(&self, x: i32, y: i32) -> bool {
        x >= i32::from(self.ai.build_area_start_x)
            && x <= i32::from(self.ai.build_area_end_x)
            && y >= i32::from(self.ai.build_area_start_y)
            && y <= i32::from(self.ai.build_area_end_y)
    }

    fn find(&self, start: Point, direction: usize, size: i32, gap: i32) -> Option<RoomSite> {
        let side = (size as f64).sqrt() as i32;
        const DIRS: [[i32; 4]; 4] = [[0, -1, 1, -1], [-1, 0, -1, 1], [0, 1, -1, 1], [1, 0, 1, -1]];
        let [dx, dy, step_x, step_y] = DIRS[direction];
        let mut x = i32::from(start.0);
        let mut y = i32::from(start.1);
        let mut steps = side * 2;
        while steps != 0 && (self.is_tagged(x, y) || self.is_room(x, y)) {
            steps -= 1;
            x += dx;
            y += dy;
        }
        if steps == 0 || self.is_blocked(x, y) {
            return None;
        }
        for _ in 0..gap {
            x += dx;
            y += dy;
            if self.is_blocked(x, y) {
                return None;
            }
        }
        let entrance = (x as u16, y as u16);
        x += dy * (side / 2);
        y += dx * (side / 2);
        for row in 0..side {
            for column in 0..side {
                if !self.is_free(x + column * step_x, y + row * step_y) {
                    return None;
                }
            }
        }
        let mut open = 0;
        for i in 0..side {
            if self.is_open(x - step_x, y + i * step_y) {
                open += 1;
            }
            if self.is_open(x + side * step_x, y + i * step_y) {
                open += 1;
            }
        }
        for i in -1..=side {
            if self.is_open(x + i * step_x, y - step_y) {
                open += 1;
            }
            if self.is_open(x + i * step_x, y + side * step_y) {
                open += 1;
            }
        }
        if self.is_too_open(open, side * 4 + 4, gap) {
            return None;
        }
        let mut width = side;
        let mut height = side;
        if size > side * side {
            let mut extra_open = 0;
            for i in 0..side {
                let (row_x, row_y) = if dx == 0 {
                    (x + i * step_x, y + side * step_y)
                } else {
                    (x + side * step_x, y + i * step_y)
                };
                if self.is_tagged(row_x, row_y) || !self.is_taggable(row_x, row_y) {
                    return None;
                }
                if self.is_open(row_x + if dx == 0 { 0 } else { step_x }, row_y + if dx == 0 { step_y } else { 0 }) {
                    extra_open += 1;
                }
            }
            if self.is_too_open(extra_open, side, gap) {
                return None;
            }
            if gap > 0 {
                if dx == 0 {
                    height += 1;
                } else {
                    width += 1;
                }
            }
        }
        if !self.in_build_area(x, y) || !self.in_build_area(x + step_x * width, y + step_y * height) {
            return None;
        }
        Some(RoomSite {
            entrance,
            corner: (x as u16, y as u16),
            opposite: (
                (x + step_x * (width - 1)) as u16,
                (y + step_y * (height - 1)) as u16,
            ),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn can_grow(
        &self,
        mut x: i32,
        mut y: i32,
        step_x: i32,
        step_y: i32,
        tiles: i32,
        out_x: i32,
        out_y: i32,
    ) -> bool {
        let mut gap = false;
        for _ in 0..tiles {
            let (Ok(tx), Ok(ty)) = (u16::try_from(x), u16::try_from(y)) else {
                return false;
            };
            let Some(tile) = self.world.tile(tx, ty) else {
                return false;
            };
            let behind_exists = u16::try_from(x + out_x)
                .ok()
                .zip(u16::try_from(y + out_y).ok())
                .is_some_and(|(bx, by)| self.world.tile(bx, by).is_some());
            if !behind_exists {
                return false;
            }
            let ok = if self.is_taggable(x, y) {
                !self
                    .world
                    .terrain(self.kwd, tile)
                    .is_some_and(|terrain| {
                        terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE)
                    })
            } else {
                tile.owner_id == self.player_id && tile.room_id.is_none()
            };
            if !ok {
                return false;
            }
            if self.is_tagged(x + out_x, y + out_y) || !self.is_taggable(x + out_x, y + out_y) {
                if gap {
                    return false;
                }
                gap = true;
            }
            x += step_x;
            y += step_y;
        }
        true
    }

    fn expand(&self, room: &super::RoomInstance) -> Option<(Point, Point)> {
        let first = *room.coordinates.first()?;
        let (mut min, mut max) = (first, first);
        for &p in &room.coordinates {
            if i32::from(p.0) + i32::from(p.1) < i32::from(min.0) + i32::from(min.1) {
                min = p;
            }
            if i32::from(p.0) + i32::from(p.1) > i32::from(max.0) + i32::from(max.1) {
                max = p;
            }
        }
        let min_y = if self.can_grow(
            i32::from(min.0),
            i32::from(min.1) - 1,
            1,
            0,
            i32::from(max.0) - i32::from(min.0),
            0,
            -1,
        ) {
            min.1 - 1
        } else {
            min.1
        };
        let max_y = if self.can_grow(
            i32::from(min.0),
            i32::from(max.1) + 1,
            1,
            0,
            i32::from(max.0) - i32::from(min.0),
            0,
            1,
        ) {
            max.1 + 1
        } else {
            max.1
        };
        let min_x = if self.can_grow(
            i32::from(min.0) - 1,
            i32::from(min_y),
            0,
            1,
            i32::from(max_y) - i32::from(min_y),
            -1,
            0,
        ) {
            min.0 - 1
        } else {
            min.0
        };
        let max_x = if self.can_grow(
            i32::from(max.0) + 1,
            i32::from(min_y),
            0,
            1,
            i32::from(max_y) - i32::from(min_y),
            1,
            0,
        ) {
            max.0 + 1
        } else {
            max.0
        };
        if min_x == min.0 && min_y == min.1 && max_x == max.0 && max_y == max.1 {
            return None;
        }
        Some(((min_x, min_y), (max_x, max_y)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room, TileConstruction};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    fn fixture() -> (KwdFile, World) {
        // 14x10: стена скалы x=6..13 (копаемая), слева своя земля;
        // комната Сердца 5x5 в (1..=5, 1..=5).
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                name: "Test".to_string(),
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 14,
                height: 10,
                tiles: (0..10)
                    .flat_map(|y| {
                        (0..14).map(move |x| Tile {
                            terrain_id: if (1..=5).contains(&x) && (1..=5).contains(&y) {
                                5
                            } else if x >= 6 {
                                3
                            } else {
                                1
                            },
                            player_id: if x <= 5 { 4 } else { 0 },
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (3, terrain_flag::SOLID | terrain_flag::TAGGABLE),
                    (5, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| {
                    (
                        id,
                        Terrain {
                            terrain_id: id,
                            flags,
                            max_health: 100,
                            starting_health: 100,
                            gold_value: if id == 3 { 100 } else { 0 },
                            ..Terrain::default()
                        },
                    )
                })
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [Room {
                    room_id: 5,
                    terrain_id: 5,
                    name: "Dungeon Heart".to_string(),
                    tile_construction: TileConstruction::FiveByFiveRotated,
                    flags: room_flag::SPECIAL_TILES,
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            rooms: Some(
                [(
                    5,
                    Room {
                        room_id: 5,
                        terrain_id: 5,
                        name: "Dungeon Heart".to_string(),
                        tile_construction: TileConstruction::FiveByFiveRotated,
                        ..Room::default()
                    },
                )]
                .into(),
            ),
            players: Some(
                [(
                    4,
                    ok_assets::kwd::catalog::Player {
                        player_id: 4,
                        ai: true,
                        ai_attributes: Ai {
                            ai_type: ok_assets::kwd::catalog::AiType::MasterKeeper,
                            speed: 1,
                            default_size: 25,
                            imps_to_tiles_ratio: 15,
                            maximum_number_of_imps: 20,
                            mine_gold_until_gold_held_is_greater_than: 9000,
                            openness: 50,
                            build_area_end_x: 13,
                            build_area_end_y: 9,
                            ..Ai::default()
                        },
                        ..ok_assets::kwd::catalog::Player::default()
                    },
                )]
                .into(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[4]).expect("world");
        (kwd, world)
    }

    #[test]
    fn computer_player_setting_skips_keeper_ai_without_removing_the_keeper() {
        let (mut kwd, enabled) = fixture();
        assert!(enabled.keeper_ai.contains_key(&4));
        let mut disabled = World::new_with_keeper_ai(&kwd, &[4], false).unwrap();
        assert!(disabled.keeper(4).is_some());
        disabled.tick_keeper_ai(&kwd);
        assert!(disabled.keeper_ai.is_empty());
        assert!(disabled.keeper_ai_attrs.is_empty());

        use ok_assets::kwd::catalog::Player;
        kwd.players.as_mut().unwrap().insert(3, Player { player_id: 3, ..Player::default() });
        let enabled = World::skirmish(&kwd, "4:1").unwrap();
        let disabled = World::skirmish_with_keeper_ai(&kwd, "4:1", false).unwrap();
        assert!(enabled.keeper_ai.contains_key(&4));
        assert!(disabled.keeper(4).unwrap().is_ai());
        assert!(disabled.keeper_ai.is_empty());
        assert_eq!(
            disabled.keeper(4).unwrap().mana(), 0,
            "disabling KeeperAiSystem also suppresses preset starting mana",
        );
    }

    #[test]
    fn skirmish_respects_lobby_selection() {
        use ok_assets::kwd::catalog::{Player, AiType};
        let (mut kwd, _) = fixture();
        // Невыбранный игрок теряет землю. В тестовом каталоге порода имеет id 3.
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&1).unwrap().destroyed_type_terrain_id = 3;
        kwd.players.as_mut().unwrap().insert(3, Player { player_id: 3, ai: true, ..Player::default() });
        let game = World::skirmish(&kwd, "4:1").unwrap();
        assert!(game.keeper(4).unwrap().is_ai());
        assert_eq!(game.keeper(4).unwrap().ai_type(), AiType::Conqueror);
        assert!(!game.keeper_ai.contains_key(&3));
        assert!(game.keeper_ai.contains_key(&4));
        let solo = World::skirmish(&kwd, "").unwrap();
        assert!(!solo.players.contains(&4));
        assert_eq!(solo.tile(0, 0).unwrap().terrain_id, 3);
        assert_eq!(game.tile(0, 0).unwrap().terrain_id, 1);
        assert!(World::skirmish(&kwd, "3:0").is_none());
    }

    #[test]
    fn ai_build_tile_charges_once_per_slab_and_extends_one_treasury() {
        use ok_assets::kwd::variables::{MiscType, MiscVariable};

        let (mut kwd, _) = fixture();
        const TREASURY: u8 = 1;
        const TREASURY_TERRAIN: u8 = 7;
        kwd.terrain_tiles.as_mut().unwrap().insert(TREASURY_TERRAIN, Terrain {
            terrain_id: TREASURY_TERRAIN,
            flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
            ..Terrain::default()
        });
        let room = Room {
            room_id: TREASURY,
            terrain_id: TREASURY_TERRAIN,
            name: "Treasury".to_owned(),
            tile_construction: TileConstruction::Normal,
            flags: room_flag::BUILDABLE | room_flag::PLACEABLE_ON_LAND,
            cost: 100,
            ..Room::default()
        };
        kwd.rooms.as_mut().unwrap().insert(TREASURY, room.clone());
        kwd.rooms_by_terrain_id.as_mut().unwrap().insert(TREASURY_TERRAIN, room);
        for (setting, value) in [
            (MiscType::MaxGoldPerDungeonHeartTile, 1000.0),
            (MiscType::MaxGoldPerTreasuryTile, 1000.0),
        ] {
            let variable_id = setting.value();
            kwd.vars.variables.insert(variable_id, MiscVariable {
                variable_id,
                value,
                ..MiscVariable::default()
            });
        }
        let mut world = World::new(&kwd, &[4]).unwrap();
        let initial_capacity = world.gold_max(4);
        assert_eq!(world.add_gold(&kwd, 4, None, 1000), 0);

        world.ai_build_tile(&kwd, 4, TREASURY, (1, 6));
        let index = world.tile(1, 6).unwrap().room_id.unwrap();
        assert_eq!(world.keeper(4).unwrap().gold(), 900);
        world.ai_build_tile(&kwd, 4, TREASURY, (2, 6));

        assert_eq!(world.tile(2, 6).unwrap().room_id, Some(index));
        assert_eq!(world.room_type_count(4, TREASURY), 1);
        assert_eq!(world.treasury(index).unwrap().max_capacity(), 2000);
        assert_eq!(world.gold_max(4), initial_capacity + 2000);
        assert_eq!(world.keeper(4).unwrap().gold(), 800);
    }

    #[test]
    fn preset_master_keeper_values() {
        let (kwd, _world) = fixture();
        let ai = ai_preset(&kwd, 0, "Test");
        assert_eq!(ai.default_size, 25);
        assert_eq!(ai.speed, 1);
        assert_eq!(ai.maximum_number_of_imps, 20);
        assert_eq!(ai.starting_mana, 100);
        // Spiral переопределяет MASTER_KEEPER в CONQUEROR (тип 1).
        let spiral = ai_preset(&kwd, 0, "Spiral");
        assert_eq!(spiral.maximum_number_of_imps, 15);
        assert_eq!(spiral.default_size, 16);
    }

    #[test]
    fn site_finder_finds_rock_square_east() {
        let (kwd, world) = fixture();
        let ai = world.keeper_ai_attrs[&4].clone();
        let finder = RoomSiteFinder { world: &world, kwd: &kwd, player_id: 4, ai: &ai };
        // Из Сердца (3,3) на восток, размер 9 (3x3), зазор 1:
        // выход из комнат до x=6, зазор до x=7, квадрат в скале.
        let site = finder.find((3, 3), 3, 9, 1).expect("site");
        assert_eq!(site.corner.0, 7);
        assert_eq!(site.corner.1, 4);
    }

    #[test]
    fn ai_tags_and_digs_path_toward_site() {
        let (kwd, mut world) = fixture();
        // Броски ИИ теперь из `utils_random`; этот тест настраивает его посевом.
        world.set_utils_random_seed(11);
        for _tick in 0..40 {
            world.tick_keeper_ai(&kwd);
        }
        let state = &world.keeper_ai[&4];
        // ИИ выбрал комнату из порядка строительства и работает над ней:
        // задача не PLAN, либо тайлы помечены, либо комната построена.
        let built = world.rooms.iter().any(|room| room.owner_id == 4 && room.room_id != 5);
        let tagged_any = (0..14u16).any(|x| world.is_selected(x, 3, 4));
        assert!(state.task != KeeperAiTask::Plan || tagged_any || built);
    }

    /// `RoomWanted`: просьба существ становится в очередь ИИ и дополнительно
    /// публикуется адресату игровым событием (расширение порта: в Java
    /// `GameEventType` для неё нет, это внутреннее событие `EventBus`).
    /// Субъект — тип комнаты из `ROOMS_WANTED` (логово — 2), у
    /// некартируемого вида — 0.
    #[test]
    fn room_wanted_queues_for_ai_and_emits_game_event() {
        let (_kwd, mut world) = fixture();
        world.take_game_events();
        world.publish_room_wanted(4, WANTED_LAIR);
        let queue = world.room_wanted.get(&4).expect("room wanted queue");
        assert_eq!(queue.as_slice(), &[WANTED_LAIR]);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::RoomWanted);
        assert_eq!(events[0].player, Some(4));
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Room));
        assert_eq!(events[0].subject_id, 2);

        world.publish_room_wanted(4, u8::MAX);
        let queue = world.room_wanted.get(&4).expect("room wanted queue");
        assert_eq!(queue.as_slice(), &[WANTED_LAIR, u8::MAX]);
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::RoomWanted);
        assert_eq!(events[0].player, Some(4));
        assert_eq!(events[0].subject_id, 0, "вид просьбы вне ROOMS_WANTED не картируется");
    }

    /// Свежепостроенное ИИ Кладбище сразу получает склепы от
    /// `construct_single_room_furniture` (M7): убираем склепы
    /// загрузки мира и строим мебель заново прямым вызовом.
    #[test]
    fn built_graveyard_gets_crypts_from_single_room_construction() {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if (7..=11).contains(&x) && (1..=5).contains(&y) {
                                14
                            } else {
                                1
                            },
                            player_id: 4,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (14, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| {
                    (
                        id,
                        Terrain { terrain_id: id, flags, ..Terrain::default() },
                    )
                })
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [Room {
                    room_id: 14,
                    terrain_id: 14,
                    name: "Graveyard".to_string(),
                    tile_construction: TileConstruction::Normal,
                    flags: room_flag::SPECIAL_TILES,
                    objects: [66, 0, 0, 0, 0, 0, 0, 0],
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[4]).expect("world");
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 14)
            .expect("graveyard") as u32;
        // Склепы загрузки мира долой: дальше только прямой путь ИИ.
        let loaded_crypts: Vec<WorldObjectId> = world
            .objects()
            .filter(|(_, object)| object.object_id == 75)
            .map(|(id, _)| id)
            .collect();
        assert_eq!(loaded_crypts.len(), 2, "25 тайлов — 2 склепа");
        for id in loaded_crypts {
            world.objects[id.0] = None;
        }

        world.construct_single_room_furniture(&kwd, room_index);

        let crypt_tiles: Vec<(u16, u16)> = world
            .objects()
            .filter(|(_, object)| object.object_id == 75)
            .filter_map(|(_, object)| {
                position_tile([object.position[0], object.position[2]])
            })
            .collect();
        assert_eq!(crypt_tiles.len(), 2, "склепы построены прямым вызовом");
        let floor_on_crypt = world.objects().any(|(_, object)| {
            object.object_id == 66
                && position_tile([object.position[0], object.position[2]])
                    .is_some_and(|tile| crypt_tiles.contains(&tile))
        });
        assert!(!floor_on_crypt, "мебель пола на тайлах склепов убрана");
    }
}
