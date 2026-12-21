//! Порт `TriggerControl`, `TriggerLoader`, `TriggerGenericData`,
//! `TriggerActionData` и `TriggerData` (`toniarts.openkeeper.game.trigger`).
//!
//! Движок обходит дерево триггеров уровня 1:1 с Java:
//! `TriggerControl.java:95-138` (`updateControl`), `:140-200` (`isActive`),
//! `:202-354` (`doAction`), `PlayerTriggerControl.java:128-327`
//! (условия игрока), `:339-511` (действия игрока) и
//! `TriggerLoader.java:39-92` (построение дерева по `id`/`idNext`/`idChild`).
//!
//! `repeatTimes = 255` означает «всегда»; отработавшие действия удаляются.
//!
//! Условия:
//! - уровень: `FLAG`, `TIMER`, `LEVEL_TIME`; `LEVEL_CREATURES`,
//!   `LEVEL_PAY_DAY` и `LEVEL_PLAYED` всегда false, как в Java
//!   (`TriggerControl.java:183-188`);
//! - игрок: `PLAYER_GOLD`, `PLAYER_GOLD_MINED`, `PLAYER_MANA`,
//!   `PLAYER_CREATURES`, `PLAYER_ANGRY_CREATURES`, `PLAYER_ROOMS`,
//!   `PLAYER_ROOM_SLABS`, `PLAYER_ROOM_FURNITURE`, `PLAYER_KEEPER_SPELL`,
//!   `PLAYER_KILLED`; двери и ловушки учитываются по состоянию постройки.
//!
//! Условия-события игрока: `PLAYER_CREATURE_SLAPPED`, `PLAYER_CREATURE_PICKED_UP`
//! и `PLAYER_CREATURE_DROPPED` читают `PlayerStatsControl`
//! (`PlayerTriggerControl.java:257-291`), который пополняют события руки.
//! Breach-условия опросом всегда false; ветви запускают колбэки `World`
//! (`onDungeonBreached`/`onEnemyBreached`, `PlayerTriggerControl.java:93-126`).
//!
//! Такт идёт как `GameController.processTick`: уровень, Party, Creature,
//! Object, Door, ActionPoint, игроки. Авторский `playerId == 0` везде, где
//! Java зовёт `getPlayer/getPlayerController`, означает KEEPER1
//! (`TriggerControl.java:370-384`); `PLAYER_KILLED` с 0 — «кем угодно».
//!
//! Действия: `SET_OBJECTIVE`, `FLAG`, `INITIALIZE_TIMER`, `SET_TIME_LIMIT`,
//! `DISPLAY_TEXT_STRING`, `PLAY_SPEECH`, `ALTER_TERRAIN_TYPE`,
//! `CHANGE_ROOM_OWNER`, `MAKE_HUNGRY`, `SHOW_HEALTH_FLOWER`, `SET_FIGHT_FLAG`,
//! `SET_ALLIANCE`, `CREATE_CREATURE`, `GENERATE_CREATURE`,
//! `CREATE_HERO_PARTY` (`world/hero_parties.rs`), `MAKE` (комнаты,
//! существа и заклинания; двери и ловушки у Java пустые),
//! `SET_PORTAL_STATUS`, `WIN_GAME`/`LOSE_GAME` (`Keeper::claim_result_with`),
//! `ATTACH_PORTAL_GEM`, `MAKE_OBJECTIVE` (только событие), мировая часть
//! `FLASH_ACTION_POINT`/`REVEAL_ACTION_POINT`, камерные события для рендера
//! (`FLASH_BUTTON`, `FOLLOW_CAMERA_PATH`, `ZOOM_TO*`, `ROTATE_*`,
//! `DISPLAY_OBJECTIVE`, `SET_WIDESCREEN_MODE`), а также пустые в
//! Java `ALTER_SPEED`/`REMOVE_FROM_MAP`/`SET_SLAPS_LIMIT`/`COLLAPSE_HERO_GATE`.
//! Остальные — явные TODO с точной строкой Java.
//!
//! Условия используют снимок мира, который обновляется после действий
//! триггеров; ветви пролома выполняются синхронно до замены тайла.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::things::Thing;
#[cfg(test)]
use ok_assets::kwd::things::objective;
use ok_assets::kwd::triggers::{
    action_type, comparison_type, target_type, Trigger, UserData,
};
use ok_assets::kwd::KwdFile;

use crate::game_timer::GameTimer;
use crate::keeper::{Keeper, GOOD_PLAYER_ID, KEEPER1_ID};
use crate::movement::position_tile;
use crate::researchable::{ResearchableEntity, ResearchableType};
use crate::player_stats::PlayerStatsControl;
use crate::world::{
    AiState, CreatureCondition, GameEvent, GameEventEntity, GameEventListener, GameEventListenerRef,
    GameEventType, SpawnKind, WorldActionPoint, WorldCreatureId, WorldDoorId, WorldObjectId,
    NEUTRAL_PLAYER_ID,
};
use crate::World;

/// `TriggerControl.LEVEL_SCORE_FLAG_ID`: `targetId` == 128 — счёт уровня.
pub const LEVEL_SCORE_FLAG_ID: u16 = 128;
/// `TriggerControl.TIME_LIMIT_TIMER_ID`: `targetId`/`timerId` == 16 — лимит.
pub const TIME_LIMIT_TIMER_ID: u16 = 16;
/// `TriggerGenericData.repeatTimes`: 255 = повторять всегда.
pub const REPEAT_ALWAYS: u8 = 255;

/// Порт `TriggerControl.getPlayer(short)` / `getPlayerController(short)`
/// (`TriggerControl.java:370-384`): авторский `playerId == 0` означает
/// текущего (KEEPER1) игрока. Не применяется к `isKilledBy(0)` (там 0 —
/// «кем угодно») и к прямым id вроде `createAlliance`.
fn player_id_or_keeper1(player_id: u8) -> u8 {
    if player_id == 0 {
        KEEPER1_ID as u8
    } else {
        player_id
    }
}

/// `GameController.LevelInfo.LEVEL_FLAG_MAX_COUNT`.
const LEVEL_FLAG_MAX_COUNT: usize = 128;
/// `GameController.LevelInfo.LEVEL_TIMER_MAX_COUNT`.
const LEVEL_TIMER_MAX_COUNT: usize = 16;

/// `TriggerAction.FlagTargetValueActionType`: биты поля `flag`.
mod flag_action_type {
    #[allow(dead_code)] // `VALUE` читается только описанием операции в Java.
    pub const VALUE: u32 = 0x002;
    pub const TARGET: u32 = 0x004;
    pub const EQUAL: u32 = 0x008;
    pub const PLUS: u32 = 0x010;
    pub const MINUS: u32 = 0x020;
}

/// Наблюдаемое действие триггера. В Java это вызовы `PlayerService` /
/// контроллеров; в каркасе они складываются в очередь событий.
#[derive(Debug, Clone, PartialEq)]
pub enum TriggerEvent {
    /// `SET_OBJECTIVE` (`CreatureTriggerControl.java:195-208`).
    SetObjective {
        player_id: u8,
        job_type: u8,
        action_point_id: u32,
        trigger_id: u16,
    },
    /// `DISPLAY_TEXT_STRING` (`PlayerTriggerControl.java:484-489`).
    DisplayTextString { player_id: u8, text_id: u32, trigger_id: u16 },
    /// `PLAY_SPEECH` (`PlayerTriggerControl.java:473-482`).
    PlaySpeech {
        player_id: u8,
        speech_id: u32,
        show_text: bool,
        introduction: bool,
        path_id: u16,
        trigger_id: u16,
    },
    /// `SHOW_HEALTH_FLOWER` (`CreatureTriggerControl.java:168-173`):
    /// `PlayerService.showUnitFlower(entityId, value, playerId)` — цветок
    /// здоровья/уровня над существом на `value` секунд.
    ShowHealthFlower {
        creature_id: WorldCreatureId,
        value: u32,
        player_id: u8,
        trigger_id: u16,
    },
    /// `SET_ALLIANCE` (`TriggerControl.java:288-297`):
    /// `gameController.createAlliance/breakAlliance`.
    SetAlliance {
        player_one_id: u8,
        player_two_id: u8,
        /// `available == 0` — создать союз, иначе разорвать.
        create: bool,
        trigger_id: u16,
    },
    /// `MAKE_OBJECTIVE` (`CreatureTriggerControl.java:212-230` +
    /// `PlayerTriggerControl.java:401-408`): `target_id` 0 = Off, 1 = Kill,
    /// 2 = Imprison, 3 = Convert (`ObjectiveType` у Java). Хранилища
    /// объектива на существе в порте нет (`creatures.rs`), поэтому событие —
    /// единственный носитель; цветок `setPlayerObjective` — работа рендера.
    MakeObjective {
        player_id: u8,
        target_id: u16,
        creature_id: Option<WorldCreatureId>,
        trigger_id: u16,
    },
    /// `FLASH_BUTTON` (`PlayerTriggerControl.java:373-386`): мигание кнопки
    /// GUI (`playerService.flashButton`). Рендер-потребитель.
    FlashButton {
        button_type: u32,
        target_id: u16,
        available: bool,
        value: u32,
        player_id: u8,
        trigger_id: u16,
    },
    /// `FOLLOW_CAMERA_PATH` (`PlayerTriggerControl.java:388-397`):
    /// `playerService.doTransition(pathId, ActionPointToVector3f(ap), playerId)`.
    FollowCameraPath {
        path_id: u16,
        action_point_id: u32,
        /// Центр AP в тайловых координатах (`WorldUtils.ActionPointToVector3f`).
        position: [f32; 2],
        player_id: u8,
        trigger_id: u16,
    },
    /// `ZOOM_TO_ACTION_POINT` (`PlayerTriggerControl.java:430-435` -> `zoomToAP`).
    ZoomToActionPoint {
        action_point_id: u32,
        position: [f32; 2],
        player_id: u8,
        trigger_id: u16,
    },
    /// `ROTATE_AROUND_ACTION_POINT` (`PlayerTriggerControl.java:437-449`).
    RotateAroundActionPoint {
        action_point_id: u32,
        position: [f32; 2],
        relative: bool,
        angle: u32,
        time: u32,
        player_id: u8,
        trigger_id: u16,
    },
    /// `DISPLAY_OBJECTIVE` (`PlayerTriggerControl.java:451-458`): Java только
    /// зумится на AP (`zoomToAP`); показ текста — TODO оригинала.
    DisplayObjective {
        objective_id: u32,
        action_point_id: u32,
        /// Центр AP, если точка найдена и хранитель не вселён.
        position: Option<[f32; 2]>,
        player_id: u8,
        trigger_id: u16,
    },
    /// `SET_WIDESCREEN_MODE` (`PlayerTriggerControl.java:473-479`).
    SetWidescreenMode {
        available: bool,
        player_id: u8,
        trigger_id: u16,
    },
    /// `ZOOM_TO` (`CreatureTriggerControl.java:186-193`):
    /// `playerService.zoomViewToEntity(entityId, playerId)`.
    ZoomToCreature {
        creature_id: WorldCreatureId,
        player_id: u8,
        trigger_id: u16,
    },
}

/// Порт `GameController.LevelInfo`: флаги, таймеры, лимит и счёт уровня.
#[derive(Debug, Clone)]
pub struct TriggerState {
    pressed: Vec<(u8, u16, u16)>,
    // None: офлайн-прогон, все адресаты, нет клиента для подтверждения камеры.
    local_player: Option<u8>,
    in_transition: bool,
    transition_epoch:u64,
    flags: Vec<i32>,
    timers: Vec<GameTimer>,
    /// `LevelInfo.timeLimit`: `None` — лимит не задан. Миллисекунды? Нет —
    /// секунды, как `Float` в Java.
    pub time_limit: Option<f32>,
    /// `LevelInfo.levelScore` (флаг 128).
    pub level_score: i32,
}

impl Default for TriggerState {
    fn default() -> Self {
        Self {
            local_player: None,
            pressed: Vec::new(),
            in_transition: false,
            transition_epoch:0,
            flags: vec![0; LEVEL_FLAG_MAX_COUNT],
            timers: (0..LEVEL_TIMER_MAX_COUNT).map(|_| GameTimer::new()).collect(),
            time_limit: None,
            level_score: 0,
        }
    }
}

impl TriggerState {
    pub(crate) fn press_gui_button(&mut self, player: u8, category: u16, id: u16) {
        if !self.pressed.contains(&(player, category, id)) {
            self.pressed.push((player, category, id));
        }
    }
    pub(crate) fn attach_local_player(&mut self, id: u8) {
        self.local_player = Some(id);
    }

    pub(crate) fn pending_transition(&self) -> Option<u64> { self.in_transition.then_some(self.transition_epoch) }
    pub(crate) fn acknowledge_transition(&mut self, epoch:u64) {
        if self.pending_transition()==Some(epoch) { self.transition_end(); }
    }
    pub(crate) fn transition_end(&mut self) {
        self.in_transition = false;
    }

    fn accepts(&self, player: u8) -> bool {
        self.local_player.is_none_or(|local| local == player)
    }

    /// Порт `levelInfo.getFlag(id)`.
    pub fn flag(&self, id: u16) -> i32 {
        self.flags.get(id as usize).copied().unwrap_or(0)
    }

    /// Порт `levelInfo.setFlag(id, value)`.
    pub fn set_flag(&mut self, id: u16, value: i32) {
        if let Some(slot) = self.flags.get_mut(id as usize) {
            *slot = value;
        } else {
            eprintln!("ok-game trigger: flag id {id} is outside 0..{LEVEL_FLAG_MAX_COUNT}");
        }
    }

    /// Порт `levelInfo.getTimer(id).getTime()`.
    pub fn timer_time(&self, id: u16) -> f32 {
        self.timers.get(id as usize).map_or(0.0, GameTimer::time)
    }

    /// Порт `levelInfo.getTimer(id).isActive()`.
    pub fn timer_active(&self, id: u16) -> bool {
        self.timers
            .get(id as usize)
            .is_some_and(GameTimer::is_active)
    }

    /// Порт `levelInfo.getTimer(id).initialize()`.
    pub fn initialize_timer(&mut self, id: u16) {
        match self.timers.get_mut(id as usize) {
            Some(timer) => timer.initialize(),
            None => eprintln!("ok-game trigger: timer id {id} is outside 0..{LEVEL_TIMER_MAX_COUNT}"),
        }
    }

    /// `GameController.updateTimeLimit` + `timers.update(tpf)` перед
    /// `triggerControl.update(tpf)` (`GameController.java:299-309`).
    pub fn tick(&mut self, tpf: f32) {
        if let Some(limit) = self.time_limit {
            // `advanceTimeLimit`: лимит упирается в ноль.
            self.time_limit = Some((limit - tpf).max(0.0));
        }
        for timer in &mut self.timers {
            timer.update(tpf);
        }
    }
}

/// Снимок данных игрока, нужных условиям `PlayerTriggerControl`
/// (`PlayerTriggerControl.java:128-327`). Читается из мира один раз за такт.
#[derive(Debug, Clone, Default)]
pub(crate) struct PlayerSnapshot {
    gold: i32,
    gold_mined: i32,
    mana: i32,
    destroyed: bool,
    killer_id: u8,
    /// `getCreaturesCount` по типу; ключ 0 — все не-бесы (`getTypeCount`).
    creatures: BTreeMap<i16, i32>,
    /// `getAngryCreatureCount` по типу; ключ 0 — все типы.
    angry: BTreeMap<i16, i32>,
    /// Число комнат по типу; ключ 0 — все (`PlayerRoomControl.getTypeCount`).
    rooms: BTreeMap<u8, i32>,
    /// Число слэбов комнат по типу; ключ 0 — все.
    slabs: BTreeMap<u8, i32>,
    /// `PlayerRoomControl.getRoomFurnitureCount` по типу комнаты; ключ 0 —
    /// все комнаты (`RoomScriptFurnitureCounter`).
    furniture: BTreeMap<u8, i32>,
    /// `PlayerSpellControl.isAvailable`: id заклинания → обнаружено.
    spells: BTreeMap<u8, bool>,
    /// Порт `PlayerStatsControl`: поднятия/сбросы/шлепки существ
    /// (`PlayerTriggerControl.java:257-291`). Копия на такт, чтобы условия
    /// читались без мира.
    stats: PlayerStatsControl,
}

impl PlayerSnapshot {
    /// `PlayerCreatureControl.getTypeCount`: 0 — все не-бесы.
    fn creatures_count(&self, creature_id: i16) -> i32 {
        self.creatures.get(&creature_id).copied().unwrap_or(0)
    }

    fn room_count(&self, room_id: u8) -> i32 {
        self.rooms.get(&room_id).copied().unwrap_or(0)
    }

    fn slab_count(&self, room_id: u8) -> i32 {
        self.slabs.get(&room_id).copied().unwrap_or(0)
    }

    fn furniture_count(&self, room_id: u8) -> i32 {
        self.furniture.get(&room_id).copied().unwrap_or(0)
    }

    fn angry_count(&self, creature_id: i16) -> i32 {
        self.angry.get(&creature_id).copied().unwrap_or(0)
    }

    /// Порт `Keeper.isKilledBy` (`playerId == 0` — убит кем угодно).
    fn is_killed_by(&self, player_id: u8) -> bool {
        self.destroyed && (player_id == 0 || player_id == self.killer_id)
    }

    fn spell_available(&self, spell_id: u8) -> bool {
        self.spells.get(&spell_id).copied().unwrap_or(false)
    }

    /// Порт `PlayerStatsControl.hasPickedUp()` / `hasPickedUp(Creature)`.
    fn has_picked_up(&self) -> bool {
        self.stats.has_picked_up()
    }

    fn has_picked_up_creature(&self, creature_id: i16) -> bool {
        self.stats.has_picked_up_creature(&creature_key(creature_id))
    }

    /// Порт `PlayerStatsControl.hasDropped()` / `hasDropped(Creature)`.
    fn has_dropped(&self) -> bool {
        self.stats.has_dropped()
    }

    fn has_dropped_creature(&self, creature_id: i16) -> bool {
        self.stats.has_dropped_creature(&creature_key(creature_id))
    }

    /// Порт `PlayerStatsControl.hasSlapped()` / `hasSlapped(Creature)`.
    fn has_slapped(&self, creature_id: i16) -> bool {
        if creature_id == 0 {
            self.stats.has_slapped()
        } else {
            self.stats.has_slapped_creature(&creature_key(creature_id))
        }
    }
}

/// Условие `PLAYER_CREATURE_PICKED_UP` (а не `_DROPPED`).
fn target_type_is_picked_up(condition: u32) -> bool {
    condition == target_type::PLAYER_CREATURE_PICKED_UP
}

/// `PlayerStatsControl` хранит `Creature` по `creatureId` (`Creature.equals`
/// сравнивает только id), поэтому для запроса достаточно заглушки.
fn creature_key(creature_id: i16) -> Creature {
    Creature {
        creature_id,
        ..Creature::default()
    }
}

/// Все данные мира, которые читают условия триггеров в одном такте.
#[derive(Debug, Clone, Default)]
pub(crate) struct TriggerSnapshot {
    players: BTreeMap<u8, PlayerSnapshot>,
}

impl TriggerSnapshot {
    fn capture(
        kwd: &KwdFile,
        world: &World,
        hand_stats: &BTreeMap<u8, PlayerStatsControl>,
    ) -> Self {
        let imp_id = kwd.imp().map(|imp| imp.creature_id);
        let mut player_ids: Vec<u8> = world.players.iter().copied().collect();
        player_ids.sort_unstable();

        // `getFloorFurniture` + `getWallFurniture`: в Java это наборы
        // контроллера комнаты. В `World` такой привязки нет, поэтому мебель
        // ищется по позиции (`liveFurnitureTile`), как и в Java, среди всех
        // объектов мира; тип комнаты и `objects` каталога отсекают лишнее.
        // Most rooms (including the Heart and Lair) use the tile count only.
        // Special rooms share one immutable object snapshot if one is needed.
        let furniture = std::cell::OnceCell::new();
        let room_furniture = || {
            furniture.get_or_init(|| world.objects()
                .map(|(_, object)| (object.object_id, object.position))
                .collect::<Vec<_>>()).iter().copied()
        };

        let mut players = BTreeMap::new();
        for player_id in player_ids {
            let mut player = PlayerSnapshot::default();
            if let Some(keeper) = world.keeper(player_id) {
                player.gold = keeper.gold();
                player.gold_mined = keeper.gold_mined();
                player.mana = keeper.mana();
                player.destroyed = keeper.is_destroyed();
                player.killer_id = keeper.killer_id() as u8;
                for spell in keeper.available_spells() {
                    player.spells.insert(spell.id() as u8, spell.is_discovered());
                }
            } else if world.player_is_destroyed(player_id) {
                player.destroyed = true;
            }

            // `PlayerController.getStatsControl`: поднятия/сбросы/шлепки
            // (`PlayerStatsControl` пополняется из событий руки U34).
            player.stats = hand_stats.get(&player_id).cloned().unwrap_or_default();

            // `PlayerCreatureControl` (`PlayerCreatureSystem`): набор —
            // `CreatureComponent + Health + Owner`, поэтому считаются только
            // живые существа. Удалённые (`removed`) и так отсекает
            // `World::creatures`, а трупы без `Health` отсекаются здесь.
            for (_, creature) in world.creatures() {
                if creature.owner_id != player_id || creature.health.is_none() {
                    continue;
                }
                *player.creatures.entry(creature.creature_id).or_insert(0) += 1;
                if Some(creature.creature_id) != imp_id {
                    *player.creatures.entry(0).or_insert(0) += 1;
                }
            }
            // `CreaturesController.getAngryCreatureCount` для типа 0 и для
            // типов, которые реально есть у игрока.
            player
                .angry
                .insert(0, world.angry_creature_count(kwd, player_id, 0) as i32);
            let present: Vec<i16> = player
                .creatures
                .keys()
                .copied()
                .filter(|&creature_id| creature_id != 0)
                .collect();
            for creature_id in present {
                player.angry.insert(
                    creature_id,
                    world.angry_creature_count(kwd, player_id, creature_id) as i32,
                );
            }

            // `PlayerRoomControl.getRoomSlabsCount()` (все типы) обходит
            // `PlayerRoomControl.getTypeCount`/`getRoomSlabsCount`/
            // `getRoomFurnitureCount`. В Java `types` — все типы, когда-либо
            // построенные игроком (проданные остаются с пустым набором и
            // дают 0 тайлов), поэтому счётчик «все комнаты» суммирует все
            // живые комнаты игрока, включая Сердце и Портал.
            for room in &world.rooms {
                if room.owner_id != player_id || room.destroyed {
                    continue;
                }
                let slabs = room.coordinates.len() as i32;
                *player.rooms.entry(room.room_id).or_insert(0) += 1;
                *player.rooms.entry(0).or_insert(0) += 1;
                *player.slabs.entry(room.room_id).or_insert(0) += slabs;
                *player.slabs.entry(0).or_insert(0) += slabs;

                let room_def = kwd
                    .rooms_by_terrain_id
                    .as_ref()
                    .and_then(|rooms| rooms.get(&room.terrain_id));
                let furniture_count =
                    script_furniture_count(room, room_def, room_furniture);
                *player.furniture.entry(room.room_id).or_insert(0) += furniture_count;
                *player.furniture.entry(0).or_insert(0) += furniture_count;
            }

            players.insert(player_id, player);
        }

        Self { players }
    }

    fn player(&self, player_id: u8) -> Option<&PlayerSnapshot> {
        self.players.get(&player_id)
    }
}

type CreatureCensus = BTreeMap<u8, BTreeMap<i16, i32>>;

fn creature_census(kwd: &KwdFile, world: &World) -> CreatureCensus {
    let imp_id = kwd.imp().map(|imp| imp.creature_id);
    let mut census = CreatureCensus::new();
    for (_, creature) in world.creatures().filter(|(_, c)| c.health.is_some()) {
        let counts = census.entry(creature.owner_id).or_default();
        *counts.entry(creature.creature_id).or_insert(0) += 1;
        if Some(creature.creature_id) != imp_id {
            *counts.entry(0).or_insert(0) += 1;
        }
    }
    census
}

/// A script condition sees the world after previous actions in this
/// dispatch, as in Java. Reuse the snapshot only between actions.
struct TriggerRead<'a> {
    snapshot: Option<TriggerSnapshot>,
    hand_stats: &'a BTreeMap<u8, PlayerStatsControl>,
    creature_census: &'a CreatureCensus,
}

impl<'a> TriggerRead<'a> {
    fn new(hand_stats: &'a BTreeMap<u8, PlayerStatsControl>, creature_census: &'a CreatureCensus) -> Self {
        Self { snapshot: None, hand_stats, creature_census }
    }

    fn snapshot(&mut self, kwd: &KwdFile, world: &World) -> &TriggerSnapshot {
        let hand_stats = self.hand_stats;
        let creature_census = self.creature_census;
        self.snapshot.get_or_insert_with(|| {
            let mut snapshot = TriggerSnapshot::capture(kwd, world, hand_stats);
            // PLAYER_CREATURES reads PlayerCreatureControl's indexed
            // population. Java runs PlayerCreatureSystem before GameController;
            // CREATE_CREATURE must not change this count until the next tick.
            for (&id, player) in &mut snapshot.players {
                player.creatures = creature_census.get(&id).cloned().unwrap_or_default();
            }
            snapshot
        })
    }

    fn invalidate(&mut self) {
        self.snapshot = None;
    }
}

/// `RoomScriptFurnitureCounter.GRAVEYARD_CRYPT_ID`.
const GRAVEYARD_CRYPT_ID: u8 = 75;
/// `RoomScriptFurnitureCounter.UNSIGNED_SHORT_MAX`.
const SCRIPT_FURNITURE_UNSIGNED_SHORT_MAX: i32 = 0xffff;

/// Порт `RoomScriptFurnitureCounter.count` (`PlayerRoomControl
/// .getRoomFurnitureCount`): счётчик `PLAYER_ROOM_FURNITURE` по «нативным»
/// идентификаторам комнат. `furniture` — все объекты мира в виде
/// `(objectId, position)`; принадлежность комнате проверяется по тайлу
/// (`liveFurnitureTile`), как в Java. Удалённые объекты (`Death`) в
/// `World::objects` уже отсутствуют.
fn script_furniture_count<I: Iterator<Item = (u8, [f32; 3])>>(
    room: &crate::world::RoomInstance,
    room_def: Option<&ok_assets::kwd::catalog::Room>,
    furniture: impl FnOnce() -> I,
) -> i32 {
    let coordinates = || room.coordinates.iter().copied().collect::<HashSet<_>>();
    let count = match room.room_id {
        // 3 — Portal.
        3 => 0,
        // 11 — Prison: generic sentinel, not cells or inmates.
        11 => SCRIPT_FURNITURE_UNSIGNED_SHORT_MAX,
        // 6, 7, 10, 15 — Library, Training Room, Workshop, Casino. Native
        // code adds one for each nonempty room, not once per player.
        6 | 7 | 10 | 15 => {
            let objects = count_configured_objects(room_def, coordinates, furniture)
                & SCRIPT_FURNITURE_UNSIGNED_SHORT_MAX;
            if objects == 0 { 0 } else { objects + 1 }
        }
        // 12 — Torture Chamber.
        12 => count_configured_objects(room_def, coordinates, furniture),
        // 13, 16 — Temple and Combat Pit count the boundary, not the
        // enclosed interior.
        13 | 16 => {
            room.coordinates.len() as i32
                - count_interior_tiles(&coordinates(), &HashSet::new())
        }
        // 14 — Graveyard excludes crypt tiles from the interior.
        14 => {
            let coordinates = coordinates();
            let crypts = crypt_tiles(&coordinates, furniture());
            count_interior_tiles(&coordinates, &crypts)
        }
        _ => room.coordinates.len() as i32,
    };
    // The native room field is 16-bit; PlayerRoomControl sums these wider.
    count & SCRIPT_FURNITURE_UNSIGNED_SHORT_MAX
}

/// `RoomScriptFurnitureCounter.countConfiguredObjects`: живые объекты,
/// чей тип входит в первые шесть `objects` каталога комнаты.
fn count_configured_objects<I: Iterator<Item = (u8, [f32; 3])>>(
    room_def: Option<&ok_assets::kwd::catalog::Room>,
    coordinates: impl FnOnce() -> HashSet<(u16, u16)>,
    furniture: impl FnOnce() -> I,
) -> i32 {
    let Some(room_def) = room_def else {
        return 0;
    };
    let types = &room_def.objects[..6.min(room_def.objects.len())];
    if types.iter().all(|&id| id == 0) {
        return 0;
    }
    let coordinates = coordinates();
    let mut count = 0;
    for (object_id, position) in furniture() {
        if object_id != 0 && types.contains(&object_id)
            && live_furniture_tile(&coordinates, position).is_some()
        {
            count += 1;
        }
    }
    count
}

/// `RoomScriptFurnitureCounter.cryptTiles`: тайлы живых склепов в комнате.
fn crypt_tiles(
    coordinates: &HashSet<(u16, u16)>,
    furniture: impl Iterator<Item = (u8, [f32; 3])>,
) -> HashSet<(u16, u16)> {
    let mut result = HashSet::new();
    for (object_id, position) in furniture {
        if object_id == GRAVEYARD_CRYPT_ID {
            if let Some(tile) = live_furniture_tile(coordinates, position) {
                result.insert(tile);
            }
        }
    }
    result
}

/// `RoomScriptFurnitureCounter.liveFurnitureTile`: объект жив (есть в мире)
/// и стоит на тайле этой комнаты.
fn live_furniture_tile(
    coordinates: &HashSet<(u16, u16)>,
    position: [f32; 3],
) -> Option<(u16, u16)> {
    let tile = position_tile([position[0], position[2]])?;
    coordinates.contains(&tile).then_some(tile)
}

/// `RoomScriptFurnitureCounter.countInteriorTiles`.
fn count_interior_tiles(
    coordinates: &HashSet<(u16, u16)>,
    excluded: &HashSet<(u16, u16)>,
) -> i32 {
    coordinates
        .iter()
        .filter(|&&tile| !excluded.contains(&tile) && is_interior(coordinates, tile))
        .count() as i32
}

/// `RoomScriptFurnitureCounter.isInterior`: все восемь соседей — тайлы
/// комнаты.
fn is_interior(coordinates: &HashSet<(u16, u16)>, (x, y): (u16, u16)) -> bool {
    for dy in -1_i64..=1 {
        for dx in -1_i64..=1 {
            let nx = i64::from(x) + dx;
            let ny = i64::from(y) + dy;
            if !(0..=i64::from(u16::MAX)).contains(&nx)
                || !(0..=i64::from(u16::MAX)).contains(&ny)
                || !coordinates.contains(&(nx as u16, ny as u16))
            {
                return false;
            }
        }
    }
    true
}

#[derive(Debug, Clone, Copy)]
enum NodeKind {
    /// Порт `TriggerGenericData`. Искусственный корень — тоже Generic:
    /// `repeatTimes = 0`, без условия, но с `lastTrigger` (как в Java).
    Generic {
        target_type: u32,
        comparison: Option<u8>,
        repeat_times: u8,
        last_trigger: Option<usize>,
    },
    /// Порт `TriggerActionData`.
    Action { action_type: u32 },
}

#[derive(Debug, Clone)]
struct Node {
    id: u16,
    parent: Option<usize>,
    children: Vec<usize>,
    kind: NodeKind,
    data: UserData,
}

impl Node {
    fn root() -> Self {
        Self {
            id: 0,
            parent: None,
            children: Vec::new(),
            // Как `new TriggerGenericData()`: repeatTimes по умолчанию 0.
            kind: NodeKind::Generic {
                target_type: target_type::NONE,
                comparison: None,
                repeat_times: 0,
                last_trigger: None,
            },
            data: UserData::new(),
        }
    }

    fn is_repeatable(&self) -> bool {
        matches!(self.kind, NodeKind::Generic { repeat_times, .. } if repeat_times > 0)
    }

    fn sub_repeat_times(&mut self) {
        if let NodeKind::Generic { repeat_times, .. } = &mut self.kind {
            // `TriggerGenericData.subRepeatTimes`.
            if *repeat_times != REPEAT_ALWAYS && *repeat_times > 0 {
                *repeat_times -= 1;
            }
        }
    }

    fn set_last_trigger(&mut self, value: Option<usize>) {
        if let NodeKind::Generic { last_trigger, .. } = &mut self.kind {
            *last_trigger = value;
        }
    }
}

/// Экземпляр, к которому привязан корень триггера (`Thing.*.trigger_id`).
///
/// Java `AbstractThingTriggerLogicController` держит один контрол на
/// `triggerId` и при появлении сущности вызывает `setThing`; `ActionPoint`/
/// `Party` контролы создаются отдельно для каждого экземпляра.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriggerInstance {
    Creature(WorldCreatureId),
    Door(WorldDoorId),
    Object(WorldObjectId),
    ActionPoint(usize),
    HeroParty(usize),
}

/// Тип экземпляра — ключ дедупликации контролов, как отдельные
/// `*TriggerLogicController` в Java.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriggerInstanceKind {
    Creature,
    Door,
    Object,
    ActionPoint,
    HeroParty,
}

impl TriggerInstance {
    fn kind(self) -> TriggerInstanceKind {
        match self {
            Self::Creature(_) => TriggerInstanceKind::Creature,
            Self::Door(_) => TriggerInstanceKind::Door,
            Self::Object(_) => TriggerInstanceKind::Object,
            Self::ActionPoint(_) => TriggerInstanceKind::ActionPoint,
            Self::HeroParty(_) => TriggerInstanceKind::HeroParty,
        }
    }
}

/// Одно дерево `TriggerControl` (искусственный корень + один `triggerId`).
#[derive(Debug, Clone)]
pub struct TriggerControl {
    nodes: Vec<Node>,
    root: usize,
    /// Порт `TriggerControl.trigger`.
    trigger: usize,
    /// `None` для уровня, `Some(id)` для `PlayerTriggerControl`.
    player_id: Option<u8>,
    /// A thing control can exist before its entity is bound (e.g. a hero wave).
    instance_kind: Option<TriggerInstanceKind>,
    /// `AbstractThingTriggerControl.instanceControl`.
    instance: Option<TriggerInstance>,
}

impl TriggerControl {
    /// Только достижимые из корня узлы, без исполнения действий.
    pub fn has_win_action(&self) -> bool {
        self.nodes.iter().any(|node| matches!(node.kind,
            NodeKind::Action { action_type: action_type::WIN_GAME }))
    }

    /// `TriggerLoader.load(triggerId)` + `TriggerControl` конструктор.
    /// Возвращает `None` для `triggerId == 0` (в Java конструктор бросает
    /// исключение, если корень не загрузился).
    pub fn load(triggers: &[Trigger], trigger_id: u16, player_id: Option<u8>) -> Option<Self> {
        if trigger_id == 0 {
            return None;
        }
        let by_id: HashMap<u16, &Trigger> =
            triggers.iter().map(|trigger| (trigger.id(), trigger)).collect();
        let mut control = Self {
            nodes: vec![Node::root()],
            root: 0,
            trigger: 0,
            player_id,
            instance_kind: None,
            instance: None,
        };
        control.parse(0, trigger_id, &by_id, 0);
        Some(control)
    }

    /// Привязать экземпляр (порт `AbstractThingTriggerControl.setThing`;
    /// у `PlayerTriggerControl` id игрока тоже относится к экземпляру).
    fn bind_instance(&mut self, instance: TriggerInstance, player_id: Option<u8>) {
        self.instance_kind = Some(instance.kind());
        self.instance = Some(instance);
        self.player_id = player_id;
    }

    /// Порт `TriggerLoader.parse`.
    fn parse(
        &mut self,
        parent: usize,
        first_id: u16,
        triggers: &HashMap<u16, &Trigger>,
        depth: usize,
    ) {
        if depth > 1024 {
            eprintln!("ok-game trigger: tree is too deep at id {first_id}; stopping");
            return;
        }
        let mut id = first_id;
        let mut siblings = HashSet::new();
        loop {
            if !siblings.insert(id) {
                eprintln!("ok-game trigger: cycle in sibling chain at {id}");
                break;
            }
            let Some(trigger) = triggers.get(&id).copied() else {
                eprintln!("ok-game trigger: trigger id {id} is missing from level triggers");
                break;
            };
            let index = self.nodes.len();
            let (common, kind) = match trigger {
                Trigger::Generic(generic) => (
                    generic.common.clone(),
                    NodeKind::Generic {
                        target_type: generic.trigger_type,
                        comparison: generic.comparison,
                        repeat_times: generic.common.repeat_times,
                        last_trigger: None,
                    },
                ),
                Trigger::Action(action) => (
                    action.common.clone(),
                    NodeKind::Action {
                        action_type: action.action_type,
                    },
                ),
            };
            self.nodes.push(Node {
                id: common.id,
                parent: Some(parent),
                children: Vec::new(),
                kind,
                data: common.data,
            });
            self.nodes[parent].children.push(index);

            if let Trigger::Generic(generic) = trigger {
                // `temp.hasChildren()`: `idChild != 0`.
                if generic.common.id_child != 0 {
                    self.parse(index, generic.common.id_child, triggers, depth + 1);
                }
            }
            // `temp.hasNext()`: `idNext != 0`, иначе цепочка соседей кончилась.
            if common.id_next == 0 {
                break;
            }
            id = common.id_next;
        }
    }

    fn last_trigger_index(&self) -> Option<usize> {
        let NodeKind::Generic {
            last_trigger: Some(last),
            ..
        } = self.nodes[self.trigger].kind
        else {
            return None;
        };
        self.nodes[self.trigger]
            .children
            .iter()
            .position(|&child| child == last)
    }

    fn detach_child(&mut self, parent: usize, child: usize) {
        // `TriggerGenericData.detachChild`: удалить из списка и обнулить parent.
        if let Some(position) = self.nodes[parent]
            .children
            .iter()
            .position(|&candidate| candidate == child)
        {
            self.nodes[parent].children.remove(position);
        }
        self.nodes[child].parent = None;
    }

    fn detach_from_parent(&mut self, node: usize) {
        if let Some(parent) = self.nodes[node].parent {
            self.detach_child(parent, node);
        }
    }

    /// Порт `TriggerControl.updateControl` (`TriggerControl.java:95-138`).
    fn update(
        &mut self,
        state: &mut TriggerState,
        game_time: f64,
        read: &mut TriggerRead<'_>,
        kwd: &KwdFile,
        world: &mut World,
        events: &mut Vec<TriggerEvent>,
    ) {
        let mut next: Option<usize> = None;
        // `trigger.subRepeatTimes()` — один раз за такт для текущего узла.
        self.nodes[self.trigger].sub_repeat_times();

        let mut i = self.last_trigger_index().map_or(0, |index| index + 1);
        loop {
            if i >= self.nodes[self.trigger].children.len() {
                break;
            }
            let child = self.nodes[self.trigger].children[i];
            match self.nodes[child].kind {
                NodeKind::Generic { .. } => {
                    // Первое активное условие после lastTrigger становится next.
                    if next.is_none()
                        && self.is_active(child, state, read.snapshot(kwd, world), game_time, kwd, world)
                    {
                        self.nodes[self.trigger].set_last_trigger(Some(child));
                        next = Some(child);
                    }
                    i += 1;
                }
                NodeKind::Action { .. } => {
                    // Действие выполняется при обходе, независимо от условий.
                    self.do_action(child, state, kwd, world, events);
                    read.invalidate();
                    if self.nodes[self.trigger].is_repeatable() {
                        i += 1;
                    } else {
                        // `if (!trigger.isRepeateable()) detachChild(value); i--;`
                        self.detach_child(self.trigger, child);
                    }
                }
            }
        }

        // `if (trigger.getQuantity() == 0 && trigger.getParent() != null)`:
        // пустой узел отсоединяется и управление возвращается родителю.
        if self.nodes[self.trigger].children.is_empty()
            && self.nodes[self.trigger].parent.is_some()
        {
            let parent = self.nodes[self.trigger].parent;
            next = parent;
            self.detach_from_parent(self.trigger);
        }

        match next {
            Some(next) => self.trigger = next,
            None => {
                // `trigger.setLastTrigger(null);`
                self.nodes[self.trigger].set_last_trigger(None);
                // Наверх к родителю или к искусственному корню.
                self.trigger = self.nodes[self.trigger].parent.unwrap_or(self.root);
            }
        }
    }

    /// Порт `PlayerTriggerControl.onBreach/runBreachBranch`
    /// (`PlayerTriggerControl.java:93-126`): корень контрола игрока,
    /// ветви с типом события запускаются напрямую; авторский фильтр
    /// игрока на самой breach-ветви игнорируется, вложенные условия —
    /// обычным `isActive`. Опросом эти типы всегда false.
    #[allow(clippy::too_many_arguments)]
    fn run_breach(
        &mut self,
        event_type: u32,
        state: &mut TriggerState,
        read: &mut TriggerRead<'_>,
        kwd: &KwdFile,
        world: &mut World,
        events: &mut Vec<TriggerEvent>,
        game_time: f64,
    ) {
        let branches: Vec<usize> = self.nodes[self.root].children.clone();
        for branch in branches {
            if let NodeKind::Generic {
                target_type: kind, ..
            } = self.nodes[branch].kind
            {
                if kind == event_type {
                    self.run_breach_branch(
                        branch, state, read, kwd, world, events, game_time,
                    );
                }
            }
        }
    }

    /// Порт `runBreachBranch`: `subRepeatTimes`, действия (с отсоединением
    /// при неповторяемости), вложенные активные условия рекурсивно, пустая
    /// ветвь отсоединяется от родителя.
    #[allow(clippy::too_many_arguments)]
    fn run_breach_branch(
        &mut self,
        branch: usize,
        state: &mut TriggerState,
        read: &mut TriggerRead<'_>,
        kwd: &KwdFile,
        world: &mut World,
        events: &mut Vec<TriggerEvent>,
        game_time: f64,
    ) {
        self.nodes[branch].sub_repeat_times();
        let children = self.nodes[branch].children.clone();
        for child in children {
            match self.nodes[child].kind {
                NodeKind::Action { .. } => {
                    self.do_action(child, state, kwd, world, events);
                    read.invalidate();
                    if !self.nodes[branch].is_repeatable() {
                        self.detach_child(branch, child);
                    }
                }
                NodeKind::Generic { .. } => {
                    if self.is_active(child, state, read.snapshot(kwd, world), game_time, kwd, world) {
                        self.run_breach_branch(
                            child, state, read, kwd, world, events, game_time,
                        );
                    }
                }
            }
        }
        if self.nodes[branch].children.is_empty() {
            self.detach_from_parent(branch);
        }
    }

    /// Порт `TriggerControl.isActive` (`TriggerControl.java:140-200`) и
    /// `PlayerTriggerControl.isActive` (`:128-327`).
    fn is_active(
        &self,
        node: usize,
        state: &TriggerState,
        snapshot: &TriggerSnapshot,
        game_time: f64,
        kwd: &KwdFile,
        world: &World,
    ) -> bool {
        let NodeKind::Generic {
            target_type: condition,
            comparison,
            ..
        } = self.nodes[node].kind
        else {
            return false;
        };
        let data = &self.nodes[node].data;

        // Условия, привязанные к экземпляру (`CreatureTriggerControl.java:47-150`,
        // `DoorTriggerControl.java:43-51`, `ObjectTriggerControl.java:43-63`,
        // `ActionPointTriggerControl.java:55-192`, `PartyTriggerControl.java:41-93`).
        // Необработанные типы уходят в `super.isActive` — игрок/уровень.
        if let Some(instance) = self.instance {
            if let Some(active) = Self::instance_is_active(
                instance,
                self.player_id,
                condition,
                comparison,
                data,
                kwd,
                world,
                game_time,
            ) {
                return active;
            }
        }

        // Условия `PlayerTriggerControl` действуют только в дереве игрока;
        // у уровневого контрола Java уводит их в default (warning, false).
        if let Some(player_id) = self.player_id {
            let player = snapshot.player(player_id);
            match condition {
                target_type::PLAYER_CREATURES => {
                    let creature_id = data_u16(data, "creatureId") as i16;
                    let is_value = data_u32(data, "flag") == 1;
                    let target = player.map_or(0, |p| p.creatures_count(creature_id));
                    let value = if is_value {
                        data_u32(data, "value") as i32
                    } else {
                        // `getCreaturesCount(otherId)` -> KEEPER1 при 0.
                        let other_id = player_id_or_keeper1(data_u16(data, "playerId") as u8);
                        snapshot
                            .player(other_id)
                            .map_or(0, |p| p.creatures_count(creature_id))
                    };
                    return compare(target, comparison, value);
                }
                target_type::PLAYER_ANGRY_CREATURES => {
                    let creature_id = data_u16(data, "creatureId") as i16;
                    let target = player.map_or(0, |p| p.angry_count(creature_id));
                    let value = data_u32(data, "value") as i32;
                    return compare(target, comparison, value);
                }
                target_type::PLAYER_ROOM_SLABS => {
                    let room_id = data_u16(data, "roomId") as u8;
                    let is_value = data_u32(data, "flag") == 1;
                    let target = player.map_or(0, |p| p.slab_count(room_id));
                    let value = if is_value {
                        data_u32(data, "value") as i32
                    } else {
                        let other_id = player_id_or_keeper1(data_u16(data, "playerId") as u8);
                        snapshot
                            .player(other_id)
                            .map_or(0, |p| p.slab_count(room_id))
                    };
                    return compare(target, comparison, value);
                }
                target_type::PLAYER_ROOMS => {
                    let room_id = data_u16(data, "roomId") as u8;
                    let is_value = data_u32(data, "flag") == 1;
                    let target = player.map_or(0, |p| p.room_count(room_id));
                    let value = if is_value {
                        data_u32(data, "value") as i32
                    } else {
                        let other_id = player_id_or_keeper1(data_u16(data, "playerId") as u8);
                        snapshot
                            .player(other_id)
                            .map_or(0, |p| p.room_count(room_id))
                    };
                    return compare(target, comparison, value);
                }
                // Java: `case PLAYER_ROOM_SIZE: return false;`
                // (`PlayerTriggerControl.java:191-192`); в данных нет
                // привязки к конкретной комнате.
                target_type::PLAYER_ROOM_SIZE => return false,
                // The pinned Java PlayerTriggerControl explicitly returns false
                // for these authored condition types.
                target_type::PLAYER_DOORS
                | target_type::PLAYER_TRAPS
                | target_type::PLAYER_HAPPY_CREATURES
                | target_type::PLAYER_CREATURES_KILLED
                | target_type::PLAYER_KILLS_CREATURES
                | target_type::PLAYER_CREATURES_AT_LEVEL
                | target_type::GUI_BUTTON_PRESSED => return false,
                target_type::PLAYER_KEEPER_SPELL => {
                    // `PlayerTriggerControl.java:197-203`: без сравнения,
                    // только «доступно/недоступно».
                    let is_available = data_u32(data, "flag") == 1;
                    let spell_id = data_u16(data, "targetId") as u8;
                    return player
                        .is_some_and(|p| p.spell_available(spell_id) == is_available);
                }
                target_type::PLAYER_GOLD
                | target_type::PLAYER_GOLD_MINED
                | target_type::PLAYER_MANA => {
                    let is_value = data_u32(data, "flag") == 1;
                    let current = |p: &PlayerSnapshot| match condition {
                        target_type::PLAYER_GOLD => p.gold,
                        target_type::PLAYER_GOLD_MINED => p.gold_mined,
                        _ => p.mana,
                    };
                    let target = player.map_or(0, &current);
                    let value = if is_value {
                        data_u32(data, "value") as i32
                    } else {
                        // `getPlayer(otherId)`: 0 — KEEPER1.
                        let other_id = player_id_or_keeper1(data_u16(data, "playerId") as u8);
                        snapshot.player(other_id).map_or(0, current)
                    };
                    return compare(target, comparison, value);
                }
                target_type::PLAYER_DESTROYS => return false,
                target_type::PLAYER_KILLED => {
                    // `PlayerTriggerControl.java:248-251`: без сравнения.
                    return player.is_some_and(|p| {
                        p.is_killed_by(data_u16(data, "playerId") as u8)
                    });
                }
                // `PlayerTriggerControl.java:252-255`: события раздаются
                // `onEnemyBreached`/`onDungeonBreached`, а не опросом.
                // TriggerSystem::on_breach вызывает ветви синхронно.
                target_type::PLAYER_DUNGEON_BREACHED
                | target_type::PLAYER_ENEMY_BREACHED => return false,
                // `PlayerTriggerControl.java:257-279`: `hasPickedUp`/
                // `hasDropped`, `creatureId` 0 — любое существо, иначе тип.
                target_type::PLAYER_CREATURE_PICKED_UP
                | target_type::PLAYER_CREATURE_DROPPED => {
                    let creature_id = data_u16(data, "creatureId") as i16;
                    let picked = target_type_is_picked_up(condition);
                    return player.is_some_and(|p| {
                        if creature_id == 0 {
                            if picked {
                                p.has_picked_up()
                            } else {
                                p.has_dropped()
                            }
                        } else if picked {
                            p.has_picked_up_creature(creature_id)
                        } else {
                            p.has_dropped_creature(creature_id)
                        }
                    });
                }
                // `PlayerTriggerControl.java:281-291`: `hasSlapped[Creature]`.
                target_type::PLAYER_CREATURE_SLAPPED => {
                    let creature_id = data_u16(data, "creatureId") as i16;
                    return player.is_some_and(|p| p.has_slapped(creature_id));
                }
                // `PlayerTriggerControl.java:293-294`: Java всегда false.
                target_type::PLAYER_CREATURE_SACKED => return false,
                // `PlayerTriggerControl.java:295-304`: DKII игнорирует
                // flag/player и сравнивает `Integer.compare(target, value)`
                // с нулём — точным результатом, расширенным во float
                // (−1/0/1 точны в любом случае). `roomId == 0` — все типы
                // комнат.
                target_type::PLAYER_ROOM_FURNITURE => {
                    let room_id = data_u16(data, "roomId") as u8;
                    let target = player.map_or(0, |p| p.furniture_count(room_id));
                    let value = data_u32(data, "value") as i32;
                    return compare(target.cmp(&value) as i32, comparison, 0);
                }
                // `PlayerTriggerControl.java:305-310`.
                target_type::PLAYER_SLAPS
                | target_type::PLAYER_CREATURES_GROUPED
                | target_type::PLAYER_CREATURES_DYING => return false,
                // LocalGameSession.isInTransition() — один флаг на всю сессию.
                target_type::GUI_TRANSITION_ENDS => return !state.in_transition,
                _ => {}
            }
        }

        let (target, value) = match condition {
            target_type::FLAG => {
                let target_id = data_u16(data, "targetId");
                let target = if target_id == LEVEL_SCORE_FLAG_ID {
                    state.level_score
                } else {
                    state.flag(target_id)
                };
                let value = if data_u32(data, "flag") == 1 {
                    data_u32(data, "value") as i32
                } else {
                    state.flag(data_u16(data, "flagId"))
                };
                (target, value)
            }
            target_type::TIMER => {
                let target_id = data_u16(data, "targetId");
                let target = if target_id == TIME_LIMIT_TIMER_ID {
                    state.time_limit.map_or(0, |limit| limit as i32)
                } else {
                    state.timer_time(target_id) as i32
                };
                let value = if data_u32(data, "flag") == 1 {
                    data_u32(data, "value") as i32
                } else {
                    state.timer_time(data_u16(data, "timerId")).floor() as i32
                };
                (target, value)
            }
            target_type::LEVEL_TIME => (
                // `(int) Math.floor(gameTimer.getGameTime())`.
                game_time.floor() as i32,
                data_u32(data, "value") as i32,
            ),
            // Java `TriggerControl.java:183-188`: LEVEL_CREATURES,
            // LEVEL_PAY_DAY и LEVEL_PLAYED безусловно возвращают false.
            target_type::LEVEL_CREATURES
            | target_type::LEVEL_PAY_DAY
            | target_type::LEVEL_PLAYED => return false,
            // TODO(Java TriggerControl.java:183-191; DoorTriggerControl.java:43-51;
            // ObjectTriggerControl.java:43-63; ActionPointTriggerControl.java:55-192;
            // PartyTriggerControl.java:41-93; CreatureTriggerControl.java:47-150):
            // условия существа/двери/объекта/AP/партии вычисляются в
            // привязанном к экземпляру контролле, которого в порте нет.
            // Не логируем каждый такт: Java делает warning на вызов.
            _ => return false,
        };

        compare(target, comparison, value)
    }

    /// Экземплярные условия. `Some(result)` — тип обработан этим контролом
    /// (Java `*TriggerControl.isActive`), `None` — передать в
    /// `TriggerControl.isActive` (игрок/уровень), как `default -> super`.
    #[allow(clippy::too_many_arguments)]
    fn instance_is_active(
        instance: TriggerInstance,
        player_id: Option<u8>,
        condition: u32,
        comparison: Option<u8>,
        data: &UserData,
        kwd: &KwdFile,
        world: &World,
        game_time: f64,
    ) -> Option<bool> {
        match instance {
            TriggerInstance::Creature(id) => {
                let creature = world.creature(id);
                match condition {
                    // `CreatureTriggerControl.java:52`: instanceControl != null.
                    target_type::CREATURE_CREATED => Some(creature.is_some()),
                    // `:54-58`: `isDead()` — компонента Health нет.
                    target_type::CREATURE_KILLED => Some(creature.is_none_or(|c| {
                        c.health.is_none() || c.condition == CreatureCondition::Dead
                    })),
                    target_type::CREATURE_SLAPPED => {
                        Some(creature.is_some_and(|c| c.slap_started_at().is_some()))
                    }
                    // `:62-66`: `isAttacked()` в Java всегда false.
                    target_type::CREATURE_ATTACKED => Some(false),
                    target_type::CREATURE_IMPRISONED => {
                        Some(creature.is_some_and(|c| c.is_imprisoned()))
                    }
                    target_type::CREATURE_TORTURED => {
                        Some(creature.is_some_and(|c| c.is_tortured()))
                    }
                    // `:84-90`: жив и `getOwnerId()` не совпадает с игроком
                    // контрола (не `sideId` с Tempcoat).
                    target_type::CREATURE_CONVERTED => Some(creature.is_some_and(|c| {
                        c.condition != CreatureCondition::Dead
                            && c.owner_id != player_id.unwrap_or(c.owner_id)
                    })),
                    // `:91-96`: `isClaimed()` — владелец не нейтральный.
                    target_type::CREATURE_CLAIMED => Some(
                        creature.is_some_and(|c| c.owner_id != NEUTRAL_PLAYER_ID),
                    ),
                    // `:97-106`: гнев/страх/кражи/уход в Java всегда false.
                    target_type::CREATURE_ANGRY
                    | target_type::CREATURE_AFRAID
                    | target_type::CREATURE_STEALS
                    | target_type::CREATURE_LEAVES => Some(false),
                    // `:107-112`: `isStunned()` — состояние `AiState::Stunned`.
                    target_type::CREATURE_STUNNED => {
                        Some(creature.is_some_and(|c| c.ai_state() == Some(AiState::Stunned)))
                    }
                    // `:113-118`: `isUnconscious()`.
                    target_type::CREATURE_DYING => Some(
                        creature.is_some_and(|c| c.condition == CreatureCondition::Unconscious),
                    ),
                    // `:119-125`: процент `health / maxHealth * 100` (float).
                    target_type::CREATURE_HEALTH => {
                        let Some(creature) = creature else {
                            return Some(false);
                        };
                        let Some(health) = creature.health else {
                            return Some(false);
                        };
                        let target = if health.maximum > 0 {
                            health.current as f32 / health.maximum as f32 * 100.0
                        } else {
                            0.0
                        };
                        Some(compare_f32(
                            target,
                            comparison,
                            data_u32(data, "value") as f32,
                        ))
                    }
                    // `:126-131`: `getGold()`.
                    target_type::CREATURE_GOLD_HELD => Some(creature.is_some_and(|c| {
                        compare(c.gold, comparison, data_u32(data, "value") as i32)
                    })),
                    // `:132-137`: `getLevel()`.
                    target_type::CREATURE_EXPERIENCE_LEVEL => Some(creature.is_some_and(|c| {
                        compare(
                            i32::from(c.level),
                            comparison,
                            data_u32(data, "value") as i32,
                        )
                    })),
                    // `:138-139`: `!isHungry()` — без сравнения.
                    target_type::CREATURE_HUNGER_SATED => Some(creature.is_some_and(|c| {
                        !Self::creature_is_hungry(c, kwd, game_time)
                    })),
                    // `:140-145`: `isPortalGemInPosession()` — в порте набор
                    // `World::portal_gem_creatures` (действие `ATTACH_PORTAL_GEM`).
                    target_type::CREATURE_PICKS_UP_PORTAL_GEM => {
                        Some(world.portal_gem_creatures.contains(&id))
                    }
                    // `:146-147`: `isSacked()` нет в Java.
                    target_type::CREATURE_SACKED => Some(false),
                    // `:148-153`: `isPickedUp()`.
                    target_type::CREATURE_PICKED_UP => {
                        Some(creature.is_some_and(|c| c.hand_carried()))
                    }
                    _ => None,
                }
            }
            // `DoorTriggerControl.java:47-50`.
            TriggerInstance::Door(id) => match condition {
                target_type::DOOR_DESTROYED => Some(world.door(id).is_none_or(|door| {
                    door.health.is_none_or(|health| health.current == 0)
                })),
                _ => None,
            },
            // `ObjectTriggerControl.java:47-60`: Java безусловно false.
            TriggerInstance::Object(_) => match condition {
                target_type::OBJECT_CLAIMED => Some(false),
                _ => None,
            },
            TriggerInstance::ActionPoint(index) => {
                Self::action_point_condition(index, condition, comparison, data, world)
            }
            TriggerInstance::HeroParty(index) => match condition {
                // `PartyTriggerControl.java:51-52`.
                target_type::PARTY_CREATED => Some(
                    world
                        .hero_parties()
                        .get(index)
                        .is_some_and(|party| party.created),
                ),
                // PartyTriggerControl.java:53–64: its original member list
                // can contain an entity after its corpse has been removed.
                target_type::PARTY_MEMBERS_KILLED => {
                    let Some(party) = world.hero_parties().get(index).filter(|party| party.created) else {
                        return Some(false);
                    };
                    let killed = party.first_members.iter()
                        .filter_map(|&id| world.creature(id))
                        .filter(|creature| creature.health.is_none())
                        .count() as i32;
                    Some(compare(killed, comparison, data_u32(data, "value") as i32))
                }
                // Java reads the value but does not count captured members.
                target_type::PARTY_MEMBERS_CAPTURED => Some(compare(
                    0, comparison, data_u32(data, "value") as i32,
                )),
                // PartyTriggerControl.java:70–81 uses the same bound party.
                target_type::PARTY_MEMBERS_INCAPACITATED => {
                    let Some(party) = world.hero_parties().get(index).filter(|party| party.created) else {
                        return Some(false);
                    };
                    let incapacitated = party.first_members.iter()
                        .filter_map(|&id| world.creature(id))
                        .filter(|creature| creature.is_incapacitated())
                        .count() as i32;
                    Some(compare(incapacitated, comparison, data_u32(data, "value") as i32))
                }
                _ => None,
            },
        }
    }

    /// `CreatureController.isHungry` без мутации (расчёт от `game_time`).
    fn creature_is_hungry(
        creature: &crate::world::WorldCreature,
        kwd: &KwdFile,
        game_time: f64,
    ) -> bool {
        let Some(hunger) = creature.hunger() else {
            return false;
        };
        let hunger_rate = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
            .map_or(0.0, |def| def.attributes.hunger_rate);
        let meals_missed = if hunger_rate > 0.0 {
            ((game_time - hunger.last_eat_time) / f64::from(hunger_rate)) as i32
        } else {
            0
        };
        if meals_missed > 0 {
            return true;
        }
        hunger.amount_needed > 0
    }

    /// Условия `ActionPointTriggerControl.java:63-190`.
    fn action_point_condition(
        index: usize,
        condition: u32,
        comparison: Option<u8>,
        data: &UserData,
        world: &World,
    ) -> Option<bool> {
        let ap = world.action_point(index)?;
        match condition {
            // `:65-91`: Java считает существа на тайлах AP, но безусловно
            // возвращает false в конце ветки — паритета ради только false.
            target_type::AP_CONGREGATE_IN => Some(false),
            // `:93-109`: Java возвращает false.
            target_type::AP_POSESSED_CREATURE_ENTERS => Some(false),
            // `:110-125`: число тайлов AP, принадлежащих игроку.
            target_type::AP_CLAIM_PART_OF => {
                let player_id = data_u16(data, "playerId") as u8;
                let count = ap_tiles(ap, world)
                    .filter(|tile| tile.owner_id == player_id)
                    .count() as i32;
                Some(compare(
                    count,
                    comparison,
                    data_u32(data, "value") as i32,
                ))
            }
            // `:126-138`: все тайлы AP принадлежат игроку.
            target_type::AP_CLAIM_ALL_OF => {
                let player_id = data_u16(data, "playerId") as u8;
                Some(
                    ap_tiles(ap, world)
                        .all(|tile| tile.owner_id == player_id),
                )
            }
            // `:139-155`: тайлы с типом местности (и владельцем).
            target_type::AP_SLAB_TYPES => {
                let player_id = data_u16(data, "playerId") as u8;
                let terrain_id = data_u16(data, "terrainId") as u8;
                let count = ap_tiles(ap, world)
                    .filter(|tile| {
                        (player_id == 0 || tile.owner_id == player_id)
                            && tile.terrain_id == terrain_id
                    })
                    .count() as i32;
                Some(compare(
                    count,
                    comparison,
                    data_u32(data, "value") as i32,
                ))
            }
            // `:156-171`: выделенные игроком тайлы (кто именно — TODO в Java).
            target_type::AP_TAG_PART_OF => {
                let player_id = data_u16(data, "playerId") as u8;
                let count = ap_tiles(ap, world)
                    .filter(|tile| tile.is_selected(player_id))
                    .count() as i32;
                Some(compare(
                    count,
                    comparison,
                    data_u32(data, "value") as i32,
                ))
            }
            // `:172-188`: все тайлы AP выделены игроком.
            target_type::AP_TAG_ALL_OF => {
                let player_id = data_u16(data, "playerId") as u8;
                Some(
                    ap_tiles(ap, world)
                        .all(|tile| tile.is_selected(player_id)),
                )
            }
            _ => None,
        }
    }

    /// Порт `TriggerControl.doAction` (`TriggerControl.java:202-354`) и
    /// действий `PlayerTriggerControl.java:339-511`.
    fn do_action(
        &mut self,
        node: usize,
        state: &mut TriggerState,
        kwd: &KwdFile,
        world: &mut World,
        events: &mut Vec<TriggerEvent>,
    ) {
        let NodeKind::Action {
            action_type: action,
        } = self.nodes[node].kind
        else {
            return;
        };
        let trigger_id = self.nodes[node].id;
        let data = self.nodes[node].data.clone();
        match action {
            action_type::FLAG => {
                // `TriggerControl.java:242-257`.
                let flag_id = data_u16(&data, "flagId");
                let flags = data_u32(&data, "flag");
                let mut value = data_u32(&data, "value") as i32;
                if flags & flag_action_type::TARGET != 0 {
                    value = state.flag(value as u16);
                }
                let base = if flag_id == LEVEL_SCORE_FLAG_ID {
                    state.level_score
                } else {
                    state.flag(flag_id)
                };
                let result = target_value(base, value, flags);
                if flag_id == LEVEL_SCORE_FLAG_ID {
                    state.level_score = result;
                } else {
                    state.set_flag(flag_id, result);
                }
            }
            action_type::INITIALIZE_TIMER => {
                // `TriggerControl.java:259-267`.
                let timer_id = data_u16(&data, "timerId");
                let value = data_u32(&data, "value") as i32;
                if timer_id == TIME_LIMIT_TIMER_ID {
                    state.time_limit = Some(value as f32);
                } else {
                    state.initialize_timer(timer_id);
                }
            }
            action_type::SET_TIME_LIMIT => {
                // `TriggerControl.java:269-277`.
                let timer_id = data_u16(&data, "timerId");
                if timer_id == TIME_LIMIT_TIMER_ID {
                    state.time_limit = Some(data_u32(&data, "value") as i32 as f32);
                } else {
                    // Java: `logger.warning("Only level time limit supported!")`.
                }
            }
            // Обработчики `PlayerTriggerControl` действуют и в
            // creature/door/object деревьях (те наследуют PlayerTriggerControl
            // через AbstractThingTriggerControl), но не в уровневом/AP/party
            // (`TriggerControl` default — warning/no-op). В порте это
            // `player_id.is_some()`.
            action_type::DISPLAY_TEXT_STRING => {
                // `PlayerTriggerControl.java:484-489`.
                if let Some(player_id) = self.player_id.filter(|&id| state.accepts(id)) {
                    events.push(TriggerEvent::DisplayTextString {
                        player_id,
                        text_id: data_u32(&data, "textId"),
                        trigger_id,
                    });
                }
            }
            action_type::PLAY_SPEECH => {
                // `PlayerTriggerControl.java:473-482`: `showText = text == 0`.
                if let Some(player_id) = self.player_id.filter(|&id| state.accepts(id)) {
                    events.push(TriggerEvent::PlaySpeech {
                        player_id,
                        speech_id: data_u32(&data, "speechId"),
                        show_text: data_u32(&data, "text") == 0,
                        introduction: data_u32(&data, "introduction") != 0,
                        path_id: data_u16(&data, "pathId"),
                        trigger_id,
                    });
                }
            }
            action_type::SET_OBJECTIVE => {
                // CreatureTriggerControl.java:195–208 replaces the AP only
                // when nonzero, independently of the target player.
                if let Some(TriggerInstance::Creature(id)) = self.instance {
                    let player_id = data_u32(&data, "playerId") as u8;
                    let job_type = data_u32(&data, "type") as u8;
                    let ap_id = data_u32(&data, "actionPointId");
                    if let Some(creature) = world.creature_mut(id) {
                        creature.set_scripted_hero_objective(job_type, player_id, ap_id as i32);
                    }
                    events.push(TriggerEvent::SetObjective {
                        player_id,
                        job_type,
                        action_point_id: ap_id,
                        trigger_id,
                    });
                }
            }
            action_type::ALTER_TERRAIN_TYPE => {
                // `TriggerControl.java:299-305`: Java вычитает 1 из позиции
                // (координаты триггера 1-based).
                let x = i64::from(data_u32(&data, "posX")) - 1;
                let y = i64::from(data_u32(&data, "posY")) - 1;
                if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                    world.alter_terrain(
                        kwd,
                        x,
                        y,
                        data_u32(&data, "terrainId") as u8,
                        data_u32(&data, "playerId") as u8,
                    );
                }
            }
            action_type::CHANGE_ROOM_OWNER => {
                // `TriggerControl.java:333-338` -> `MapController.changeRoomOwner`.
                let x = i64::from(data_u32(&data, "posX")) - 1;
                let y = i64::from(data_u32(&data, "posY")) - 1;
                if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                    world.change_room_owner(
                        kwd,
                        x,
                        y,
                        data_u32(&data, "playerId") as u8,
                    );
                }
            }
            action_type::MAKE_HUNGRY => {
                // `CreatureTriggerControl.java:164-166`: `instanceControl.makeHungry()`.
                // Действие живёт в дереве существа; без привязки Java упал бы
                // на `instanceControl == null`, здесь — no-op.
                if let Some(TriggerInstance::Creature(id)) = self.instance {
                    world.make_creature_hungry(id);
                }
            }
            action_type::SHOW_HEALTH_FLOWER => {
                // `CreatureTriggerControl.java:168-173`:
                // `getPlayerService().showUnitFlower(entityId, value, playerId)`.
                if let Some(TriggerInstance::Creature(id)) = self.instance {
                    events.push(TriggerEvent::ShowHealthFlower {
                        creature_id: id,
                        value: data_u32(&data, "value"),
                        // `getPlayer().getId()`: 0 -> KEEPER1.
                        player_id: player_id_or_keeper1(self.player_id.unwrap_or(0)),
                        trigger_id,
                    });
                }
            }
            action_type::ALTER_SPEED => {
                // `CreatureTriggerControl.java:174-176`: `available`
                // (0 = Walk, !0 = Run) читается, но Java ничего не меняет.
                let _ = data_u32(&data, "available");
            }
            action_type::REMOVE_FROM_MAP => {
                // `CreatureTriggerControl.java:178-179`: пустое ветвление Java.
            }
            action_type::SET_ALLIANCE => {
                // `TriggerControl.java:288-297`: 0 = Create, !0 = Break ->
                // `gameController.create/breakAlliance` (`GameController.java:405-427`):
                // союз ставится/рвётся на обоих хранителях сразу.
                let player_one_id = data_u32(&data, "playerOneId") as u8;
                let player_two_id = data_u32(&data, "playerTwoId") as u8;
                let create = data_u32(&data, "available") == 0;
                let mut update = |player, other: u8| {
                    let Some(keeper) = world.keeper_mut(player) else { return false };
                    let other = i16::from(other);
                    let was_ally = keeper.is_ally(other);
                    if create {
                        keeper.create_alliance(other);
                    } else {
                        keeper.break_alliance(other);
                    }
                    keeper.is_ally(other) != was_ally
                };
                let one_changed = update(player_one_id, player_two_id);
                let two_changed = update(player_two_id, player_one_id);
                world.sync_alliance_terrain_tasks(
                    kwd, player_one_id, player_two_id, one_changed, two_changed,
                );
                events.push(TriggerEvent::SetAlliance {
                    player_one_id,
                    player_two_id,
                    create,
                    trigger_id,
                });
            }
            // `CreatureTriggerControl.java:181-185`: `setWillFight`
            // (`available == 1` — Fight) ставит/снимает `Peaceful`.
            action_type::SET_FIGHT_FLAG => {
                if let Some(TriggerInstance::Creature(id)) = self.instance {
                    world.set_creature_will_fight(id, data_u32(&data, "available") == 1);
                }
            }
            // `TriggerControl.java:206-215`: `spawnCreature(..., PLACE)`;
            // флаги Java помечает TODO и не применяет — здесь так же.
            action_type::CREATE_CREATURE => {
                let creature_id = data_u16(&data, "creatureId") as i16;
                let player_id = data_u32(&data, "playerId") as u8;
                let level = data_u32(&data, "level").min(255) as u8;
                let position = [
                    data_u32(&data, "posX") as f32,
                    data_u32(&data, "posY") as f32,
                ];
                world.spawn_creature(kwd, creature_id, player_id, position, level, SpawnKind::Place);
            }
            // `PlayerTriggerControl.java:347-363`: первое найденное
            // `ICreatureEntrance`-помещение-портал игрока, спавн в центре
            // (вход портала). Порядок комнат в Java — множество; здесь —
            // порядок создания комнат в мире.
            action_type::GENERATE_CREATURE => {
                let creature_id = data_u16(&data, "creatureId") as i16;
                let level = data_u32(&data, "level").min(255) as u8;
                let player_id = self.player_id.unwrap_or(0);
                let entrance = world.first_scripted_portal(player_id);
                if let Some((index, (x, y))) = entrance {
                    let spawned = world.spawn_creature(
                        kwd, creature_id, player_id, [x as f32, y as f32], level, SpawnKind::Entrance,
                    );
                    if spawned.is_some() {
                        // PlayerTriggerControl.generateCreature: onSpawn(getLastSpawnTime(), id).
                        world.note_scripted_spawn(index);
                    }
                }
            }
            // `TriggerControl.java:279-286`: без action point Java не спавнит
            // ничего (`getActionPoint` вернул null) — запасных позиций членов
            // нет. Центр — `WorldUtils.ActionPointToVector2f`: деление
            // float'ом, `(start + end) / 2.0f * TILE_WIDTH` (TILE_WIDTH = 1),
            // то есть для нечётной суммы получается половина тайла.
            action_type::CREATE_HERO_PARTY => {
                let party_id = data_u32(&data, "partyId");
                let action_point_id = data_u32(&data, "actionPointId");
                let Some(spawn_position) = world
                    .action_points()
                    .iter()
                    .find(|ap| u32::from(ap.id) == action_point_id)
                    .map(|ap| {
                        [
                            (ap.start_x + ap.end_x) as f32 / 2.0,
                            (ap.start_y + ap.end_y) as f32 / 2.0,
                        ]
                    })
                else {
                    return;
                };
                if let Some(party) = kwd.things.as_ref().and_then(|things| {
                    things.iter().find_map(|thing| match thing {
                        Thing::HeroParty(party) if u32::from(party.id) == party_id => {
                            Some(party)
                        }
                        _ => None,
                    })
                }) {
                    world.spawn_hero_party_at(kwd, party, Some(spawn_position));
                }
            }
            // `TriggerControl.java:217-240`: `MAKE` (`MakeType`:
            // 1 = ROOM, 2 = CREATURE, 5 = KEEPER_SPELL; 0/3/4 в Java пустые
            // ветки, `setTypeAvailable(type, available)` с
            // `discovered == available`).
            action_type::MAKE => {
                use ok_assets::kwd::catalog::room_flag;

                let available = data_u32(&data, "available") != 0;
                // `getPlayerController(playerId)`: 0 — KEEPER1.
                let player_id = player_id_or_keeper1(data_u32(&data, "playerId") as u8);
                let target_id = data_u16(&data, "targetId") as i16;
                match data_u32(&data, "type") {
                    1 => {
                        // Комната: только BUILDABLE (`PlayerRoomControl`).
                        if let Some(id) = u8::try_from(target_id).ok().filter(|id| {
                            kwd.rooms.as_ref().and_then(|rooms| rooms.get(id))
                                .is_some_and(|room| room.has_flag(room_flag::BUILDABLE))
                        }) {
                            world.set_room_availability_by_script(player_id, id, available);
                        }
                    }
                    2 => {
                        // Существо: список сортируется по
                        // `Creature.compareTo` (`orderInEditor`).
                        if kwd
                            .creatures
                            .as_ref()
                            .is_some_and(|defs| defs.contains_key(&target_id))
                        {
                            if let Some(keeper) = world.keeper_mut(player_id) {
                                let creatures = keeper.available_creatures_mut();
                                if available {
                                    if !creatures.contains(&target_id) {
                                        creatures.push(target_id);
                                    }
                                } else {
                                    creatures.retain(|&creature| creature != target_id);
                                }
                                creatures.sort_by_key(|&creature| {
                                    kwd.creatures
                                        .as_ref()
                                        .and_then(|defs| defs.get(&creature))
                                        .map_or(u8::MAX, |def| def.order_in_editor)
                                });
                            }
                        }
                    }
                    5 => {
                        if let Ok(id) = u8::try_from(target_id) {
                            if kwd
                                .keeper_spells
                                .as_ref()
                                .is_some_and(|spells| spells.contains_key(&id))
                            {
                                if let Some(keeper) = world.keeper_mut(player_id) {
                                    set_make_available(
                                        keeper,
                                        ResearchableType::Spell,
                                        target_id,
                                        available,
                                    );
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            // `PlayerTriggerControl.java:365-368`: `available` (!= 0 — Open)
            // ставится хранителю этого контролa (`RoomControl.setPortalsOpen`).
            action_type::SET_PORTAL_STATUS => {
                if let Some(player_id) = self.player_id {
                    if let Some(keeper) = world.keeper_mut(player_id) {
                        keeper.set_portals_open(data_u32(&data, "available") != 0);
                    }
                }
            }
            // `PlayerTriggerControl.java:307-311`: ветка пуста в самом Java.
            action_type::COLLAPSE_HERO_GATE => {}
            // `TriggerControl.java:317-321`: `gameController
            // .setEffectGeneratorEnabled(generatorId, available == 1)` —
            // per-generator переключение по сохранённому `id`
            // (`EffectGeneratorsController.setEnabled`; общий флаг мира
            // триггер больше не трогает).
            action_type::TOGGLE_EFFECT_GENERATOR => {
                let generator_id = data_u32(&data, "generatorId") as i32;
                world.set_effect_generator_enabled(generator_id, data_u32(&data, "available") == 1);
            }
            // DK2's explicit object action (OpenKeeper scottyhutch/429bec65):
            // the reader passes unsigned map coordinates straight to loadObject.
            action_type::CREATE_PORTAL_GEM => {
                let kind = data_u32(&data, "objectId") as u8;
                let owner = data_u32(&data, "playerId") as u8;
                let x = data_u32(&data, "posX") as u16;
                let y = data_u32(&data, "posY") as u16;
                if kwd.objects.as_ref().is_some_and(|defs| defs.contains_key(&kind)) && world.tile(x,y).is_some() {
                    world.place_level_gem(kwd, kind, owner, [f32::from(x), crate::world::object_position_y(kind), f32::from(y)]);
                }
            }
            // CreatureTriggerControl.java:158–161.
            action_type::ATTACH_PORTAL_GEM => {
                if let Some(TriggerInstance::Creature(id)) = self.instance {
                    world.portal_gem_creatures.insert(id);
                }
            }
            // `PlayerTriggerControl.java:339-345`: `endGame(playerId, win)` —
            // результат фиксируется один раз (`Keeper::claim_result_with`),
            // первый выигрывает; вывод — `World::game_result`. В Java
            // обработчик живёт в PlayerTriggerControl и наследуется
            // creature/door/object деревьями, но не уровнем/AP/party.
            action_type::WIN_GAME | action_type::LOSE_GAME => {
                if let Some(player_id) = self.player_id {
                    let win = action == action_type::WIN_GAME;
                    world.claim_level_result(kwd, player_id, win);
                }
            }
            // `CreatureTriggerControl.java:212-230` (targetId: 0 = Off,
            // 1 = Kill, 2 = Imprison, 3 = Convert) + `PlayerTriggerControl
            // .java:401-408` (`makeObjectiveOff` — пустой TODO оригинала).
            // The trigger owns the objective, even when no renderer runs.
            action_type::MAKE_OBJECTIVE => {
                if let Some(player_id) = self.player_id {
                    let target_id = data_u16(&data, "targetId");
                    let creature_id = match self.instance {
                        Some(TriggerInstance::Creature(id)) => Some(id),
                        _ => None,
                    };
                    if let (Some(id), Some(objective)) =
                        (creature_id, player_objective_from_target(target_id))
                    {
                        world.set_player_objective(id, objective);
                    }
                    events.push(TriggerEvent::MakeObjective {
                        player_id, target_id, creature_id, trigger_id,
                    });
                }
            }
            // Камера/GUI (`PlayerTriggerControl.java:373-479`): мировая часть
            // (flash/reveal тайлов AP) выполняется сразу, остальное — события
            // для рендер-батча. Владение (`is_possession`) подавляет камеру,
            // как в Java (`followCameraPath`/`rotate...`/`zoomToAP`/
            // `setWidescreenMode`/`ZOOM_TO`).
            action_type::FLASH_BUTTON => {
                if let Some(player_id) = self.player_id {
                    events.push(TriggerEvent::FlashButton {
                        button_type: data_u32(&data, "type"),
                        target_id: data_u16(&data, "targetId"),
                        available: data_u32(&data, "available") != 0,
                        value: data_u32(&data, "value"),
                        player_id,
                        trigger_id,
                    });
                }
            }
            action_type::FLASH_ACTION_POINT => {
                if let Some(player_id) = self.player_id {
                    if let Some((_, points)) =
                        action_point_context(world, data_u32(&data, "actionPointId"))
                    {
                        let available = data_u32(&data, "available") != 0;
                        let time = data_u32(&data, "value");
                        if available {
                            // `MapController.flashTiles(points, playerId, time)`:
                            // мигание с таймером, по истечении тайлы гаснут.
                            // Смена мигания уходит рендеру как изменение тайла
                            // (`onTileFlash` в Java).
                            for &(x, y) in &points {
                                let changed = world.tile_mut(x, y).is_some_and(|tile| {
                                    if tile.is_flashed(player_id) {
                                        false
                                    } else {
                                        tile.set_flashed(true, player_id);
                                        true
                                    }
                                });
                                if changed {
                                    world.mark_tag_changed((x, y));
                                }
                            }
                            if time > 0 {
                                world.add_flash_control(points, player_id, time as f32);
                            }
                        } else {
                            // `unFlashTiles`: без таймера, только ещё мигающие.
                            for &(x, y) in &points {
                                let changed = world.tile_mut(x, y).is_some_and(|tile| {
                                    if tile.is_flashed(player_id) {
                                        tile.set_flashed(false, player_id);
                                        true
                                    } else {
                                        false
                                    }
                                });
                                if changed {
                                    world.mark_tag_changed((x, y));
                                }
                            }
                        }
                    }
                }
            }
            action_type::REVEAL_ACTION_POINT => {
                if let Some(player_id) = self.player_id {
                    if let Some((_, points)) =
                        action_point_context(world, data_u32(&data, "actionPointId"))
                    {
                        // Java MapController sends a player-scoped reveal/conceal.
                        world.reveal_script_tiles_for(
                            player_id, &points, data_u32(&data, "available") == 0,
                        );
                    }
                }
            }
            action_type::FOLLOW_CAMERA_PATH => {
                if let Some(player_id) = self.player_id.filter(|&id| state.accepts(id)) {
                    if !keeper_is_possessing(world, player_id) {
                        if let Some((position, _)) =
                            action_point_context(world, data_u32(&data, "actionPointId"))
                        {
                            // Ставим флаг до обхода соседних условий и до следующего такта,
                            // даже если рендер заберёт события только через несколько тактов.
                            state.in_transition = state.local_player.is_some();
                            state.transition_epoch=state.transition_epoch.wrapping_add(1);
                            events.push(TriggerEvent::FollowCameraPath {
                                path_id: data_u16(&data, "pathId"),
                                action_point_id: data_u32(&data, "actionPointId"),
                                position,
                                player_id,
                                trigger_id,
                            });
                        }
                    }
                }
            }
            action_type::ZOOM_TO_ACTION_POINT => {
                if let Some(player_id) = self.player_id {
                    if !keeper_is_possessing(world, player_id) {
                        // Java `zoomToAP` читает `targetId`, не `actionPointId`.
                        let action_point_id = u32::from(data_u16(&data, "targetId"));
                        if action_point_id != 0 {
                            if let Some((position, _)) =
                                action_point_context(world, action_point_id)
                            {
                                events.push(TriggerEvent::ZoomToActionPoint {
                                    action_point_id,
                                    position,
                                    player_id,
                                    trigger_id,
                                });
                            }
                        }
                    }
                }
            }
            action_type::ROTATE_AROUND_ACTION_POINT => {
                if let Some(player_id) = self.player_id {
                    if !keeper_is_possessing(world, player_id) {
                        if let Some((position, _)) =
                            action_point_context(world, data_u32(&data, "actionPointId"))
                        {
                            events.push(TriggerEvent::RotateAroundActionPoint {
                                action_point_id: data_u32(&data, "actionPointId"),
                                position,
                                relative: data_u32(&data, "available") == 0,
                                angle: data_u32(&data, "angle"),
                                time: data_u32(&data, "time"),
                                player_id,
                                trigger_id,
                            });
                        }
                    }
                }
            }
            action_type::DISPLAY_OBJECTIVE => {
                if let Some(player_id) = self.player_id {
                    let action_point_id = data_u32(&data, "actionPointId");
                    let position = if keeper_is_possessing(world, player_id) {
                        None
                    } else {
                        action_point_context(world, action_point_id)
                            .map(|(position, _)| position)
                    };
                    events.push(TriggerEvent::DisplayObjective {
                        objective_id: data_u32(&data, "objectiveId"),
                        action_point_id,
                        position,
                        player_id,
                        trigger_id,
                    });
                }
            }
            action_type::SET_WIDESCREEN_MODE => {
                if let Some(player_id) = self.player_id {
                    if !keeper_is_possessing(world, player_id) {
                        events.push(TriggerEvent::SetWidescreenMode {
                            available: data_u32(&data, "available") != 0,
                            player_id,
                            trigger_id,
                        });
                    }
                }
            }
            action_type::ZOOM_TO => {
                if let Some(TriggerInstance::Creature(id)) = self.instance {
                    let player_id = player_id_or_keeper1(self.player_id.unwrap_or(0));
                    if !keeper_is_possessing(world, player_id) {
                        events.push(TriggerEvent::ZoomToCreature {
                            creature_id: id,
                            player_id,
                            trigger_id,
                        });
                    }
                }
            }
            // `PlayerTriggerControl.java:340-343`: в Java пусто
            // (`value` 0 = Off), no-op — паритет.
            action_type::SET_SLAPS_LIMIT => {
                let _ = data_u32(&data, "value");
            }
            other => {
                // TODO(Java TriggerControl.java:202-354,
                // PlayerTriggerControl.java:339-511,
                // CreatureTriggerControl.java:152-239): прочие действия
                // (`SEND_TO_AP`, `INFORMATION`, `SET_MUSIC_LEVEL`, ...)
                // в Java пустые или требуют подсистем, которых в офлайн-
                // `World` нет.
                let _ = (other, trigger_id);
            }
        }
    }
}

/// Значение `MAKE_OBJECTIVE` → `PlayerObjective`: `targetId` 0 = Off,
/// 1 = Kill, 2 = Imprison, 3 = Convert (`CreatureTriggerControl:217-230`).
/// Внешний `None` — неподдержанное значение (Java switch без default).
fn player_objective_from_target(target_id: u16) -> Option<Option<u8>> {
    match target_id {
        0 => Some(None),
        1 => Some(Some(1)),
        2 => Some(Some(2)),
        3 => Some(Some(3)),
        _ => None,
    }
}

/// `setTypeAvailable(type, available)` у Java-контроллеров доступности:
/// существующая запись меняет `discovered` на `available`, недоступность
/// убирает запись из списка (как `set_available` в `world::research`).
fn set_make_available(keeper: &mut Keeper, kind: ResearchableType, id: i16, available: bool) {
    if let Some(entry) = keeper.available_researchable_mut(kind, id) {
        entry.set_discovered(available);
        if !available {
            keeper.remove_available_researchable(kind, id);
        }
    } else if available {
        let entry = if kind == ResearchableType::Spell {
            ResearchableEntity::player_spell(id, true)
        } else {
            ResearchableEntity::with_discovered(id, true, kind)
        };
        keeper.add_available_researchable(entry);
    }
}

fn data_u32(data: &UserData, key: &str) -> u32 {
    data.get(key).copied().unwrap_or(0)
}

fn data_u16(data: &UserData, key: &str) -> u16 {
    data_u32(data, key) as u16
}

/// Контекст AP для камерных действий: центр (`WorldUtils
/// .ActionPointToVector2f`, float) и тайлы на карте (как циклы Java).
type ActionPointContext = ([f32; 2], Vec<(u16, u16)>);

fn action_point_context(
    world: &World,
    action_point_id: u32,
) -> Option<ActionPointContext> {
    let ap = world
        .action_points()
        .iter()
        .find(|ap| u32::from(ap.id) == action_point_id)?;
    let centre = [
        (ap.start_x + ap.end_x) as f32 / 2.0,
        (ap.start_y + ap.end_y) as f32 / 2.0,
    ];
    // Java `ActionPoint.getPoints`: прямоугольник как есть, без отсева
    // по границам карты (тайл за картой отбрасывает потребитель).
    let mut points = Vec::new();
    for x in ap.start_x..=ap.end_x {
        for y in ap.start_y..=ap.end_y {
            if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                points.push((x, y));
            }
        }
    }
    Some((centre, points))
}

/// `PlayerTriggerControl.isPossessing`: хранитель вселён в существо —
/// камера не двигается (DKII).
fn keeper_is_possessing(world: &World, player_id: u8) -> bool {
    world.keeper(player_id).is_some_and(Keeper::is_possession)
}

/// Тайлы прямоугольника AP, существующие на карте.
fn ap_tiles<'a>(
    ap: &WorldActionPoint,
    world: &'a World,
) -> impl Iterator<Item = &'a crate::world::TileState> {
    let mut points = Vec::new();
    for x in ap.start_x..=ap.end_x {
        for y in ap.start_y..=ap.end_y {
            if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                points.push((x, y));
            }
        }
    }
    points
        .into_iter()
        .filter_map(move |(x, y)| world.tile(x, y))
}

/// Порт `TriggerControl.getTargetValue`.
fn target_value(base: i32, value: i32, flags: u32) -> i32 {
    if flags & flag_action_type::EQUAL != 0 {
        value
    } else if flags & flag_action_type::PLUS != 0 {
        base + value
    } else if flags & flag_action_type::MINUS != 0 {
        base - value
    } else {
        // Java: `logger.warning("Unsupported target flag type")` и 0.
        0
    }
}

/// Порт `TriggerControl.compare` (`TriggerControl.java:356-378`): Java
/// принимает `float` — все вызовы (`PlayerTriggerControl.java:323`,
/// `ActionPointTriggerControl.java:188`, `PartyTriggerControl.java:89`,
/// `CreatureTriggerControl.java:146`) передают int, расширяющийся во float,
/// поэтому на значениях выше 2²⁴ соседние величины сравниваются как равные
/// (см. комментарий «Many Prison counters can exceed float's exact integer
/// range» в `PlayerTriggerControl.java:300-304`).
fn compare(target: i32, comparison: Option<u8>, value: i32) -> bool {
    compare_f32(target as f32, comparison, value as f32)
}

/// Порт `TriggerControl.compare` (float-вариант; Java-сигнатура
/// `compare(float, ComparisonType, float)`).
fn compare_f32(target: f32, comparison: Option<u8>, value: f32) -> bool {
    let Some(comparison) = comparison else {
        return false;
    };
    match comparison {
        comparison_type::LESS_THAN => target < value,
        comparison_type::LESS_OR_EQUAL_TO => target <= value,
        comparison_type::EQUAL_TO => target == value,
        comparison_type::GREATER_THAN => target > value,
        comparison_type::GREATER_OR_EQUAL_TO => target >= value,
        comparison_type::NOT_EQUAL_TO => target != value,
        comparison_type::NONE => false,
        other => {
            let _ = other;
            false
        }
    }
}

/// Only SlapSystem records an action in the playable Java PlayerStatsControl.
/// Pickup/drop still reach the client event bus, not these historical counters.
#[derive(Debug, Default)]
pub(crate) struct HandEventRecorder {
    events: Vec<GameEvent>,
}

impl GameEventListener for HandEventRecorder {
    fn on_game_event(&mut self, event: &GameEvent) {
        // Java emits pickup/drop on the client bus, but only SlapSystem
        // feeds PlayerStatsControl in the playable path.
        if event.event_type == GameEventType::Slapped {
            self.events.push(event.clone());
        }
    }
}

/// Порт `TriggerControl` для уровня и `PlayerTriggerLogicController` для
/// игроков. Держит общее `LevelInfo` (флаги/таймеры/лимит/счёт) и очередь
/// событий.
#[derive(Debug, Default)]
pub struct TriggerSystem {
    state: TriggerState,
    /// Уровневый `TriggerControl` (`GameController.triggerControl`):
    /// тикает первым, до контроллеров экземпляров и игроков.
    level_control: Option<TriggerControl>,
    /// Игроковые `PlayerTriggerControl` (`PlayerTriggerLogicController`):
    /// тикают последними.
    player_controls: Vec<TriggerControl>,
    /// Контролы, привязанные к экземплярам (`Thing.*.trigger_id`).
    instance_controls: Vec<TriggerControl>,
    /// Ключ `(тип экземпляра, triggerId)` → индекс в `instance_controls`.
    /// Java `AbstractThingTriggerLogicController` хранит один контрол на
    /// `triggerId` и перепривязывает его к последнему появившемуся экземпляру.
    instance_keys: HashMap<(TriggerInstanceKind, u16), usize>,
    /// Экземпляры, для которых контрол уже создан/предпринята попытка.
    bound_instances: HashSet<TriggerInstance>,
    events: Vec<TriggerEvent>,
    loaded: bool,
    /// Есть ли в `KwdFile.triggers` хоть одно дерево.
    has_triggers: bool,
    /// Накопитель событий руки (шина U34).
    hand_events: Arc<Mutex<HandEventRecorder>>,
    /// Слушатель `hand_events` зарегистрирован в `World`.
    hand_listener_added: bool,
    /// Собственный порт `PlayerStatsControl` по хранителям.
    hand_stats: BTreeMap<u8, PlayerStatsControl>,
    creature_census: CreatureCensus,
}

impl TriggerSystem {
    pub fn new() -> Self {
        Self::default()
    }

    /// Такт контроллера игры: как `GameController.processTick`
    /// (`GameController.java:299-309`) — сперва лимит и таймеры, затем
    /// деревья триггеров. Все данные для условий читаются из `world`.
    pub fn tick(
        &mut self,
        kwd: &KwdFile,
        world: &mut World,
        game_time: f64,
        tpf: f32,
    ) {
        if !self.loaded {
            self.loaded = true;
            self.load(kwd, world);
        }
        self.state.tick(tpf);

        // Без деревьев триггеров условия никто не читает: не строим снимок
        // мира каждый такт (это важно для длинных парити-прогонов).
        if !self.has_triggers {
            self.state.pressed.clear();
            return;
        }

        // Bind new non-creature things. Creature bindings update at their own
        // Java-equivalent phase below, after level and hero-party actions.
        self.sync_new_instances(kwd, world);

        // Шина `U34`: события руки публикуются мировой логикой до такта
        // триггеров, поэтому подписываемся один раз и разбираем накопленное.
        if !self.hand_listener_added {
            let concrete: Arc<Mutex<HandEventRecorder>> = Arc::clone(&self.hand_events);
            let listener: GameEventListenerRef = concrete;
            world.add_game_event_listener(listener);
            self.hand_listener_added = true;
        }
        self.drain_hand_events(world);

        self.creature_census = creature_census(kwd, world);
        let mut read = TriggerRead::new(&self.hand_stats, &self.creature_census);
        // Порядок `GameController.processTick` (`GameController.java:305-311`):
        // уровень, затем Party, Creature, Object, Door, ActionPoint,
        // игроковые контролы (`PlayerTriggerLogicController` в списке последним).
        if let Some(level) = &mut self.level_control {
            level.update(&mut self.state, game_time, &mut read, kwd, world, &mut self.events);
        }
        for kind in [
            TriggerInstanceKind::HeroParty,
            TriggerInstanceKind::Creature,
            TriggerInstanceKind::Object,
            TriggerInstanceKind::Door,
            TriggerInstanceKind::ActionPoint,
        ] {
            if kind == TriggerInstanceKind::Creature {
                if let Some(triggers) = &kwd.triggers {
                    Self::bind_creature_controls(
                        triggers, world, &mut self.instance_controls,
                        &mut self.instance_keys, &mut self.bound_instances,
                    );
                }
            }
            for control in &mut self.instance_controls {
                if control.instance_kind == Some(kind) {
                    control.update(&mut self.state, game_time, &mut read, kwd, world, &mut self.events);
                }
            }
        }
        let state = &mut self.state;
        let events = &mut self.events;
        for control in &mut self.player_controls {
            control.update(state, game_time, &mut read, kwd, world, events);
        }
        state.pressed.clear();
    }

    /// MapController.damageTile sends both breach notifications inline, before
    /// replacing the terrain. Share the same player trees/flags as polling.
    pub(crate) fn on_breach(
        &mut self, kwd: &KwdFile, world: &mut World, owner: u8, attacker: u8,
    ) {
        if !self.loaded {
            self.loaded = true;
            self.load(kwd, world);
            self.creature_census = creature_census(kwd, world);
        }
        self.drain_hand_events(world);
        let game_time = world.game_time();
        let mut read = TriggerRead::new(&self.hand_stats, &self.creature_census);
        for (event, player) in [
            (target_type::PLAYER_DUNGEON_BREACHED, owner),
            (target_type::PLAYER_ENEMY_BREACHED, attacker),
        ] {
            for control in &mut self.player_controls {
                if control.player_id == Some(player) {
                    control.run_breach(event, &mut self.state, &mut read, kwd, world,
                        &mut self.events, game_time);
                }
            }
        }
    }

    /// Record slaps for the creature owner (Java SlapSystem).
    fn drain_hand_events(&mut self, world: &World) {
        let mut recorder = self
            .hand_events
            .lock()
            .expect("hand event recorder mutex poisoned");
        for event in recorder.events.drain(..) {
            let Some(GameEventEntity::Creature(id)) = event.entity else {
                continue;
            };
            let Some(creature) = world.creature(id) else {
                continue;
            };
            self.hand_stats.entry(creature.owner_id).or_default()
                .creature_slapped_id(creature.creature_id);
        }
    }

    fn load(&mut self, kwd: &KwdFile, world: &World) {
        let Some(triggers) = kwd.triggers.as_ref() else {
            return;
        };
        self.has_triggers = !triggers.is_empty();
        // Уровневый `TriggerControl` создаётся первым (`GameController.java:179-182`).
        if let Some(level) = kwd.level.as_ref() {
            self.level_control =
                TriggerControl::load(triggers, level.trigger_id, None);
        }
        // `PlayerTriggerLogicController`: по `Player.triggerId` участников.
        let mut ids: Vec<u8> = world.players.iter().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let trigger_id = kwd
                .players
                .as_ref()
                .and_then(|players| players.get(&id))
                .map_or(0, |player| player.trigger_id);
            if let Some(control) = TriggerControl::load(triggers, trigger_id, Some(id)) {
                self.player_controls.push(control);
            }
        }
        // Java CreatureTriggerLogicController creates controls from authored
        // things (including party members whose entities have not spawned).
        // Its type passes are ordered Good -> Keeper -> Neutral -> HeroParty.
        let mut authored = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for thing in kwd.things.iter().flatten() {
            match thing {
                Thing::GoodCreature(c) =>
                    authored[0].push((c.base.trigger_id, GOOD_PLAYER_ID as u8)),
                Thing::KeeperCreature(c) =>
                    authored[1].push((c.base.trigger_id, c.player_id)),
                Thing::NeutralCreature(c) =>
                    authored[2].push((c.trigger_id, NEUTRAL_PLAYER_ID)),
                Thing::HeroParty(party) => authored[3].extend(
                    party.hero_party_members.iter().map(|c| (c.base.trigger_id, GOOD_PLAYER_ID as u8)),
                ),
                _ => {}
            }
        }
        for (id, owner) in authored.into_iter().flatten() {
            self.load_authored_thing(triggers, TriggerInstanceKind::Creature, id, owner);
        }
        // The Java Object/Door controllers own a KWD trigger even when its
        // Thing could not be placed. Player/level branches of the tree are
        // active; instance-only predicates require a bound entity.
        for thing in kwd.things.iter().flatten() {
            match thing {
                Thing::Object(object) => self.load_authored_thing(
                    triggers, TriggerInstanceKind::Object, object.trigger_id, object.player_id,
                ),
                Thing::Door(door) => self.load_authored_thing(
                    triggers, TriggerInstanceKind::Door, door.trigger_id, door.player_id,
                ),
                _ => {}
            }
        }
        self.load_instance_controls(triggers, world, false);
    }

    fn load_authored_thing(
        &mut self, triggers: &[Trigger], kind: TriggerInstanceKind, trigger_id: u16, owner: u8,
    ) {
        let key = (kind, trigger_id);
        if let Some(&index) = self.instance_keys.get(&key) {
            self.instance_controls[index].player_id = Some(owner);
        } else if let Some(mut control) = TriggerControl::load(triggers, trigger_id, Some(owner)) {
            control.instance_kind = Some(kind);
            self.instance_keys.insert(key, self.instance_controls.len());
            self.instance_controls.push(control);
        }
    }

    fn bind_creature_controls(
        triggers: &[Trigger],
        world: &World,
        controls: &mut Vec<TriggerControl>,
        keys: &mut HashMap<(TriggerInstanceKind, u16), usize>,
        bound: &mut HashSet<TriggerInstance>,
    ) {
        // Existing ordinary things use the same category binding order.
        // For authored member controls the player context stays fixed when a
        // creature (including the next wave) is bound to the existing tree.
        let creatures: Vec<(WorldCreatureId, u8, bool, Option<u16>)> = world
            .creatures()
            .map(|(id, creature)| {
                (
                    id,
                    creature.owner_id,
                    creature.party_id.is_some(),
                    creature.trigger_id,
                )
            })
            .collect();
        let categories: [fn(u8, bool) -> bool; 4] = [
            |owner, member| owner == GOOD_PLAYER_ID as u8 && !member,
            |owner, member| owner >= KEEPER1_ID as u8 && !member,
            |owner, member| owner == NEUTRAL_PLAYER_ID && !member,
            |_, member| member,
        ];
        for in_category in categories {
            for &(id, owner_id, party_member, trigger_id) in &creatures {
                if !in_category(owner_id, party_member) {
                    continue;
                }
                let Some(trigger_id) = trigger_id else {
                    continue;
                };
                let instance = TriggerInstance::Creature(id);
                if !bound.insert(instance) {
                    continue;
                }
                let key = (TriggerInstanceKind::Creature, trigger_id);
                if let Some(&index) = keys.get(&key) {
                    let control = &mut controls[index];
                    control.bind_instance(instance, control.player_id);
                } else if let Some(mut control) = TriggerControl::load(triggers, trigger_id, Some(owner_id)) {
                    control.bind_instance(instance, Some(owner_id));
                    keys.insert(key, controls.len());
                    controls.push(control);
                }
            }
        }
    }

    /// Bind non-creature things, or skip those handled on earlier ticks.
    fn load_instance_controls(&mut self, triggers: &[Trigger], world: &World, only_new: bool) {
        // `ObjectTriggerLogicController`: `Thing.Object.trigger_id`.
        for (id, trigger_id) in world.object_trigger_ids() {
            let instance = TriggerInstance::Object(id);
            if only_new && self.bound_instances.contains(&instance) {
                continue;
            }
            if let Some(object) = world.object(id) {
                self.add_instance_control(
                    triggers,
                    trigger_id,
                    Some(object.owner_id),
                    instance,
                    true,
                );
            }
        }
        // `DoorTriggerLogicController`: `Thing.Door.trigger_id`.
        for (id, trigger_id) in world.door_trigger_ids() {
            let instance = TriggerInstance::Door(id);
            if only_new && self.bound_instances.contains(&instance) {
                continue;
            }
            if let Some(door) = world.door(id) {
                self.add_instance_control(
                    triggers,
                    trigger_id,
                    Some(door.owner_id),
                    instance,
                    true,
                );
            }
        }
        // `ActionPointTriggerLogicController`: контрол на каждый AP.
        for (index, point) in world.action_points().iter().enumerate() {
            let instance = TriggerInstance::ActionPoint(index);
            if point.trigger_id == 0
                || (only_new && self.bound_instances.contains(&instance))
            {
                continue;
            }
            // AP-контрол в Java extends TriggerControl (не PlayerTriggerControl).
            self.add_instance_control(triggers, point.trigger_id, None, instance, false);
        }
        // `PartyTriggerLogicController`: контрол на каждую партию.
        for (index, party) in world.hero_parties().iter().enumerate() {
            let instance = TriggerInstance::HeroParty(index);
            if party.trigger_id == 0
                || (only_new && self.bound_instances.contains(&instance))
            {
                continue;
            }
            self.add_instance_control(triggers, party.trigger_id, None, instance, false);
        }
    }

    /// Динамический аналог `AbstractThingTriggerLogicController`:
    /// `entities.applyChanges()` → `processAddedEntities`.
    fn sync_new_instances(&mut self, kwd: &KwdFile, world: &World) {
        let Some(triggers) = kwd.triggers.as_ref() else {
            return;
        };
        self.load_instance_controls(triggers, world, true);
    }

    /// Добавить контрол экземпляра. При `dedup` один `triggerId` на тип
    /// экземпляра перепривязывается к последнему (Java `setThing`).
    fn add_instance_control(
        &mut self,
        triggers: &[Trigger],
        trigger_id: u16,
        player_id: Option<u8>,
        instance: TriggerInstance,
        dedup: bool,
    ) {
        let key = (instance.kind(), trigger_id);
        if dedup {
            if let Some(&index) = self.instance_keys.get(&key) {
                // Java setThing only replaces the entity; PlayerTriggerControl's
                // authoring owner must survive loot/capture/replacement.
                let control = &mut self.instance_controls[index];
                control.bind_instance(instance, control.player_id);
                self.bound_instances.insert(instance);
                return;
            }
        }
        let Some(mut control) = TriggerControl::load(triggers, trigger_id, player_id) else {
            // trigger_id == 0 — экземпляр не должен сюда попадать.
            self.bound_instances.insert(instance);
            return;
        };
        control.bind_instance(instance, player_id);
        let index = self.instance_controls.len();
        self.instance_controls.push(control);
        if dedup {
            self.instance_keys.insert(key, index);
        }
        self.bound_instances.insert(instance);
    }

    pub fn state(&self) -> &TriggerState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut TriggerState {
        &mut self.state
    }

    /// События действий с прошлого вызова `take_events`.
    pub fn events(&self) -> &[TriggerEvent] {
        &self.events
    }

    pub fn take_events(&mut self) -> Vec<TriggerEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn controls_len(&self) -> usize {
        usize::from(self.level_control.is_some()) + self.player_controls.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::triggers::{TriggerAction, TriggerCommon, TriggerGeneric};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    fn generic(
        id: u16,
        target: u32,
        comparison: Option<u8>,
        repeat_times: u8,
        id_next: u16,
        id_child: u16,
        data: &[(&str, u32)],
    ) -> Trigger {
        Trigger::Generic(TriggerGeneric {
            common: common(id, repeat_times, id_next, id_child, data),
            trigger_type: target,
            comparison,
        })
    }

    fn action(id: u16, action_type: u32, id_next: u16, data: &[(&str, u32)]) -> Trigger {
        Trigger::Action(TriggerAction {
            common: common(id, REPEAT_ALWAYS, id_next, 0, data),
            action_type,
        })
    }

    fn common(
        id: u16,
        repeat_times: u8,
        id_next: u16,
        id_child: u16,
        data: &[(&str, u32)],
    ) -> TriggerCommon {
        TriggerCommon {
            id,
            id_next,
            id_child,
            repeat_times,
            data: data
                .iter()
                .map(|(key, value)| ((*key).to_owned(), *value))
                .collect(),
        }
    }

    fn terrain(id: u8) -> Terrain {
        Terrain {
            terrain_id: id,
            // Базовый тайл не ownable: иначе `World::new` с пустым списком
            // игроков заменяет его на destroyed-местность 0. Целевая
            // местность действия `ALTER_TERRAIN_TYPE` — ownable.
            flags: if id == 2 { terrain_flag::OWNABLE } else { 0 },
            ..Terrain::default()
        }
    }

    fn map_tiles() -> Vec<Tile> {
        vec![Tile {
            terrain_id: 1,
            player_id: 0,
            bridge: BridgeTerrainType::None,
            unknown: 0,
        }]
    }

    fn level_kwd(triggers: Vec<Trigger>, trigger_id: u16) -> KwdFile {
        KwdFile {
            level: Some(LevelInfo {
                trigger_id,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: map_tiles(),
            }),
            terrain_tiles: Some([(1, terrain(1)), (2, terrain(2))].into()),
            triggers: Some(triggers),
            ..KwdFile::default()
        }
    }

    fn build_world(kwd: &KwdFile, players: &[u8]) -> World {
        World::new(kwd, players).expect("world")
    }

    fn always_active(id: u16, repeat_times: u8, id_next: u16, id_child: u16) -> Trigger {
        // LEVEL_TIME == 0: истинно на первом игровом такте.
        generic(
            id,
            target_type::LEVEL_TIME,
            Some(comparison_type::EQUAL_TO),
            repeat_times,
            id_next,
            id_child,
            &[("value", 0)],
        )
    }

    fn text_action(id: u16, id_next: u16, text_id: u32) -> Trigger {
        action(
            id,
            action_type::DISPLAY_TEXT_STRING,
            id_next,
            &[("textId", text_id)],
        )
    }

    /// Дерево игрока 3 вместо уровневого: `DISPLAY_TEXT_STRING` и прочие
    /// обработчики `PlayerTriggerControl` в уровневом дереве — no-op.
    fn player_tree_kwd(triggers: Vec<Trigger>, trigger_id: u16) -> KwdFile {
        use ok_assets::kwd::catalog::Player;

        let mut kwd = level_kwd(triggers, 0);
        kwd.players = Some(
            [(
                3,
                Player {
                    player_id: 3,
                    trigger_id,
                    ..Player::default()
                },
            )]
            .into(),
        );
        kwd
    }

    fn run_player(system: &mut TriggerSystem, kwd: &KwdFile, ticks: usize) {
        let mut world = build_world(kwd, &[3]);
        for _ in 0..ticks {
            system.tick(kwd, &mut world, 0.0, 1.0);
        }
    }

    /// `repeatTimes = 255` — всегда; `1` — действие отрабатывает один раз и
    /// удаляется; `2` — два раза, как `TriggerGenericData.subRepeatTimes`.
    #[test]
    fn repeat_times_255_is_forever_and_exhausted_actions_are_removed() {
        for (repeat_times, expected) in [(REPEAT_ALWAYS, 2), (1, 1), (2, 2)] {
            let kwd = player_tree_kwd(
                vec![
                    always_active(1, repeat_times, 0, 2),
                    text_action(2, 0, 42),
                ],
                1,
            );
            let mut system = TriggerSystem::new();
            run_player(&mut system, &kwd, 6);
            assert_eq!(
                system.events().len(),
                expected,
                "repeatTimes={repeat_times}"
            );
        }
    }

    /// `lastTrigger` не даёт первому условию захватывать обход каждый такт:
    /// после него проверяются следующие соседи (`TriggerControl.java:100-137`).
    #[test]
    fn last_trigger_walks_to_the_next_sibling_branch() {
        let kwd = player_tree_kwd(
            vec![
                always_active(1, REPEAT_ALWAYS, 3, 2),
                text_action(2, 0, 10),
                always_active(3, REPEAT_ALWAYS, 0, 4),
                text_action(4, 0, 20),
            ],
            1,
        );
        let mut system = TriggerSystem::new();
        run_player(&mut system, &kwd, 4);
        assert_eq!(
            system.events(),
            &[
                TriggerEvent::DisplayTextString {
                    player_id: 3,
                    text_id: 10,
                    trigger_id: 2
                },
                TriggerEvent::DisplayTextString {
                    player_id: 3,
                    text_id: 20,
                    trigger_id: 4
                },
            ]
        );
    }

    /// Условие `FLAG` открывает ветку только после действия `FLAG`.
    #[test]
    fn flag_condition_gates_action_and_flag_action_writes_state() {
        // Действие FLAG: флаг 3 = 7 (EQUAL == 0x8).
        let setter = player_tree_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::FLAG,
                    0,
                    &[
                        ("flagId", 3),
                        ("flag", flag_action_type::EQUAL),
                        ("value", 7),
                    ],
                ),
            ],
            1,
        );
        let mut system = TriggerSystem::new();
        run_player(&mut system, &setter, 2);
        assert_eq!(system.state().flag(3), 7);

        // Условие FLAG: flag[3] == 7.
        let conditional = player_tree_kwd(
            vec![
                generic(
                    1,
                    target_type::FLAG,
                    Some(comparison_type::EQUAL_TO),
                    REPEAT_ALWAYS,
                    0,
                    2,
                    &[("targetId", 3), ("flag", 1), ("value", 7)],
                ),
                text_action(2, 0, 77),
            ],
            1,
        );
        let mut system = TriggerSystem::new();
        run_player(&mut system, &conditional, 4);
        assert!(system.events().is_empty(), "флаг ещё не установлен");

        system.state_mut().set_flag(3, 7);
        run_player(&mut system, &conditional, 2);
        assert_eq!(
            system.events(),
            &[TriggerEvent::DisplayTextString {
                player_id: 3,
                text_id: 77,
                trigger_id: 2
            }]
        );
    }

    /// `INITIALIZE_TIMER` запускает таймер, а условие `TIMER` оценивает его
    /// время на игровом такте.
    #[test]
    fn timer_action_starts_timer_and_timer_condition_reads_it() {
        // INITIALIZE_TIMER timerId=5.
        let starter = player_tree_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::INITIALIZE_TIMER,
                    0,
                    &[("timerId", 5)],
                ),
            ],
            1,
        );
        let mut system = TriggerSystem::new();
        run_player(&mut system, &starter, 2);
        assert!(system.state().timer_active(5));
        run_player(&mut system, &starter, 2);
        assert_eq!(system.state().timer_time(5), 2.0);

        // TIMER targetId=5 >= 2.
        let conditional = player_tree_kwd(
            vec![
                generic(
                    1,
                    target_type::TIMER,
                    Some(comparison_type::GREATER_OR_EQUAL_TO),
                    REPEAT_ALWAYS,
                    0,
                    2,
                    &[("targetId", 5), ("flag", 1), ("value", 2)],
                ),
                text_action(2, 0, 9),
            ],
            1,
        );
        let mut system = TriggerSystem::new();
        system.state_mut().initialize_timer(5);
        run_player(&mut system, &conditional, 3);
        assert_eq!(
            system.events(),
            &[TriggerEvent::DisplayTextString {
                player_id: 3,
                text_id: 9,
                trigger_id: 2
            }]
        );
    }

    // ---- Условия уровня и игрока -------------------------------------------

    fn condition_active(
        trigger: Trigger,
        player_id: Option<u8>,
        snapshot: &TriggerSnapshot,
    ) -> bool {
        let control = TriggerControl::load(&[trigger], 1, player_id).expect("control");
        let kwd = level_kwd(Vec::new(), 0);
        let world = build_world(&kwd, &[]);
        control.is_active(
            1,
            &TriggerState::default(),
            snapshot,
            0.0,
            &kwd,
            &world,
        )
    }

    fn player_condition(
        target: u32,
        comparison: Option<u8>,
        player_id: u8,
        data: &[(&str, u32)],
        snapshot: &TriggerSnapshot,
    ) -> bool {
        condition_active(
            generic(1, target, comparison, REPEAT_ALWAYS, 0, 0, data),
            Some(player_id),
            snapshot,
        )
    }

    fn with_player(player_id: u8, player: PlayerSnapshot) -> TriggerSnapshot {
        let mut snapshot = TriggerSnapshot::default();
        snapshot.players.insert(player_id, player);
        snapshot
    }

    /// `TriggerControl.java:183-188`: `LEVEL_CREATURES`, `LEVEL_PAY_DAY` и
    /// `LEVEL_PLAYED` безусловно возвращают false независимо от снимка,
    /// значения и компаратора.
    #[test]
    fn level_creatures_pay_day_and_played_are_always_false_like_java() {
        let cases: [(u32, &[(&str, u32)]); 3] = [
            (target_type::LEVEL_CREATURES, &[("value", 0)]),
            (target_type::LEVEL_PAY_DAY, &[]),
            (target_type::LEVEL_PLAYED, &[("value", 0)]),
        ];
        for (target, data) in cases {
            for comparison in [
                None,
                Some(comparison_type::EQUAL_TO),
                Some(comparison_type::NOT_EQUAL_TO),
                Some(comparison_type::LESS_THAN),
                Some(comparison_type::GREATER_OR_EQUAL_TO),
            ] {
                assert!(
                    !condition_active(
                        generic(1, target, comparison, REPEAT_ALWAYS, 0, 0, data),
                        None,
                        &TriggerSnapshot::default(),
                    ),
                    "target={target}, comparison={comparison:?}"
                );
            }
        }
    }

    /// `PlayerTriggerControl.java:205-241`: золото, добытое золото и мана,
    /// значение или счётчик другого игрока.
    #[test]
    fn player_gold_gold_mined_and_mana_conditions() {
        let mut snapshot = with_player(
            3,
            PlayerSnapshot {
                gold: 100,
                gold_mined: 50,
                mana: 20,
                ..PlayerSnapshot::default()
            },
        );
        snapshot.players.insert(
            4,
            PlayerSnapshot {
                gold: 7,
                gold_mined: 8,
                mana: 9,
                ..PlayerSnapshot::default()
            },
        );
        for (target, current) in [
            (target_type::PLAYER_GOLD, 100),
            (target_type::PLAYER_GOLD_MINED, 50),
            (target_type::PLAYER_MANA, 20),
        ] {
            assert!(player_condition(
                target,
                Some(comparison_type::EQUAL_TO),
                3,
                &[("flag", 1), ("value", current)],
                &snapshot,
            ));
            assert!(!player_condition(
                target,
                Some(comparison_type::EQUAL_TO),
                3,
                &[("flag", 1), ("value", current + 1)],
                &snapshot,
            ));
            // `flag != 1`: target — свой счётчик, value — счётчик другого
            // игрока (`PlayerTriggerControl.java:210-215`).
            assert!(player_condition(
                target,
                Some(comparison_type::NOT_EQUAL_TO),
                3,
                &[("flag", 0), ("playerId", 4)],
                &snapshot,
            ));
        }
    }

    /// `PlayerTriggerControl.java:137-149`: `PLAYER_CREATURES` по типу и по
    /// другому игроку; тип 0 исключает бесов, как `getTypeCount`.
    #[test]
    fn player_creatures_condition_uses_type_and_player() {
        let mut own = PlayerSnapshot::default();
        own.creatures.insert(0, 5);
        own.creatures.insert(7, 3);
        let mut snapshot = with_player(3, own);
        let mut other = PlayerSnapshot::default();
        other.creatures.insert(0, 2);
        other.creatures.insert(7, 1);
        snapshot.players.insert(4, other);

        for (creature_id, value) in [(0, 5), (7, 3)] {
            assert!(player_condition(
                target_type::PLAYER_CREATURES,
                Some(comparison_type::EQUAL_TO),
                3,
                &[("creatureId", creature_id), ("flag", 1), ("value", value)],
                &snapshot,
            ));
        }
        // Свой счётчик (3) сравнивается со счётчиком другого игрока (1).
        assert!(player_condition(
            target_type::PLAYER_CREATURES,
            Some(comparison_type::GREATER_THAN),
            3,
            &[("creatureId", 7), ("flag", 0), ("playerId", 4)],
            &snapshot,
        ));
        // Отсутствующий тип считается нулём.
        assert!(player_condition(
            target_type::PLAYER_CREATURES,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("creatureId", 9), ("flag", 1), ("value", 0)],
            &snapshot,
        ));
        assert!(!player_condition(
            target_type::PLAYER_CREATURES,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("creatureId", 9), ("flag", 1), ("value", 1)],
            &snapshot,
        ));
    }

    /// `PlayerTriggerControl.java:151-157`: `PLAYER_ANGRY_CREATURES`.
    #[test]
    fn player_angry_creatures_condition() {
        let mut player = PlayerSnapshot::default();
        player.angry.insert(0, 4);
        player.angry.insert(7, 2);
        let snapshot = with_player(3, player);
        assert!(player_condition(
            target_type::PLAYER_ANGRY_CREATURES,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("creatureId", 0), ("value", 4)],
            &snapshot,
        ));
        assert!(player_condition(
            target_type::PLAYER_ANGRY_CREATURES,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("creatureId", 7), ("value", 2)],
            &snapshot,
        ));
        assert!(!player_condition(
            target_type::PLAYER_ANGRY_CREATURES,
            Some(comparison_type::GREATER_THAN),
            3,
            &[("creatureId", 7), ("value", 2)],
            &snapshot,
        ));
    }

    /// `PlayerTriggerControl.java:163-189`: комнаты и слэбы, тип 0 — все.
    #[test]
    fn player_rooms_and_room_slabs_conditions() {
        let mut player = PlayerSnapshot::default();
        player.rooms.insert(0, 4);
        player.rooms.insert(1, 3);
        player.slabs.insert(0, 30);
        player.slabs.insert(1, 22);
        let snapshot = with_player(3, player);
        for (target, key, value) in [
            (target_type::PLAYER_ROOMS, "roomId", 3),
            (target_type::PLAYER_ROOM_SLABS, "roomId", 22),
        ] {
            assert!(player_condition(
                target,
                Some(comparison_type::EQUAL_TO),
                3,
                &[(key, 1), ("flag", 1), ("value", value)],
                &snapshot,
            ));
        }
        assert!(player_condition(
            target_type::PLAYER_ROOMS,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("roomId", 0), ("flag", 1), ("value", 4)],
            &snapshot,
        ));
        assert!(player_condition(
            target_type::PLAYER_ROOM_SLABS,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("roomId", 0), ("flag", 1), ("value", 30)],
            &snapshot,
        ));
        // `PLAYER_ROOM_SIZE` в Java всегда false.
        assert!(!player_condition(
            target_type::PLAYER_ROOM_SIZE,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("roomId", 1), ("value", 0)],
            &snapshot,
        ));
    }

    fn room_instance(room_id: u8, coordinates: &[(u16, u16)]) -> crate::world::RoomInstance {
        crate::world::RoomInstance {
            room_id,
            terrain_id: 1,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: coordinates.to_vec(),
            owner_id: 3,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        }
    }

    fn room_definition(room_id: u8, objects: [u8; 8]) -> ok_assets::kwd::catalog::Room {
        ok_assets::kwd::catalog::Room {
            room_id,
            objects,
            ..Default::default()
        }
    }

    /// `RoomScriptFurnitureCounter`: Portal = 0, Prison = 0xFFFF, обычная
    /// комната — число тайлов.
    #[test]
    fn script_furniture_count_uses_native_room_ids() {
        let coordinates = [(0, 0), (1, 0), (0, 1), (1, 1)];
        let empty = std::iter::empty::<(u8, [f32; 3])>();
        assert_eq!(
            script_furniture_count(&room_instance(1, &coordinates), None, || empty),
            4
        );
        assert_eq!(
            script_furniture_count(
                &room_instance(3, &coordinates),
                None,
                std::iter::empty
            ),
            0,
            "Portal"
        );
        assert_eq!(
            script_furniture_count(
                &room_instance(11, &coordinates),
                None,
                std::iter::empty
            ),
            0xffff,
            "Prison"
        );
    }

    #[test]
    fn simple_room_counters_never_enumerate_world_objects() {
        let never = || -> std::iter::Empty<(u8, [f32; 3])> {
            panic!("world object scan not needed for this room")
        };
        let coords = [(0, 0)];
        for (id, result) in [(1, 1), (2, 1), (3, 0), (4, 1), (5, 1), (11, 65535), (13, 1), (16, 1)] {
            assert_eq!(script_furniture_count(&room_instance(id, &coords), None, never), result);
        }
        assert_eq!(script_furniture_count(&room_instance(6, &coords),
            Some(&room_definition(6, [0; 8])), never), 0);
    }

    /// `countConfiguredObjects`: Library добавляет 1 за непустую комнату,
    /// Torture Chamber — нет; типы берутся из первых шести `objects`.
    #[test]
    fn script_furniture_count_counts_configured_objects() {
        let coordinates = [(0, 0), (1, 0), (0, 1), (1, 1)];
        let definition = room_definition(6, [7, 0, 0, 0, 0, 0, 0, 0]);
        let furniture: [(u8, [f32; 3]); 4] = [
            (7, [0.0, 0.0, 0.0]),
            (7, [1.0, 0.0, 0.0]),
            (8, [0.0, 0.0, 1.0]), // тип не из списка
            (7, [9.0, 0.0, 9.0]), // вне комнаты
        ];
        assert_eq!(
            script_furniture_count(
                &room_instance(6, &coordinates),
                Some(&definition),
                || furniture.iter().copied()
            ),
            3,
            "два объекта + 1 за непустую библиотеку"
        );
        assert_eq!(
            script_furniture_count(
                &room_instance(12, &coordinates),
                Some(&definition),
                || furniture.iter().copied()
            ),
            2,
            "Torture Chamber без +1"
        );
        assert_eq!(
            script_furniture_count(
                &room_instance(6, &coordinates),
                Some(&room_definition(6, [0; 8])),
                || furniture.iter().copied()
            ),
            0,
            "нет настроенных типов"
        );
    }

    /// Temple/Combat Pit считают границу, Graveyard исключает склепы.
    #[test]
    fn script_furniture_count_counts_boundary_and_graveyard_crypts() {
        let mut coordinates = Vec::new();
        for y in 0..3 {
            for x in 0..3 {
                coordinates.push((x, y));
            }
        }
        let empty = std::iter::empty::<(u8, [f32; 3])>();
        assert_eq!(
            script_furniture_count(&room_instance(13, &coordinates), None, || empty),
            8,
            "3x3: 9 тайлов - 1 внутренний"
        );
        assert_eq!(
            script_furniture_count(
                &room_instance(16, &coordinates),
                None,
                std::iter::empty
            ),
            8,
            "Combat Pit"
        );
        assert_eq!(
            script_furniture_count(
                &room_instance(13, &[(0, 0), (1, 0), (0, 1), (1, 1)]),
                None,
                std::iter::empty
            ),
            4,
            "2x2: внутренних тайлов нет"
        );

        // Внутренний тайл 3x3 — центр; склеп на нём исключается.
        assert_eq!(
            script_furniture_count(
                &room_instance(14, &coordinates),
                None,
                std::iter::empty
            ),
            1
        );
        let crypt: [(u8, [f32; 3]); 1] = [(GRAVEYARD_CRYPT_ID, [1.0, 0.0, 1.0])];
        assert_eq!(
            script_furniture_count(
                &room_instance(14, &coordinates),
                None,
                || crypt.iter().copied()
            ),
            0,
            "склеп в центре"
        );
        let outside: [(u8, [f32; 3]); 1] = [(GRAVEYARD_CRYPT_ID, [9.0, 0.0, 9.0])];
        assert_eq!(
            script_furniture_count(
                &room_instance(14, &coordinates),
                None,
                || outside.iter().copied()
            ),
            1,
            "склеп вне комнаты не учитывается"
        );
    }

    /// `PlayerTriggerControl.java:295-304`: сравнение числа мебели;
    /// `roomId == 0` — все комнаты, отсутствующий компаратор — false.
    #[test]
    fn player_room_furniture_condition_matches_java() {
        let mut player = PlayerSnapshot::default();
        player.furniture.insert(0, 10);
        player.furniture.insert(6, 7);
        let snapshot = with_player(3, player);

        let cases: [(u8, u8, u32, bool); 7] = [
            (0u8, comparison_type::EQUAL_TO, 10, true),
            (0, comparison_type::NOT_EQUAL_TO, 10, false),
            (0, comparison_type::GREATER_THAN, 9, true),
            (6, comparison_type::GREATER_OR_EQUAL_TO, 7, true),
            (6, comparison_type::LESS_THAN, 8, true),
            (6, comparison_type::NOT_EQUAL_TO, 7, false),
            (6, comparison_type::GREATER_THAN, 7, false),
        ];
        for (room_id, comparison, value, expected) in cases {
            assert_eq!(
                player_condition(
                    target_type::PLAYER_ROOM_FURNITURE,
                    Some(comparison),
                    3,
                    &[("roomId", u32::from(room_id)), ("value", value)],
                    &snapshot,
                ),
                expected,
                "roomId={room_id}, comparison={comparison}"
            );
        }
        assert!(!player_condition(
            target_type::PLAYER_ROOM_FURNITURE,
            None,
            3,
            &[("roomId", 0), ("value", 0)],
            &snapshot
        ));
        assert!(
            player_condition(
                target_type::PLAYER_ROOM_FURNITURE,
                Some(comparison_type::EQUAL_TO),
                3,
                &[("roomId", 0), ("value", 0)],
                &TriggerSnapshot::default()
            ),
            "нет игрока — счётчик 0"
        );
    }

    /// Интеграция: `TriggerSnapshot::capture` считает мебель, реально
    /// построенную в комнате, и условие её читает.
    #[test]
    fn capture_counts_constructed_room_furniture() {
        use ok_assets::kwd::catalog::{room_flag, Room as RoomDefinition};

        let tiles = (0..9)
            .map(|_| Tile {
                terrain_id: 1,
                player_id: 3,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            })
            .collect();
        let kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 0,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            rooms_by_terrain_id: Some(
                [(
                    1,
                    RoomDefinition {
                        room_id: 6,
                        flags: room_flag::SPECIAL_TILES,
                        objects: [7, 0, 0, 0, 0, 0, 0, 0],
                        ..RoomDefinition::default()
                    },
                )]
                .into(),
            ),
            ..KwdFile::default()
        };
        let world = build_world(&kwd, &[3]);
        let snapshot = TriggerSnapshot::capture(&kwd, &world, &BTreeMap::new());
        let player = snapshot.player(3).expect("player");
        // Library: одна построенная единица мебели в центре + 1 за
        // непустую комнату (`RoomScriptFurnitureCounter`).
        assert_eq!(player.furniture_count(6), 2);
        assert_eq!(player.furniture_count(0), 2);
        assert!(player_condition(
            target_type::PLAYER_ROOM_FURNITURE,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("roomId", 6), ("value", 2)],
            &snapshot
        ));
        assert!(!player_condition(
            target_type::PLAYER_ROOM_FURNITURE,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("roomId", 6), ("value", 3)],
            &snapshot
        ));
    }

    #[test]
    fn java_player_trigger_stubs_never_open_branches() {
        let snapshot = with_player(3, PlayerSnapshot::default());
        for kind in [
            target_type::PLAYER_DOORS,
            target_type::PLAYER_TRAPS,
            target_type::PLAYER_HAPPY_CREATURES,
            target_type::PLAYER_CREATURES_KILLED,
            target_type::PLAYER_KILLS_CREATURES,
            target_type::PLAYER_CREATURES_AT_LEVEL,
        ] {
            assert!(!player_condition(kind, Some(comparison_type::EQUAL_TO), 3,
                &[("targetId", 0), ("flag", 1), ("value", 0)], &snapshot));
        }
    }

    #[test]
    fn global_make_spell_is_seen_by_player_tree_on_same_tick() {
        use ok_assets::kwd::catalog2::KeeperSpell;

        let mut kwd = player_tree_kwd(vec![
            generic(1, target_type::PLAYER_KEEPER_SPELL, None, 1, 3, 2,
                &[("targetId", 7), ("flag", 1)]),
            text_action(2, 0, 7),
            always_active(3, 1, 0, 4),
            text_action(4, 0, 99),
            action(10, action_type::MAKE, 0,
                &[("type", 5), ("available", 1), ("playerId", 3), ("targetId", 7)]),
        ], 1);
        kwd.level.as_mut().unwrap().trigger_id = 10;
        kwd.keeper_spells = Some([(7, KeeperSpell {
            keeper_spell_id: 7, ..KeeperSpell::default()
        })].into());
        let mut system = TriggerSystem::new();
        run_player(&mut system, &kwd, 2);
        assert_eq!(system.events(), &[TriggerEvent::DisplayTextString {
            player_id: 3, text_id: 7, trigger_id: 2,
        }]);
    }

    #[test]
    fn global_spawn_does_not_change_the_player_creature_index_until_its_next_phase() {
        use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
        let mut kwd = player_tree_kwd(vec![
            generic(1, target_type::PLAYER_CREATURES, Some(comparison_type::EQUAL_TO),
                1, 3, 2, &[("creatureId", 7), ("flag", 1), ("value", 1)]),
            text_action(2, 0, 7),
            always_active(3, 1, 0, 4),
            text_action(4, 0, 99),
            action(10, action_type::CREATE_CREATURE, 0,
                &[("creatureId", 7), ("playerId", 3), ("level", 1), ("posX", 0), ("posY", 0)]),
        ], 1);
        kwd.level.as_mut().unwrap().trigger_id = 10;
        kwd.creatures = Some([(7, Creature { creature_id: 7, attributes: CreatureAttributes {
            hp: 100, ..CreatureAttributes::default()
        }, ..Creature::default() })].into());
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 { system.tick(&kwd, &mut world, 0.0, 1.0); }
        assert_eq!(world.creatures().count(), 1);
        assert_eq!(system.events(), &[TriggerEvent::DisplayTextString {
            player_id: 3, text_id: 99, trigger_id: 4,
        }]);
    }

    #[test]
    fn matching_gui_button_press_is_ignored_like_java() {
        let kwd = player_tree_kwd(vec![
            generic(1, target_type::GUI_BUTTON_PRESSED, None, REPEAT_ALWAYS, 0, 2,
                &[("targetType", 4), ("targetId", 3)]),
            action(2, action_type::FLAG, 0,
                &[("flagId", 3), ("flag", flag_action_type::EQUAL), ("value", 7)]),
        ], 1);
        let mut system = TriggerSystem::new();
        system.state_mut().press_gui_button(3, 4, 3);
        run_player(&mut system, &kwd, 3);
        assert_eq!(system.state().flag(3), 0);
    }

    #[test]
    fn player_keeper_spell_condition() {
        let mut player = PlayerSnapshot::default();
        player.spells.insert(1, true);
        player.spells.insert(2, false);
        let snapshot = with_player(3, player);

        assert!(player_condition(
            target_type::PLAYER_KEEPER_SPELL,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("targetId", 1), ("flag", 1)],
            &snapshot,
        ));
        assert!(!player_condition(
            target_type::PLAYER_KEEPER_SPELL,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("targetId", 2), ("flag", 1)],
            &snapshot,
        ));
    }

    /// `PlayerTriggerControl.java:248-251`: `PLAYER_KILLED` по убийце.
    #[test]
    fn player_killed_condition_checks_killer() {
        let snapshot = with_player(
            3,
            PlayerSnapshot {
                destroyed: true,
                killer_id: 4,
                ..PlayerSnapshot::default()
            },
        );
        assert!(player_condition(
            target_type::PLAYER_KILLED,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("playerId", 4)],
            &snapshot,
        ));
        assert!(player_condition(
            target_type::PLAYER_KILLED,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("playerId", 0)],
            &snapshot,
        ));
        assert!(!player_condition(
            target_type::PLAYER_KILLED,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("playerId", 5)],
            &snapshot,
        ));
        assert!(!player_condition(
            target_type::PLAYER_KILLED,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("playerId", 4)],
            &with_player(3, PlayerSnapshot::default()),
        ));
    }

    // ---- Действия, поддержанные миром --------------------------------------

    /// `TriggerControl.java:299-305`: `ALTER_TERRAIN_TYPE` меняет местность
    /// и владельца тайла (позиция 1-based).
    #[test]
    fn alter_terrain_type_action_changes_terrain_and_owner() {
        let kwd = level_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::ALTER_TERRAIN_TYPE,
                    0,
                    &[
                        ("terrainId", 2),
                        ("playerId", 3),
                        ("posX", 1),
                        ("posY", 1),
                    ],
                ),
            ],
            1,
        );
        let mut world = build_world(&kwd, &[]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        let tile = world.tile(0, 0).expect("tile");
        assert_eq!(tile.terrain_id, 2);
        assert_eq!(tile.owner_id, 3);
    }

    /// `TriggerControl.java:333-338`: `CHANGE_ROOM_OWNER` захватывает
    /// комнату на тайле для игрока.
    #[test]
    fn change_room_owner_action_captures_room() {
        let kwd = level_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::CHANGE_ROOM_OWNER,
                    0,
                    &[("playerId", 4), ("posX", 1), ("posY", 1)],
                ),
            ],
            1,
        );
        let mut world = build_world(&kwd, &[]);
        world.rooms.push(crate::world::RoomInstance {
            room_id: 1,
            terrain_id: 1,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(0, 0)],
            owner_id: 3,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        world.tiles[0].room_id = Some(0);
        world.tiles[0].owner_id = 3;

        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.tile(0, 0).expect("tile").owner_id, 4);
        assert_eq!(world.rooms[0].owner_id, 4);
    }

    // ---- Триггеры экземпляров (U27/U26) ------------------------------------

    /// Мир 2×1, своя земля игрока 3; двери-баррикады (стены не нужны).
    fn instance_kwd(triggers: Vec<Trigger>, things: Vec<ok_assets::kwd::things::Thing>) -> KwdFile {
        use ok_assets::kwd::catalog2::{door_flag, Door as DoorDefinition};

        KwdFile {
            level: Some(LevelInfo {
                trigger_id: 0,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 2,
                height: 1,
                tiles: (0..2)
                    .map(|_| Tile {
                        terrain_id: 1,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            doors: Some(
                [(
                    1,
                    DoorDefinition {
                        flags: door_flag::IS_BARRICADE,
                        health: 100,
                        door_id: 1,
                        ..DoorDefinition::default()
                    },
                )]
                .into(),
            ),
            triggers: Some(triggers),
            things: Some(things),
            ..KwdFile::default()
        }
    }

    fn instance_door(trigger_id: u16) -> ok_assets::kwd::things::Thing {
        ok_assets::kwd::things::Thing::Door(ok_assets::kwd::things::DoorThing {
            pos_x: 0,
            pos_y: 0,
            trigger_id,
            door_id: 1,
            player_id: 3,
            ..ok_assets::kwd::things::DoorThing::default()
        })
    }

    /// U27: `trigger_id` сохраняется для `Thing.Door`/`Thing.Object`/
    /// `Thing.ActionPoint`/`Thing.HeroParty`.
    #[test]
    fn thing_trigger_ids_are_stored_on_world_instances() {
        use ok_assets::kwd::things::{ActionPoint, HeroParty, ObjectThing, Thing};

        let things = vec![
            instance_door(5),
            Thing::Object(ObjectThing {
                pos_x: 1,
                pos_y: 0,
                trigger_id: 6,
                object_id: 1,
                player_id: 3,
                ..ObjectThing::default()
            }),
            Thing::ActionPoint(ActionPoint {
                start_x: 0,
                start_y: 0,
                end_x: 1,
                end_y: 0,
                trigger_id: 7,
                id: 1,
                name: "ap".to_owned(),
                ..ActionPoint::default()
            }),
            Thing::HeroParty(HeroParty {
                trigger_id: 8,
                id: 1,
                name: "party".to_owned(),
                ..HeroParty::default()
            }),
        ];
        let kwd = instance_kwd(Vec::new(), things);
        let world = build_world(&kwd, &[3]);

        let (door_id, _) = world.doors_at((0, 0)).next().expect("door");
        assert_eq!(world.door_trigger_id(door_id), Some(5));

        let (object_id, _) = world.objects().next().expect("object");
        assert_eq!(world.object_trigger_id(object_id), Some(6));

        assert_eq!(world.action_points()[0].trigger_id, 7);
        assert_eq!(world.hero_parties()[0].trigger_id, 8);
    }

    #[test]
    fn authored_door_and_object_trees_run_unbound_and_keep_the_scenario_owner() {
        use ok_assets::kwd::things::ObjectThing;

        let mut kwd = instance_kwd(
            vec![
                always_active(5, 1, 12, 6),
                text_action(6, 0, 41),
                generic(12, target_type::DOOR_DESTROYED, None, 1, 0, 13, &[]),
                text_action(13, 0, 43),
                always_active(7, 1, 0, 8),
                text_action(8, 0, 42),
            ],
            vec![
                instance_door(5),
                Thing::Object(ObjectThing {
                    pos_x: 1, trigger_id: 7, object_id: 1, player_id: 3,
                    ..ObjectThing::default()
                }),
            ],
        );
        // The authored KWD is present even when these placements aren't in
        // the world. Do not confuse an unbound door with a destroyed door.
        let things = kwd.things.take();
        let mut world = build_world(&kwd, &[3, 4]);
        kwd.things = things;
        let mut system = TriggerSystem::new();
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 0.0);
        }
        assert_eq!(system.take_events(), [
            TriggerEvent::DisplayTextString { player_id: 3, text_id: 42, trigger_id: 8 },
            TriggerEvent::DisplayTextString { player_id: 3, text_id: 41, trigger_id: 6 },
        ]);
        let door_key = (TriggerInstanceKind::Door, 5);
        let object_key = (TriggerInstanceKind::Object, 7);
        let door_index = system.instance_keys[&door_key];
        let object_index = system.instance_keys[&object_key];
        assert!(system.instance_controls[door_index].instance.is_none());
        assert!(system.instance_controls[object_index].instance.is_none());

        let mut runtime = instance_kwd(Vec::new(), kwd.things.clone().unwrap());
        let Some(Thing::Object(object)) = runtime.things.as_mut().and_then(|things| things.get_mut(1)) else {
            panic!("object fixture");
        };
        object.player_id = 4;
        let mut world = build_world(&runtime, &[3, 4]);
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 0.0);
        }
        assert!(system.take_events().is_empty(), "one-shot branches were not reset on binding");
        assert_eq!(system.instance_controls[object_index].player_id, Some(3));
        assert!(matches!(system.instance_controls[object_index].instance, Some(TriggerInstance::Object(_))));
        let door = world.doors_at((0, 0)).next().unwrap().0;
        assert!(world.remove_door(door));
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 0.0);
        }
        assert_eq!(system.take_events(), [
            TriggerEvent::DisplayTextString { player_id: 3, text_id: 43, trigger_id: 13 },
        ]);
    }

    /// U27/U26: корень из `Thing.Door.trigger_id` привязан к двери, а
    /// `DOOR_DESTROYED` срабатывает после её удаления.
    #[test]
    fn door_destroyed_condition_fires_after_door_removal() {
        let kwd = instance_kwd(
            vec![
                generic(
                    5,
                    target_type::DOOR_DESTROYED,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    6,
                    &[],
                ),
                text_action(6, 0, 42),
            ],
            vec![instance_door(5)],
        );
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(system.events().is_empty(), "живая дверь не уничтожена");

        let door_id = world.doors_at((0, 0)).next().expect("door").0;
        assert!(world.remove_door(door_id));
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::DisplayTextString {
                player_id: 3,
                text_id: 42,
                trigger_id: 6
            }]
        );
    }

    /// U26: `AP_CLAIM_ALL_OF` читает владельцев тайлов прямоугольника AP.
    #[test]
    fn action_point_claim_all_condition_reads_map_tiles() {
        use ok_assets::kwd::things::{ActionPoint, Thing};

        let kwd = instance_kwd(
            vec![
                generic(
                    7,
                    target_type::AP_CLAIM_ALL_OF,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    8,
                    &[("playerId", 3)],
                ),
                // AP-дерево — `TriggerControl`: DISPLAY_TEXT_STRING там no-op,
                // срабатывание проверяем действием FLAG.
                action(
                    8,
                    action_type::FLAG,
                    0,
                    &[
                        ("flagId", 9),
                        ("flag", flag_action_type::EQUAL),
                        ("value", 55),
                    ],
                ),
            ],
            vec![Thing::ActionPoint(ActionPoint {
                start_x: 0,
                start_y: 0,
                end_x: 1,
                end_y: 0,
                trigger_id: 7,
                id: 1,
                ..ActionPoint::default()
            })],
        );
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(system.state().flag(9), 55);
        assert!(system.take_events().is_empty());
    }

    // ---- Действия существ и союзов (U25) -----------------------------------

    /// Мир 2×1 с существом игрока 3 и `trigger_id` из `Thing.KeeperCreature`.
    fn creature_instance_kwd(
        triggers: Vec<Trigger>,
        trigger_id: u16,
        hunger_fill: u8,
    ) -> KwdFile {
        use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
        use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};

        let creature = Creature {
            creature_id: 1,
            attributes: CreatureAttributes {
                width: 0.75,
                height: 0.75,
                hp: 100,
                speed: 2.0,
                run_speed: 3.0,
                // Голод существует только при `hungerFill > 0`.
                hunger_rate: 10.0,
                hunger_fill,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        };
        KwdFile {
            level: Some(LevelInfo {
                trigger_id: 0,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 2,
                height: 1,
                tiles: (0..2)
                    .map(|_| Tile {
                        terrain_id: 1,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some([(1, terrain(1))].into()),
            creatures: Some([(1, creature)].into()),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: 3,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 0,
                    pos_y: 0,
                    level: 1,
                    initial_health: 100,
                    trigger_id,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            triggers: Some(triggers),
            ..KwdFile::default()
        }
    }

    /// `CreatureTriggerControl.java:164-166`: `MAKE_HUNGRY` вызывает
    /// `CreatureController.makeHungry` у привязанного существа.
    #[test]
    fn make_hungry_action_fills_creature_hunger() {
        let kwd = creature_instance_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(2, action_type::MAKE_HUNGRY, 0, &[]),
            ],
            1,
            4,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().expect("creature").0;
        assert_eq!(
            world.creature(id).expect("creature").hunger().expect("hunger").amount_needed,
            0
        );

        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            world.creature(id).expect("creature").hunger().expect("hunger").amount_needed,
            4
        );
        assert!(system.events().is_empty());
    }

    /// `TriggerControl.java:206-215`: `CREATE_CREATURE` спавнит существо
    /// (`SpawnType.PLACE`) в точке триггера.
    #[test]
    fn create_creature_action_spawns_creature() {
        use ok_assets::kwd::creatures::{Creature, CreatureAttributes};

        let mut kwd = level_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::CREATE_CREATURE,
                    0,
                    &[
                        ("creatureId", 9),
                        ("playerId", 3),
                        ("level", 1),
                        ("posX", 2),
                        ("posY", 1),
                    ],
                ),
            ],
            1,
        );
        kwd.creatures = Some(
            [(
                9,
                Creature {
                    creature_id: 9,
                    attributes: CreatureAttributes {
                        width: 0.75,
                        hp: 100,
                        speed: 2.0,
                        ..CreatureAttributes::default()
                    },
                    ..Creature::default()
                },
            )]
            .into(),
        );
        let mut world = build_world(&kwd, &[3]);
        assert_eq!(world.creatures().count(), 0);

        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        let spawned: Vec<_> = world.creatures().collect();
        assert_eq!(spawned.len(), 1);
        let creature = spawned[0].1;
        assert_eq!(creature.creature_id, 9);
        assert_eq!(creature.owner_id, 3);
        assert_eq!(creature.pose.position, [2.0, 1.0]);
    }

    #[test]
    fn make_room_replaces_owned_only_rule_in_both_directions() {
        use ok_assets::kwd::catalog::{room_flag, Room};
        use ok_assets::kwd::variables::{Availability, AvailabilityType, AvailabilityValue};

        for available in [false, true] {
            let mut kwd = level_kwd(vec![
                always_active(1, 1, 0, 2),
                action(2, action_type::MAKE, 0,
                    &[("type", 1), ("available", u32::from(available)), ("playerId", 3), ("targetId", 7)]),
            ], 1);
            let terrain_id = 7;
            let room = Room { room_id: 7, terrain_id, flags: room_flag::BUILDABLE, ..Room::default() };
            kwd.rooms = Some([(7, room.clone())].into());
            kwd.rooms_by_terrain_id = Some([(terrain_id, room)].into());
            kwd.terrain_tiles.as_mut().unwrap().insert(terrain_id, ok_assets::kwd::terrain::Terrain {
                terrain_id, flags: ok_assets::kwd::terrain::terrain_flag::ROOM
                    | ok_assets::kwd::terrain::terrain_flag::OWNABLE, ..Default::default()
            });
            let tile = &mut kwd.map.as_mut().unwrap().tiles[0];
            tile.terrain_id = terrain_id;
            tile.player_id = if available { 4 } else { 3 };
            kwd.vars.availabilities.push(Availability {
                r#type: AvailabilityType::Room as u16, player_id: 3, type_id: 7,
                value: AvailabilityValue::UnavailableRoom as i32,
            });
            let mut world = build_world(&kwd, &[3, 4]);
            let room_index = world.tile(0, 0).unwrap().room_id.unwrap();
            let is_open = |world: &World| world.keeper(3).unwrap().available_rooms().iter()
                .any(|room| room.id() == 7 && room.is_discovered());
            // Ownership genuinely controls the type before the script runs.
            assert_eq!(is_open(&world), !available);
            let mut system = TriggerSystem::new();
            for _ in 0..2 { system.tick(&kwd, &mut world, 0.0, 1.0); }
            assert_eq!(is_open(&world), available);
            // Both loss and re-acquisition must leave explicit script access alone.
            for next_owner in [4, 3, 4] {
                world.transfer_room(&kwd, room_index, next_owner);
                assert_eq!(is_open(&world), available);
            }
        }
    }

    /// `TriggerControl.java:217-240`: `MAKE` включает доступность комнат,
    /// заклинаний и существ у игрока (двери/ловушки — пустые ветки Java).
    #[test]
    fn make_action_toggles_availabilities() {
        use ok_assets::kwd::catalog::{room_flag, Room};
        use ok_assets::kwd::catalog2::KeeperSpell;
        use ok_assets::kwd::creatures::Creature;

        let make_kwd = |make_type: u32, available: u32| {
            let mut kwd = level_kwd(
                vec![
                    always_active(1, 1, 0, 2),
                    action(
                        2,
                        action_type::MAKE,
                        0,
                        &[
                            ("type", make_type),
                            ("available", available),
                            ("playerId", 3),
                            ("targetId", 7),
                        ],
                    ),
                ],
                1,
            );
            kwd.rooms = Some(
                [(
                    7,
                    Room {
                        room_id: 7,
                        flags: room_flag::BUILDABLE,
                        ..Room::default()
                    },
                )]
                .into(),
            );
            kwd.keeper_spells = Some(
                [(
                    7,
                    KeeperSpell {
                        keeper_spell_id: 7,
                        ..KeeperSpell::default()
                    },
                )]
                .into(),
            );
            kwd.creatures = Some(
                [(
                    7,
                    Creature {
                        creature_id: 7,
                        ..Creature::default()
                    },
                )]
                .into(),
            );
            kwd
        };

        // ROOM (1): доступен и открыт.
        let kwd = make_kwd(1, 1);
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        let keeper = world.keeper(3).expect("keeper");
        assert!(keeper
            .available_rooms()
            .iter()
            .any(|entry| entry.id() == 7 && entry.is_discovered()));

        // ROOM (1) с available=0: записи нет.
        let kwd = make_kwd(1, 0);
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(world.keeper(3).expect("keeper").available_rooms().is_empty());

        // KEEPER_SPELL (5): доступен и открыт.
        let kwd = make_kwd(5, 1);
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        let keeper = world.keeper(3).expect("keeper");
        assert!(keeper
            .available_spells()
            .iter()
            .any(|entry| entry.id() == 7 && entry.is_discovered()));

        // CREATURE (2): существо в списке доступных.
        let kwd = make_kwd(2, 1);
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.keeper(3).expect("keeper").available_creatures(), &[7]);
    }

    /// `CreatureTriggerControl.java:181-185`: `SET_FIGHT_FLAG` с
    /// `available=0` ставит `Peaceful`, с `1` — снимает.
    #[test]
    fn set_fight_flag_action_toggles_peaceful() {
        let kwd = creature_instance_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(2, action_type::SET_FIGHT_FLAG, 0, &[("available", 0)]),
            ],
            1,
            4,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().expect("creature").0;
        // Фикстура без WILL_FIGHT: `Peaceful` изначально есть.
        assert!(world.creature(id).expect("creature").peaceful);
        world.set_creature_will_fight(id, true);
        assert!(!world.creature(id).expect("creature").peaceful);

        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(world.creature(id).expect("creature").peaceful);
    }

    /// `PlayerTriggerControl.java:365-368`: `SET_PORTAL_STATUS` ставит
    /// `portals_open` контролa-игрока (`available` 0 — закрыты, иначе открыты).
    #[test]
    fn set_portal_status_flips_keepers_portals_open() {
        use ok_assets::kwd::catalog::Player;

        for (available, expected) in [(0, false), (1, true)] {
            let mut kwd = level_kwd(
                vec![
                    always_active(1, 1, 0, 2),
                    action(2, action_type::SET_PORTAL_STATUS, 0, &[("available", available)]),
                ],
                0,
            );
            kwd.players = Some(
                [(
                    3,
                    Player {
                        player_id: 3,
                        trigger_id: 1,
                        ..Player::default()
                    },
                )]
                .into(),
            );
            let mut world = build_world(&kwd, &[3]);
            assert!(world.keeper(3).expect("keeper").portals_open());

            let mut system = TriggerSystem::new();
            for _ in 0..2 {
                system.tick(&kwd, &mut world, 0.0, 1.0);
            }
            assert_eq!(
                world.keeper(3).expect("keeper").portals_open(),
                expected,
                "available={available}"
            );
        }
    }

    /// `CreatureTriggerControl.java:168-173`: `SHOW_HEALTH_FLOWER` зовёт
    /// `PlayerService.showUnitFlower(entityId, value, playerId)`.
    #[test]
    fn show_health_flower_action_emits_player_service_event() {
        let kwd = creature_instance_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::SHOW_HEALTH_FLOWER,
                    0,
                    &[("value", 7)],
                ),
            ],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().expect("creature").0;

        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::ShowHealthFlower {
                creature_id: id,
                value: 7,
                player_id: 3,
                trigger_id: 2,
            }]
        );
    }

    /// `CreatureTriggerControl.java:174-179`: `ALTER_SPEED` и
    /// `REMOVE_FROM_MAP` в Java — пустые ветвления, существо не меняется.
    #[test]
    fn alter_speed_and_remove_from_map_are_no_ops_like_java() {
        let kwd = creature_instance_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::ALTER_SPEED,
                    3,
                    &[("available", 1)],
                ),
                action(3, action_type::REMOVE_FROM_MAP, 0, &[]),
            ],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().expect("creature").0;
        let speed = world.creature(id).expect("creature").effective_speed();

        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        // Действия отработали (ветка одноразовая), но ничего не изменили.
        assert_eq!(world.creatures().count(), 1);
        assert_eq!(
            world.creature(id).expect("creature").effective_speed(),
            speed
        );
        assert!(system.events().is_empty());
    }

    /// `TriggerControl.java:288-297` + `GameController.create/breakAlliance`:
    /// `SET_ALLIANCE` — 0 = Create, !0 = Break; союз ставится/рвётся сразу
    /// на обоих хранителях, событие сохраняется для наблюдателей.
    #[test]
    fn set_alliance_action_applies_both_ways_and_emits_event() {
        for (available, create) in [(0, true), (1, false)] {
            let kwd = level_kwd(
                vec![
                    always_active(1, 1, 0, 2),
                    action(
                        2,
                        action_type::SET_ALLIANCE,
                        0,
                        &[
                            ("playerOneId", 3),
                            ("playerTwoId", 4),
                            ("available", available),
                        ],
                    ),
                ],
                1,
            );
            let mut world = build_world(&kwd, &[3, 4]);
            let mut system = TriggerSystem::new();
            for _ in 0..2 {
                system.tick(&kwd, &mut world, 0.0, 1.0);
            }
            assert_eq!(
                system.take_events(),
                vec![TriggerEvent::SetAlliance {
                    player_one_id: 3,
                    player_two_id: 4,
                    create,
                    trigger_id: 2,
                }],
                "available={available}"
            );
            // Начального союза нет: Create — союз в обе стороны, Break — пусто.
            assert_eq!(
                world.keeper(3).expect("keeper 3").is_ally(4),
                create,
                "available={available}"
            );
            assert_eq!(
                world.keeper(4).expect("keeper 4").is_ally(3),
                create,
                "available={available}"
            );
        }
    }

    // ---- Условия-события игрока (U26) --------------------------------------

    /// Снимок игрока 3 со статистикой поднятий/сбросов/шлепков.
    fn stats_snapshot(stats: PlayerStatsControl) -> TriggerSnapshot {
        with_player(
            3,
            PlayerSnapshot {
                stats,
                ..PlayerSnapshot::default()
            },
        )
    }

    #[test]
    fn pickup_drop_events_do_not_feed_player_trigger_stats_but_slap_does() {
        let kwd = creature_instance_kwd(
            vec![always_active(1, 1, 0, 2), action(2, action_type::MAKE_OBJECTIVE, 0, &[])],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().unwrap().0;
        let mut system = TriggerSystem::new();
        system.tick(&kwd, &mut world, 0.0, 0.02);
        for event_type in [GameEventType::PickedUp, GameEventType::Dropped, GameEventType::Slapped] {
            world.emit_game_event(GameEvent::new(event_type).about_creature(id, 1, [0.0; 2]));
        }
        system.tick(&kwd, &mut world, 0.02, 0.02);
        let stats = &system.hand_stats[&3];
        assert!(!stats.has_picked_up() && !stats.has_dropped());
        assert!(stats.has_slapped());
    }

    /// `PlayerTriggerControl.java:257-279`: `PLAYER_CREATURE_PICKED_UP` и
    /// `_DROPPED` читают `PlayerStatsControl.hasPickedUp/hasDropped`:
    /// `creatureId` 0 — любое существо, иначе конкретный тип (`Creature`
    /// равны по id). У игрока без записей и без статистики — false.
    #[test]
    fn player_creature_picked_up_and_dropped_read_stats() {
        let mut stats = PlayerStatsControl::new();
        stats.creature_picked_up_id(1);
        stats.creature_dropped_id(1);
        let snapshot = stats_snapshot(stats);

        for target in [
            target_type::PLAYER_CREATURE_PICKED_UP,
            target_type::PLAYER_CREATURE_DROPPED,
        ] {
            assert!(
                player_condition(target, None, 3, &[], &snapshot),
                "любое существо, target={target}"
            );
            assert!(player_condition(
                target,
                None,
                3,
                &[("creatureId", 1)],
                &snapshot
            ));
            assert!(
                !player_condition(target, None, 3, &[("creatureId", 2)], &snapshot),
                "другой тип, target={target}"
            );
            // Другой игрок и пустая статистика.
            assert!(!player_condition(target, None, 4, &[], &snapshot));
            assert!(!player_condition(
                target,
                None,
                3,
                &[],
                &TriggerSnapshot::default()
            ));
        }
    }

    /// `PlayerTriggerControl.java:281-291`: `PLAYER_CREATURE_SLAPPED`.
    #[test]
    fn player_creature_slapped_condition_reads_stats() {
        let mut stats = PlayerStatsControl::new();
        stats.creature_slapped_id(1);
        let snapshot = stats_snapshot(stats);

        assert!(player_condition(
            target_type::PLAYER_CREATURE_SLAPPED,
            None,
            3,
            &[],
            &snapshot
        ));
        assert!(player_condition(
            target_type::PLAYER_CREATURE_SLAPPED,
            None,
            3,
            &[("creatureId", 1)],
            &snapshot
        ));
        assert!(!player_condition(
            target_type::PLAYER_CREATURE_SLAPPED,
            None,
            3,
            &[("creatureId", 2)],
            &snapshot
        ));
        assert!(!player_condition(
            target_type::PLAYER_CREATURE_SLAPPED,
            None,
            4,
            &[],
            &snapshot
        ));
    }

    /// `PlayerTriggerControl.java:293-294`: `PLAYER_CREATURE_SACKED` в Java
    /// всегда false, даже при непустой статистике.
    #[test]
    fn player_creature_sacked_condition_is_always_false_like_java() {
        let mut stats = PlayerStatsControl::new();
        stats.creature_slapped_id(1);
        stats.creature_picked_up_id(1);
        stats.creature_dropped_id(1);
        let snapshot = stats_snapshot(stats);

        assert!(!player_condition(
            target_type::PLAYER_CREATURE_SACKED,
            None,
            3,
            &[],
            &snapshot
        ));
    }

    /// A successful pickup keeps the client notification but does not open
    /// a PLAYER_CREATURE_PICKED_UP branch in the live reference.
    #[test]
    fn picked_up_event_does_not_open_player_branch() {
        use ok_assets::kwd::catalog::Player;
        use ok_assets::kwd::creatures::creature_flag;

        let mut kwd = creature_instance_kwd(
            vec![
                generic(
                    1,
                    target_type::PLAYER_CREATURE_PICKED_UP,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    2,
                    &[("creatureId", 0)],
                ),
                text_action(2, 0, 99),
            ],
            0,
            0,
        );
        kwd.creatures
            .as_mut()
            .expect("creatures")
            .get_mut(&1)
            .expect("creature")
            .flags |= creature_flag::CAN_BE_PICKED_UP;
        kwd.players = Some(
            [(
                3,
                Player {
                    player_id: 3,
                    trigger_id: 1,
                    ..Player::default()
                },
            )]
            .into(),
        );

        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        // Первый такт регистрирует слушателя шины.
        system.tick(&kwd, &mut world, 0.0, 1.0);
        assert!(system.events().is_empty());

        world
            .take_hand_creature_at((0, 0), 3)
            .expect("существо поднято");
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(world.take_game_events().iter().any(|event| event.event_type == GameEventType::PickedUp));
        assert!(!system.take_events().iter().any(|event| matches!(event, TriggerEvent::DisplayTextString { .. })));
    }

    // ---- Аудит триггеров: claim результата, breach, союзы, слэбы -----------

    use crate::world::GameResult;

    /// Дерево игрока 3 с одним действием под `always_active`.
    fn one_action_kwd(action_type: u32, data: &[(&str, u32)]) -> KwdFile {
        player_tree_kwd(
            vec![always_active(1, 1, 0, 2), action(2, action_type, 0, data)],
            1,
        )
    }

    /// `PlayerTriggerControl.java:339-345` + `GameController.endGame`:
    /// `WIN_GAME`/`LOSE_GAME` фиксируют результат один раз; первый выигрывает.
    #[test]
    fn win_and_lose_game_claim_result_once() {
        // WIN первым: победа при стоящем враге и после гибели своего Сердца.
        let mut kwd = one_action_kwd(action_type::WIN_GAME, &[]);
        kwd.players = Some(
            [
                (
                    3,
                    ok_assets::kwd::catalog::Player {
                        player_id: 3,
                        trigger_id: 1,
                        ..Default::default()
                    },
                ),
                (
                    4,
                    ok_assets::kwd::catalog::Player {
                        player_id: 4,
                        trigger_id: 0,
                        ..Default::default()
                    },
                ),
            ]
            .into(),
        );
        let mut world = build_world(&kwd, &[3, 4]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.game_result(3), GameResult::Won);
        world
            .keeper_mut(3)
            .expect("keeper 3")
            .set_destroyed(0);
        assert_eq!(world.game_result(3), GameResult::Won, "первый claim");

        // LOSE первым: поражение, даже когда враг уничтожен позже.
        let kwd = one_action_kwd(action_type::LOSE_GAME, &[]);
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.game_result(3), GameResult::Lost);
        assert!(world.keeper(3).expect("keeper 3").result_claimed());
    }

    /// В уровневом дереве `WIN_GAME` — no-op (`TriggerControl` default):
    /// результат не фиксируется.
    #[test]
    fn level_tree_win_game_is_no_op() {
        let kwd = level_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(2, action_type::WIN_GAME, 0, &[]),
            ],
            1,
        );
        let mut world = build_world(&kwd, &[3, 4]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(!world.keeper(3).expect("keeper 3").result_claimed());
        assert_eq!(world.game_result(3), GameResult::None);
    }

    /// `GameController.setupPlayers` (`GameController.java:213-218`): союзы
    /// из `kwd.vars.player_alliances` посеяны в обе стороны при создании мира.
    #[test]
    fn alliances_from_kwd_vars_are_seeded_both_ways() {
        use ok_assets::kwd::variables::PlayerAlliance;

        let mut kwd = level_kwd(Vec::new(), 0);
        kwd.vars.player_alliances.push(PlayerAlliance {
            player_id_one: 3,
            player_id_two: 4,
            unknown1: 0,
        });
        kwd.vars.player_alliances.push(PlayerAlliance {
            player_id_one: 3,
            player_id_two: 9,
            unknown1: 0,
        });
        let world = build_world(&kwd, &[3, 4]);

        assert!(world.keeper(3).expect("keeper 3").is_ally(4));
        assert!(world.keeper(4).expect("keeper 4").is_ally(3));
        assert!(!world.keeper(3).expect("keeper 3").is_ally(5));
    }

    #[test]
    fn breaking_kwd_alliance_changes_combat_hostility_both_ways() {
        use ok_assets::kwd::variables::PlayerAlliance;

        let mut kwd = level_kwd(
            vec![action(
                1,
                action_type::SET_ALLIANCE,
                0,
                &[("available", 1), ("playerOneId", 3), ("playerTwoId", 4)],
            )],
            1,
        );
        kwd.vars.player_alliances.push(PlayerAlliance {
            player_id_one: 3,
            player_id_two: 4,
            unknown1: 0,
        });
        let mut world = build_world(&kwd, &[3, 4]);
        for (a, b) in [(3, 4), (4, 3)] {
            assert!(!world.is_enemy_owner(a, b));
        }

        TriggerSystem::new().tick(&kwd, &mut world, 0.0, 1.0);

        // The immutable map records the starting alliance, not the current one.
        assert_eq!(kwd.vars.player_alliances.len(), 1);
        for (a, b) in [(3, 4), (4, 3)] {
            assert!(!world.keeper(a).expect("keeper").is_ally(i16::from(b)));
            assert!(world.is_enemy_owner(a, b));
        }
    }

    /// `PLAYER_ROOM_SLABS` с `roomId == 0`: `PlayerRoomControl
    /// .getRoomSlabsCount()` обходит все типы из `types` (история владения
    /// игрока), поэтому включает и недоступные сейчас типы, и Сердце.
    #[test]
    fn room_slabs_zero_includes_all_owned_room_types() {
        let kwd = level_kwd(Vec::new(), 0);
        let mut world = build_world(&kwd, &[3]);
        world.rooms.push(room_instance(1, &[(0, 0), (1, 0)]));
        world.rooms.push(room_instance(5, &[(0, 0), (1, 0), (2, 0)]));
        world
            .keeper_mut(3)
            .expect("keeper 3")
            .add_available_researchable(ResearchableEntity::new(
                1,
                ResearchableType::Room,
            ));

        let snapshot = TriggerSnapshot::capture(&kwd, &world, &BTreeMap::new());
        let player = snapshot.player(3).expect("player");
        assert_eq!(player.slab_count(0), 5, "тип 1 (2) + Сердце (3)");
        assert_eq!(player.slab_count(1), 2);
        assert_eq!(player.slab_count(5), 3, "конкретный тип без изменений");
    }

    /// `TriggerControl.getPlayer(0)` -> KEEPER1: авторский `playerId == 0`
    /// в сравнении с другим игроком читает счётчик игрока 3.
    #[test]
    fn other_player_zero_maps_to_keeper1() {
        let mut snapshot = with_player(3, PlayerSnapshot::default());
        snapshot.players.get_mut(&3).expect("player 3").gold = 100;
        snapshot.players.insert(4, PlayerSnapshot::default());
        snapshot.players.get_mut(&4).expect("player 4").gold = 7;

        assert!(player_condition(
            target_type::PLAYER_GOLD,
            Some(comparison_type::NOT_EQUAL_TO),
            4,
            &[("flag", 0), ("playerId", 0)],
            &snapshot
        ));
        assert!(!player_condition(
            target_type::PLAYER_GOLD,
            Some(comparison_type::EQUAL_TO),
            4,
            &[("flag", 0), ("playerId", 0)],
            &snapshot
        ));
        assert!(player_condition(
            target_type::PLAYER_GOLD,
            Some(comparison_type::EQUAL_TO),
            4,
            &[("flag", 0), ("playerId", 4)],
            &snapshot
        ));
    }

    /// `MAKE` с `playerId == 0` применяется к хранителю 3.
    #[test]
    fn make_with_player_zero_applies_to_keeper1() {
        use ok_assets::kwd::catalog::{room_flag, Room};

        let mut kwd = level_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::MAKE,
                    0,
                    &[
                        ("type", 1),
                        ("available", 1),
                        ("playerId", 0),
                        ("targetId", 7),
                    ],
                ),
            ],
            1,
        );
        kwd.rooms = Some(
            [(
                7,
                Room {
                    room_id: 7,
                    flags: room_flag::BUILDABLE,
                    ..Room::default()
                },
            )]
            .into(),
        );
        let mut world = build_world(&kwd, &[3, 4]);
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(world
            .keeper(3)
            .expect("keeper 3")
            .available_rooms()
            .iter()
            .any(|room| room.id() == 7));
        assert!(world
            .keeper(4)
            .expect("keeper 4")
            .available_rooms()
            .is_empty());
    }

    #[test]
    fn campaign_win_must_be_reachable_from_the_player_root() {
        let mut tree = vec![
            always_active(1, 1, 1, 0),
            action(2, action_type::WIN_GAME, 0, &[]),
        ];
        assert!(!TriggerControl::load(&tree, 1, Some(3)).unwrap().has_win_action());
        tree[0] = always_active(1, 1, 0, 2);
        assert!(TriggerControl::load(&tree, 1, Some(3)).unwrap().has_win_action());
    }

    /// `GUI_TRANSITION_ENDS`: `!isInTransition()`, переходов нет — true.
    #[test]
    fn gui_transition_ends_is_true() {
        let snapshot = with_player(3, PlayerSnapshot::default());
        assert!(player_condition(
            target_type::GUI_TRANSITION_ENDS,
            None,
            3,
            &[],
            &snapshot
        ));
        assert!(!player_condition(
            target_type::GUI_BUTTON_PRESSED,
            None,
            3,
            &[("targetType", 0), ("targetId", 0), ("value", 0)],
            &snapshot
        ));
    }

    /// `CreatureTriggerControl.java:107-112`: `CREATURE_STUNNED` по
    /// `AiState::Stunned`.
    #[test]
    fn creature_stunned_condition_reads_ai_state() {
        let kwd = creature_instance_kwd(
            vec![
                generic(
                    1,
                    target_type::CREATURE_STUNNED,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    2,
                    &[],
                ),
                text_action(2, 0, 31),
            ],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().expect("creature").0;
        let mut system = TriggerSystem::new();
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(system.events().is_empty(), "исходно не оглушено");

        world.set_creature_ai_state(id, Some(AiState::Stunned));
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::DisplayTextString {
                player_id: 3,
                text_id: 31,
                trigger_id: 2
            }]
        );
    }

    /// `CreatureTriggerControl.java:84-90`: конверсия по `owner_id`, не по
    /// стороне (Tempcoat).
    #[test]
    fn creature_converted_compares_owner_id() {
        let kwd = creature_instance_kwd(
            vec![
                generic(
                    1,
                    target_type::CREATURE_CONVERTED,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    2,
                    &[],
                ),
                text_action(2, 0, 32),
            ],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3, 4]);
        let id = world.creatures().next().expect("creature").0;
        let mut system = TriggerSystem::new();
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(system.events().is_empty(), "владелец совпадает с контролом");

        // Смена владельца (контрол остаётся привязан к игроку 3).
        world.creature_mut(id).expect("creature").owner_id = 4;
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::DisplayTextString {
                player_id: 3,
                text_id: 32,
                trigger_id: 2
            }]
        );
    }

    /// `ATTACH_PORTAL_GEM` / `CREATURE_PICKS_UP_PORTAL_GEM`: набор в мире.
    #[test]
    fn attach_portal_gem_sets_world_set_and_condition() {
        let kwd = creature_instance_kwd(
            vec![
                always_active(1, 1, 3, 2),
                action(2, action_type::ATTACH_PORTAL_GEM, 0, &[]),
                generic(
                    3,
                    target_type::CREATURE_PICKS_UP_PORTAL_GEM,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    4,
                    &[],
                ),
                action(
                    4,
                    action_type::FLAG,
                    0,
                    &[
                        ("flagId", 8),
                        ("flag", flag_action_type::EQUAL),
                        ("value", 1),
                    ],
                ),
            ],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().expect("creature").0;
        let mut system = TriggerSystem::new();
        for _ in 0..4 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(world.portal_gem_creatures.contains(&id));
        assert_eq!(system.state().flag(8), 1);
    }

    /// `TOGGLE_EFFECT_GENERATOR` переключает только генератор с
    /// `generatorId` (`available == 1` — включить); остальные генераторы
    /// и общий флаг мира не трогаются (`TriggerControl.java:317-321` →
    /// `EffectGeneratorsController.setEnabled`).
    #[test]
    fn toggle_effect_generator_flips_only_addressed_generator() {
        use ok_assets::kwd::things::EffectGenerator as EffectGeneratorThing;

        let generator = |id: u8| {
            Thing::EffectGenerator(EffectGeneratorThing {
                id,
                ..Default::default()
            })
        };
        let mut kwd = level_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::TOGGLE_EFFECT_GENERATOR,
                    0,
                    &[("generatorId", 1), ("available", 0)],
                ),
            ],
            1,
        );
        kwd.things = Some(vec![generator(1), generator(2)]);
        let mut world = build_world(&kwd, &[]);
        assert_eq!(world.effect_generator_enabled(1), Some(true));
        assert_eq!(world.effect_generator_enabled(2), Some(true));
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.effect_generator_enabled(1), Some(false));
        assert_eq!(world.effect_generator_enabled(2), Some(true));
        assert!(world.effect_generators_enabled, "общий флаг триггер больше не пишет");
    }

    /// `SET_OBJECTIVE` (`CreatureTriggerControl.java:195-208`) пишет
    /// `hero_objective_kind/target` привязанного существа.
    #[test]
    fn set_objective_writes_creature_objective_fields() {
        let kwd = creature_instance_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::SET_OBJECTIVE,
                    0,
                    &[
                        ("playerId", 4),
                        ("type", u32::from(objective::SEND_TO_ACTION_POINT)),
                        ("actionPointId", 7),
                    ],
                ),
            ],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3, 4]);
        let id = world.creatures().next().expect("creature").0;
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        let creature = world.creature(id).expect("creature");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::SEND_TO_ACTION_POINT
        );
        assert_eq!(creature.hero_objective_target(), 7);
        assert!(system.events().iter().any(|event| matches!(
            event,
            TriggerEvent::SetObjective {
                player_id: 4,
                job_type,
                action_point_id: 7,
                ..
            } if *job_type == objective::SEND_TO_ACTION_POINT
        )));
    }

    #[test]
    fn zero_action_point_keeps_route_after_an_intervening_player_objective() {
        let send = u32::from(objective::SEND_TO_ACTION_POINT);
        let attack = u32::from(objective::KILL_PLAYER);
        let kwd = creature_instance_kwd(vec![
            always_active(1, 1, 0, 2),
            action(2, action_type::SET_OBJECTIVE, 3,
                &[("type", send), ("actionPointId", 7)]),
            action(3, action_type::SET_OBJECTIVE, 4,
                &[("type", attack), ("playerId", 4), ("actionPointId", 0)]),
            action(4, action_type::SET_OBJECTIVE, 0,
                &[("type", send), ("actionPointId", 0)]),
        ], 1, 0);
        let mut world = build_world(&kwd, &[3, 4]);
        let id = world.creatures().next().unwrap().0;
        let mut system = TriggerSystem::new();
        for _ in 0..2 { system.tick(&kwd, &mut world, 0.0, 1.0); }
        let creature = world.creature(id).unwrap();
        assert_eq!(creature.hero_objective_kind(), objective::SEND_TO_ACTION_POINT);
        assert_eq!(creature.hero_objective_target(), 7);
    }

    /// The objective must already exist even when no renderer observes the event.
    #[test]
    fn make_objective_updates_world_before_publishing_event() {
        let kwd = creature_instance_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(2, action_type::MAKE_OBJECTIVE, 0, &[("targetId", 2)]),
            ],
            1,
            0,
        );
        let mut world = build_world(&kwd, &[3]);
        let id = world.creatures().next().expect("creature").0;
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.creature(id).unwrap().player_objective(), Some(2));
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::MakeObjective {
                player_id: 3,
                target_id: 2,
                creature_id: Some(id),
                trigger_id: 2,
            }]
        );
    }

    /// `FLASH_ACTION_POINT`/`REVEAL_ACTION_POINT`: мировая часть по тайлам AP.
    #[test]
    fn flash_and_reveal_action_point_touch_world_state() {
        use ok_assets::kwd::things::{ActionPoint, Thing};

        let ap = Thing::ActionPoint(ActionPoint {
            start_x: 0,
            start_y: 0,
            end_x: 1,
            end_y: 0,
            trigger_id: 0,
            id: 5,
            ..ActionPoint::default()
        });
        let mut kwd = player_tree_kwd(
            vec![
                always_active(1, 1, 3, 2),
                action(
                    2,
                    action_type::FLASH_ACTION_POINT,
                    0,
                    &[("actionPointId", 5), ("available", 1)],
                ),
                always_active(3, 1, 0, 4),
                action(
                    4,
                    action_type::REVEAL_ACTION_POINT,
                    0,
                    &[("actionPointId", 5), ("available", 0)],
                ),
            ],
            1,
        );
        kwd.things = Some(vec![ap]);
        let mut world = build_world(&kwd, &[3]);
        world.enable_fog_of_war(&kwd, 3);
        let mut system = TriggerSystem::new();
        // Ветви одноразовые: FLASH на 2-м такте, REVEAL — позже.
        for _ in 0..5 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(world.tile(0, 0).expect("tile").is_flashed(3));
        let fog = world.fog_of_war().expect("fog");
        assert!(fog.is_explored((0, 0)), "скриптовое раскрытие AP");
    }

    #[test]
    fn remote_action_point_script_does_not_reveal_or_conceal_local_fog() {
        use ok_assets::kwd::things::ActionPoint;
        for (available, initially_revealed) in [(0, false), (1, true)] {
            // The script runs for keeper 3, but only keeper 4 has a local view.
            let mut kwd = player_tree_kwd(vec![
                action(1, action_type::REVEAL_ACTION_POINT, 0,
                    &[("actionPointId", 5), ("available", available)]),
            ], 1);
            kwd.things = Some(vec![Thing::ActionPoint(ActionPoint {
                id: 5, ..ActionPoint::default()
            })]);
            let mut world = build_world(&kwd, &[3, 4]);
            world.enable_fog_of_war(&kwd, 4);
            world.fog_of_war_mut().unwrap().clear();
            if initially_revealed {
                world.reveal_script_tiles_for(4, &[(0, 0)], true);
            }
            world.drain_dirty_tiles();
            let mut system = TriggerSystem::new();
            system.tick(&kwd, &mut world, 0.0, 0.0);
            assert_eq!(world.fog_of_war().unwrap().is_explored((0, 0)), initially_revealed);
            assert!(world.drain_dirty_tiles().is_empty());
        }
    }

    #[test]
    fn create_portal_gem_uses_script_object_owner_and_map_coordinates() {
        let mut kwd = level_kwd(vec![action(1, action_type::CREATE_PORTAL_GEM, 0,
            &[("objectId", 57), ("playerId", 3), ("posX", 0), ("posY", 0)])], 1);
        kwd.objects.get_or_insert_with(Default::default).insert(57, ok_assets::kwd::catalog::GameObject {
            object_id: 57, ..Default::default()
        });
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        system.tick(&kwd, &mut world, 0.0, 0.0);
        assert!(world.objects().any(|(_, o)| o.object_id == 57 && o.owner_id == 3 && o.position[0] == 0.0 && o.position[2] == 0.0));
    }

    #[test]
    fn set_time_limit_uses_a_signed_value_before_next_tick_clamps_it() {
        let kwd = level_kwd(vec![action(1, action_type::SET_TIME_LIMIT, 0,
            &[("timerId", u32::from(TIME_LIMIT_TIMER_ID)), ("value", (-5i32) as u32)])], 1);
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        system.tick(&kwd, &mut world, 0.0, 1.0);
        assert_eq!(system.state().time_limit, Some(-5.0));
        system.tick(&kwd, &mut world, 1.0, 1.0);
        assert_eq!(system.state().time_limit, Some(0.0));
    }

    /// `FlashTileControl`: мигание с временем гаснет по таймеру.
    #[test]
    fn timed_flash_expires_after_value_seconds() {
        let kwd = level_kwd(Vec::new(), 1);
        let mut world = build_world(&kwd, &[3]);
        world.add_flash_control(vec![(0, 0)], 3, 2.0);
        if let Some(tile) = world.tile_mut(0, 0) {
            tile.set_flashed(true, 3);
        }
        // 2 секунды при 30 тактах в секунду: 60 тактов, гашение на 61-м.
        let mut simulation = crate::level_simulation::LevelSimulation::new(&world, 1);
        let mut inspection = Vec::new();
        for tick in 0..65u64 {
            simulation.advance_to(
                &mut world,
                &kwd,
                std::time::Duration::from_nanos((tick + 1) * 1_000_000_000 / 30),
                |_, world| inspection.push(world.tile(0, 0).expect("tile").is_flashed(3)),
            );
        }
        for (tick, flashed) in inspection.iter().enumerate() {
            if tick < 60 {
                assert!(flashed, "такт {tick}: мигание ещё идёт");
            }
            if tick > 61 {
                assert!(!flashed, "такт {tick}: таймер истёк");
            }
        }
    }

    #[test]
    fn hero_member_tree_runs_before_spawn_and_keeps_its_state_after_binding() {
        use ok_assets::kwd::things::{CreatureThing, GoodCreature, HeroParty};

        let set = |id, next, flag| {
            action(id, action_type::FLAG, next,
                &[("flagId", flag), ("flag", flag_action_type::PLUS), ("value", 1)])
        };
        let party = HeroParty {
            id: 3,
            hero_party_members: vec![GoodCreature {
                base: CreatureThing {
                    creature_id: 1, level: 1, initial_health: 100, trigger_id: 1,
                    ..CreatureThing::default()
                },
                ..GoodCreature::default()
            }],
            ..HeroParty::default()
        };
        let mut kwd = instance_kwd(vec![
            always_active(1, 1, 3, 2),
            set(2, 0, 5),
            generic(3, target_type::CREATURE_CREATED, None, 1, 0, 4, &[]),
            set(4, 0, 6),
        ], vec![Thing::HeroParty(party.clone())]);
        kwd.creatures = Some([(1, ok_assets::kwd::creatures::Creature {
            creature_id: 1,
            ..Default::default()
        })].into());
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();

        for _ in 0..4 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.creatures().count(), 0);
        assert_eq!(system.state().flag(5), 1, "an ordinary action needs no bound entity");
        assert_eq!(system.state().flag(6), 0, "CREATURE_CREATED waits for the entity");

        assert_eq!(world.spawn_hero_party_at(&kwd, &party, Some([0., 0.])).len(), 1);
        for _ in 0..4 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(system.state().flag(5), 1, "binding must not restart the tree");
        assert_eq!(system.state().flag(6), 1, "a bound entity enables its predicate");
    }

    /// `CREATE_HERO_PARTY` без action point не спавнит ничего.
    #[test]
    fn create_hero_party_without_action_point_spawns_nothing() {
        use ok_assets::kwd::things::{GoodCreature, HeroParty, Thing};

        let mut kwd = level_kwd(
            vec![
                always_active(1, 1, 0, 2),
                action(
                    2,
                    action_type::CREATE_HERO_PARTY,
                    0,
                    &[("partyId", 3), ("type", 0), ("actionPointId", 99)],
                ),
            ],
            1,
        );
        kwd.creatures = Some(
            [(
                1,
                ok_assets::kwd::creatures::Creature {
                    creature_id: 1,
                    ..Default::default()
                },
            )]
            .into(),
        );
        kwd.things = Some(vec![Thing::HeroParty(HeroParty {
            trigger_id: 0,
            id: 3,
            name: "party".to_owned(),
            hero_party_members: vec![GoodCreature {
                objective: objective::NONE,
                ..Default::default()
            }],
            ..HeroParty::default()
        })]);
        let mut world = build_world(&kwd, &[3]);
        let before = world.creatures().count();
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(world.creatures().count(), before);
    }

    /// `AP_CONGREGATE_IN` и `OBJECT_CLAIMED` в Java — безусловный false.
    #[test]
    fn ap_congregate_and_object_claimed_are_false_like_java() {
        use ok_assets::kwd::things::{ActionPoint, ObjectThing, Thing};

        // AP_CONGREGATE_IN: существо игрока на тайлах AP, условие всё равно false.
        let kwd = instance_kwd(
            vec![
                generic(
                    7,
                    target_type::AP_CONGREGATE_IN,
                    Some(comparison_type::GREATER_OR_EQUAL_TO),
                    REPEAT_ALWAYS,
                    0,
                    8,
                    &[("playerId", 3), ("targetId", 0), ("targetType", 3), ("value", 0)],
                ),
                action(
                    8,
                    action_type::FLAG,
                    0,
                    &[
                        ("flagId", 11),
                        ("flag", flag_action_type::EQUAL),
                        ("value", 1),
                    ],
                ),
            ],
            vec![Thing::ActionPoint(ActionPoint {
                start_x: 0,
                start_y: 0,
                end_x: 1,
                end_y: 0,
                trigger_id: 7,
                id: 1,
                ..ActionPoint::default()
            })],
        );
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(system.state().flag(11), 0, "Java возвращает false");

        // OBJECT_CLAIMED: объект игрока, условие всё равно false.
        let kwd = instance_kwd(
            vec![
                generic(
                    6,
                    target_type::OBJECT_CLAIMED,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    8,
                    &[],
                ),
                action(
                    8,
                    action_type::FLAG,
                    0,
                    &[
                        ("flagId", 12),
                        ("flag", flag_action_type::EQUAL),
                        ("value", 1),
                    ],
                ),
            ],
            vec![Thing::Object(ObjectThing {
                pos_x: 1,
                pos_y: 0,
                trigger_id: 6,
                object_id: 1,
                player_id: 3,
                ..ObjectThing::default()
            })],
        );
        let mut world = build_world(&kwd, &[3]);
        let mut system = TriggerSystem::new();
        for _ in 0..3 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(system.state().flag(12), 0, "Java возвращает false");
    }

    /// Порядок такта (`GameController.java:305-311`): уровень, экземпляры
    /// (Party, Creature, Object, Door, AP), игроки. Наблюдается по событиям
    /// `SET_ALLIANCE` с разными `playerOneId` в одном такте.
    #[test]
    fn tick_order_is_level_instances_then_players() {
        use ok_assets::kwd::catalog::Player;

        let alliance = |id: u16, one: u32| {
            action(
                id,
                action_type::SET_ALLIANCE,
                0,
                &[
                    ("playerOneId", one),
                    ("playerTwoId", 4),
                    ("available", 1),
                ],
            )
        };
        let mut kwd = creature_instance_kwd(
            vec![
                // Уровень (trigger 10).
                always_active(10, REPEAT_ALWAYS, 0, 11),
                alliance(11, 30),
                // Дерево существа (trigger 1): ветка 1 -> 2.
                always_active(1, REPEAT_ALWAYS, 0, 2),
                alliance(2, 31),
                // Дерево игрока 3 (trigger 20).
                always_active(20, REPEAT_ALWAYS, 0, 21),
                alliance(21, 32),
            ],
            1,
            0,
        );
        kwd.level = Some(LevelInfo {
            trigger_id: 10,
            ticks_per_sec: 30,
            ..LevelInfo::default()
        });
        kwd.players = Some(
            [(
                3,
                Player {
                    player_id: 3,
                    trigger_id: 20,
                    ..Player::default()
                },
            )]
            .into(),
        );
        let mut world = build_world(&kwd, &[3, 4]);
        let mut system = TriggerSystem::new();
        // 1-й такт входит в ветви, 2-й исполняет действия во всех трёх деревьях.
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        let ones: Vec<u8> = system
            .take_events()
            .iter()
            .filter_map(|event| match event {
                TriggerEvent::SetAlliance { player_one_id, .. } => Some(*player_one_id),
                _ => None,
            })
            .collect();
        assert_eq!(ones, vec![30, 31, 32], "уровень -> существо -> игрок");
    }

    /// Breach: колбэки `World` запускают корневые ветви игрока-получателя
    /// (dungeon, `roomId`-фильтр игнорируется) и игрока-работника (enemy) —
    /// даже though опросом условия всегда false.
    #[test]
    fn breach_callbacks_run_matching_root_branches() {
        use ok_assets::kwd::catalog::Player;
        use ok_assets::kwd::variables::{MiscType, MiscVariable};

        // Тайл стены игрока 4 (terrain 1: SOLID|OWNABLE, в 2), скала — 2.
        let wall = Terrain {
            terrain_id: 1,
            flags: terrain_flag::SOLID | terrain_flag::OWNABLE | terrain_flag::ATTACKABLE,
            starting_health: 100,
            max_health: 100,
            destroyed_type_terrain_id: 2,
            ..Terrain::default()
        };
        let rock = Terrain {
            terrain_id: 2,
            flags: terrain_flag::SOLID,
            starting_health: 100,
            max_health: 100,
            destroyed_type_terrain_id: 2,
            ..Terrain::default()
        };
        let different = Terrain { terrain_id: 3, ..rock.clone() };
        let flag_action = |id: u16, flag_id: u32| {
            action(
                id,
                action_type::FLAG,
                0,
                &[
                    ("flagId", flag_id),
                    ("flag", flag_action_type::EQUAL),
                    ("value", 1),
                ],
            )
        };
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 0,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 1,
                    player_id: 4,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some([(1, wall), (2, rock), (3, different)].into()),
            triggers: Some(vec![
                // Игрок 3: враг пробил стену сам.
                generic(
                    1,
                    target_type::PLAYER_ENEMY_BREACHED,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    5,
                    &[("playerId", 99)],
                ),
                // The owner already ran. If our script is deferred, its
                // ALTER will replace the native rubble rather than precede it.
                generic(5, target_type::FLAG, Some(comparison_type::EQUAL_TO), 1, 0, 6,
                    &[("targetId", 6), ("flag", 1), ("value", 1)]),
                action(6, action_type::ALTER_TERRAIN_TYPE, 2,
                    &[("posX", 1), ("posY", 1), ("terrainId", 3), ("playerId", 3)]),
                flag_action(2, 5),
                // Игрок 4: его стену пробили (авторский playerId игнорируется).
                generic(
                    3,
                    target_type::PLAYER_DUNGEON_BREACHED,
                    None,
                    REPEAT_ALWAYS,
                    0,
                    4,
                    &[("playerId", 99)],
                ),
                flag_action(4, 6),
            ]),
            players: Some(
                [
                    (
                        3,
                        Player {
                            player_id: 3,
                            trigger_id: 1,
                            ..Player::default()
                        },
                    ),
                    (
                        4,
                        Player {
                            player_id: 4,
                            trigger_id: 3,
                            ..Player::default()
                        },
                    ),
                ]
                .into(),
            ),
            ..KwdFile::default()
        };
        // Урон за удар: 300/с при 30 Гц = 10; здоровье тайла ставим в 10.
        kwd.vars.variables.insert(
            MiscType::DigEnemyWallHealth.value(),
            MiscVariable {
                variable_id: MiscType::DigEnemyWallHealth.value(),
                value: 300.0,
                ..Default::default()
            },
        );
        let mut world = build_world(&kwd, &[3, 4]);
        world.tile_mut(0, 0).expect("tile").health = 10;

        let mut system = TriggerSystem::new();
        system.tick(&kwd, &mut world, 0.0, 1.0);
        assert_eq!(system.state().flag(5), 0);
        assert_eq!(system.state().flag(6), 0, "опросом breach не срабатывает");

        world.damage_tile_with_worker(&kwd, (0, 0), 3, None, Some(&mut system));
        assert_eq!(world.tile(0, 0).unwrap().terrain_id, 2, "script ran before native replacement");
        assert_eq!(system.state().flag(6), 1, "dungeon breach владельцу 4");
        assert_eq!(system.state().flag(5), 1, "enemy breach работнику 3");
    }

    /// `CreatureTriggerLogicController.initTriggers`: при общем `triggerId`
    /// последняя категория put побеждает — Keeper после Good.
    #[test]
    fn shared_creature_trigger_binds_last_category() {
        use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
        use ok_assets::kwd::things::{CreatureThing, GoodCreature, KeeperCreature, Thing};

        let def = |creature_id: i16| {
            (
                creature_id,
                Creature {
                    creature_id,
                    attributes: CreatureAttributes {
                        width: 0.75,
                        height: 0.75,
                        hp: 100,
                        speed: 2.0,
                        run_speed: 3.0,
                        ..CreatureAttributes::default()
                    },
                    ..Creature::default()
                },
            )
        };
        let kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 0,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 2,
                height: 1,
                tiles: (0..2)
                    .map(|_| Tile {
                        terrain_id: 1,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some([(1, terrain(1))].into()),
            creatures: Some([def(1), def(2)].into()),
            things: Some(vec![
                Thing::GoodCreature(GoodCreature {
                    base: CreatureThing {
                        creature_id: 1,
                        pos_x: 0,
                        pos_y: 0,
                        level: 1,
                        initial_health: 100,
                        trigger_id: 1,
                        ..CreatureThing::default()
                    },
                    ..GoodCreature::default()
                }),
                Thing::KeeperCreature(KeeperCreature {
                    player_id: 3,
                    base: CreatureThing {
                        creature_id: 2,
                        pos_x: 1,
                        pos_y: 0,
                        level: 1,
                        initial_health: 100,
                        trigger_id: 1,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
            ]),
            triggers: Some(vec![
                always_active(1, REPEAT_ALWAYS, 0, 2),
                action(2, action_type::SHOW_HEALTH_FLOWER, 0, &[("value", 3)]),
            ]),
            ..KwdFile::default()
        };
        let mut world = build_world(&kwd, &[3]);
        let keeper_creature = world
            .creatures()
            .find(|(_, creature)| creature.creature_id == 2)
            .expect("keeper creature")
            .0;
        let mut system = TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::ShowHealthFlower {
                creature_id: keeper_creature,
                value: 3,
                player_id: 3,
                trigger_id: 2,
            }],
            "Keeper-категория перебила Good при общем triggerId"
        );
    }

    /// `setTypeAvailable` для существ: начальный список сортируется по
    /// `Creature.compareTo` (`orderInEditor`), не по числовому id.
    #[test]
    fn available_creatures_seeded_in_editor_order() {
        use ok_assets::kwd::variables::{Availability, AvailabilityType, AvailabilityValue};

        let def = |creature_id: i16, order_in_editor: u8| {
            (
                creature_id,
                Creature {
                    creature_id,
                    order_in_editor,
                    ..Creature::default()
                },
            )
        };
        let mut kwd = level_kwd(Vec::new(), 0);
        kwd.creatures = Some([def(5, 10), def(7, 30), def(9, 2)].into());
        kwd.vars.availabilities = [5, 7, 9]
            .into_iter()
            .map(|type_id| Availability {
                r#type: AvailabilityType::Creature as u16,
                player_id: 3,
                type_id,
                value: AvailabilityValue::Available as i32,
            })
            .collect();
        let world = build_world(&kwd, &[3]);

        assert_eq!(
            world.keeper(3).expect("keeper 3").available_creatures(),
            &[9, 5, 7],
            "порядок редактора: 9 (2), 5 (10), 7 (30)"
        );
    }

    /// OD-1 F1 (аудит п.5): Java-`compare` принимает float — все вызовы
    /// передают int, расширяющийся во float, и дальше 2²⁴ соседние величины
    /// сравниваются как равные (`PlayerTriggerControl.java:300-304`).
    #[test]
    fn int_conditions_widen_to_float_like_java() {
        let mut snapshot = with_player(3, PlayerSnapshot::default());
        snapshot.players.get_mut(&3).expect("player 3").gold = 16_777_217;

        // 2²⁴ и 2²⁴ + 1 во float равны: EQUAL_TO срабатывает, GREATER_THAN нет.
        assert!(player_condition(
            target_type::PLAYER_GOLD,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("flag", 1), ("value", 16_777_216)],
            &snapshot,
        ));
        assert!(!player_condition(
            target_type::PLAYER_GOLD,
            Some(comparison_type::GREATER_THAN),
            3,
            &[("flag", 1), ("value", 16_777_216)],
            &snapshot,
        ));

        // В точном диапазоне float сравнение остаётся строгим.
        snapshot.players.get_mut(&3).expect("player 3").gold = 5;
        assert!(!player_condition(
            target_type::PLAYER_GOLD,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("flag", 1), ("value", 6)],
            &snapshot,
        ));
    }

    /// OD-1 F1 (аудит п.5): `PlayerTriggerControl.java:304` сравнивает
    /// `Integer.compare(target, value)` с нулём — точный результат
    /// (−1/0/1), расширенный во float, даже дальше 2²⁴.
    #[test]
    fn room_furniture_compares_via_integer_compare_exactly() {
        let mut snapshot = with_player(3, PlayerSnapshot::default());
        snapshot
            .players
            .get_mut(&3)
            .expect("player 3")
            .furniture
            .insert(0, 16_777_217);

        // Integer.compare(16_777_217, 16_777_216) = 1 > 0: не «равно».
        assert!(player_condition(
            target_type::PLAYER_ROOM_FURNITURE,
            Some(comparison_type::GREATER_THAN),
            3,
            &[("roomId", 0), ("value", 16_777_216)],
            &snapshot,
        ));
        assert!(!player_condition(
            target_type::PLAYER_ROOM_FURNITURE,
            Some(comparison_type::EQUAL_TO),
            3,
            &[("roomId", 0), ("value", 16_777_216)],
            &snapshot,
        ));
    }
    #[test]
    fn make_objective_targets_map_to_player_objective() {
        assert_eq!(player_objective_from_target(0), Some(None));
        assert_eq!(player_objective_from_target(1), Some(Some(1)));
        assert_eq!(player_objective_from_target(2), Some(Some(2)));
        assert_eq!(player_objective_from_target(3), Some(Some(3)));
        assert_eq!(player_objective_from_target(4), None);
    }

}
