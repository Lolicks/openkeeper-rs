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
//! Минимальный набор: условия `FLAG`, `TIMER`, `LEVEL_TIME`, `LEVEL_PLAYED`;
//! действия `SET_OBJECTIVE`, `FLAG`, `INITIALIZE_TIMER`, `SET_TIME_LIMIT`,
//! `DISPLAY_TEXT_STRING`, `PLAY_SPEECH`. Остальные — явные TODO.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::{HashMap, HashSet};

use ok_assets::kwd::triggers::{
    action_type, comparison_type, target_type, Trigger, UserData,
};
use ok_assets::kwd::KwdFile;

use crate::game_timer::GameTimer;

/// `TriggerControl.LEVEL_SCORE_FLAG_ID`: `targetId` == 128 — счёт уровня.
pub const LEVEL_SCORE_FLAG_ID: u16 = 128;
/// `TriggerControl.TIME_LIMIT_TIMER_ID`: `targetId`/`timerId` == 16 — лимит.
pub const TIME_LIMIT_TIMER_ID: u16 = 16;
/// `TriggerGenericData.repeatTimes`: 255 = повторять всегда.
pub const REPEAT_ALWAYS: u8 = 255;

/// `GameController.LevelInfo.LEVEL_FLAG_MAX_COUNT`.
const LEVEL_FLAG_MAX_COUNT: usize = 128;
/// `GameController.LevelInfo.LEVEL_TIMER_MAX_COUNT`.
const LEVEL_TIMER_MAX_COUNT: usize = 16;

/// `TriggerAction.FlagTargetValueActionType`: биты поля `flag`.
mod flag_action_type {
    pub const VALUE: u32 = 0x002;
    pub const TARGET: u32 = 0x004;
    pub const EQUAL: u32 = 0x008;
    pub const PLUS: u32 = 0x010;
    pub const MINUS: u32 = 0x020;
}

/// Наблюдаемое действие триггера. В Java это вызовы `PlayerService` /
/// контроллеров; в каркасе они складываются в очередь событий.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerEvent {
    /// `SET_OBJECTIVE` (`CreatureTriggerControl.java:195-208`).
    SetObjective {
        player_id: u8,
        job_type: u8,
        action_point_id: u32,
        trigger_id: u16,
    },
    /// `DISPLAY_TEXT_STRING` (`PlayerTriggerControl.java:484-489`).
    DisplayTextString { text_id: u32, trigger_id: u16 },
    /// `PLAY_SPEECH` (`PlayerTriggerControl.java:473-482`).
    PlaySpeech {
        speech_id: u32,
        show_text: bool,
        introduction: bool,
        path_id: u16,
        trigger_id: u16,
    },
}

/// Порт `GameController.LevelInfo`: флаги, таймеры, лимит и счёт уровня.
#[derive(Debug, Clone)]
pub struct TriggerState {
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
            flags: vec![0; LEVEL_FLAG_MAX_COUNT],
            timers: (0..LEVEL_TIMER_MAX_COUNT).map(|_| GameTimer::new()).collect(),
            time_limit: None,
            level_score: 0,
        }
    }
}

impl TriggerState {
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

/// Одно дерево `TriggerControl` (искусственный корень + один `triggerId`).
#[derive(Debug, Clone)]
pub struct TriggerControl {
    nodes: Vec<Node>,
    root: usize,
    /// Порт `TriggerControl.trigger`.
    trigger: usize,
    /// `None` для уровня, `Some(id)` для `PlayerTriggerControl`.
    player_id: Option<u8>,
}

impl TriggerControl {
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
        };
        control.parse(0, trigger_id, &by_id, 0);
        Some(control)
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
        loop {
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
        _tpf: f32,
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
                    if next.is_none() && self.is_active(child, state, game_time) {
                        self.nodes[self.trigger].set_last_trigger(Some(child));
                        next = Some(child);
                    }
                    i += 1;
                }
                NodeKind::Action { .. } => {
                    // Действие выполняется при обходе, независимо от условий.
                    self.do_action(child, state, events);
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

    /// Порт `TriggerControl.isActive` (`TriggerControl.java:140-200`) и
    /// базовая часть `PlayerTriggerControl.isActive` (`:128-327`).
    fn is_active(&self, node: usize, state: &TriggerState, game_time: f64) -> bool {
        let NodeKind::Generic {
            target_type: condition,
            comparison,
            ..
        } = self.nodes[node].kind
        else {
            return false;
        };
        let data = &self.nodes[node].data;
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
            // В Java `TriggerControl.isActive` эта ветка явно возвращает
            // `false` (строки 187-188). Сохраняем точное поведение и
            // оставляем TODO на будущее.
            target_type::LEVEL_PLAYED => {
                // TODO(Java TriggerControl.java:187): LEVEL_PLAYED не
                // реализован и никогда не активен.
                return false;
            }
            other => {
                // TODO(Java TriggerControl.java:183-191,
                // PlayerTriggerControl.java:137-319): остальные условия
                // (существа, игрок, дверь, объект, AP, партия) не портированы.
                // Не логируем каждый такт: Java делает warning на вызов.
                let _ = other;
                return false;
            }
        };

        compare(target, comparison, value)
    }

    /// Порт `TriggerControl.doAction` (`TriggerControl.java:202-354`) и
    /// действий `PlayerTriggerControl.java:339-511`.
    fn do_action(&mut self, node: usize, state: &mut TriggerState, events: &mut Vec<TriggerEvent>) {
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
                    state.time_limit = Some(data_u32(&data, "value") as f32);
                } else {
                    // Java: `logger.warning("Only level time limit supported!")`.
                }
            }
            action_type::DISPLAY_TEXT_STRING => {
                // `PlayerTriggerControl.java:484-489`.
                events.push(TriggerEvent::DisplayTextString {
                    text_id: data_u32(&data, "textId"),
                    trigger_id,
                });
            }
            action_type::PLAY_SPEECH => {
                // `PlayerTriggerControl.java:473-482`: `showText = text == 0`.
                events.push(TriggerEvent::PlaySpeech {
                    speech_id: data_u32(&data, "speechId"),
                    show_text: data_u32(&data, "text") == 0,
                    introduction: data_u32(&data, "introduction") != 0,
                    path_id: data_u16(&data, "pathId"),
                    trigger_id,
                });
            }
            action_type::SET_OBJECTIVE => {
                // `CreatureTriggerControl.java:195-208`: в каркасе нет
                // существа-получателя, поэтому действие наблюдаемое.
                events.push(TriggerEvent::SetObjective {
                    player_id: data_u32(&data, "playerId") as u8,
                    job_type: data_u32(&data, "type") as u8,
                    action_point_id: data_u32(&data, "actionPointId"),
                    trigger_id,
                });
            }
            other => {
                // TODO(Java TriggerControl.java:202-354,
                // PlayerTriggerControl.java:339-511): CREATE_CREATURE, MAKE,
                // WIN_GAME, GENERATE_CREATURE, SET_ALLIANCE и остальные.
                let _ = (other, trigger_id);
            }
        }
    }
}

fn data_u32(data: &UserData, key: &str) -> u32 {
    data.get(key).copied().unwrap_or(0)
}

fn data_u16(data: &UserData, key: &str) -> u16 {
    data_u32(data, key) as u16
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

/// Порт `TriggerControl.compare`.
fn compare(target: i32, comparison: Option<u8>, value: i32) -> bool {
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
            // Java: `logger.warning("Comparison Type not supported!")`.
            let _ = other;
            false
        }
    }
}

/// Порт `TriggerControl` для уровня и `PlayerTriggerLogicController` для
/// игроков. Держит общее `LevelInfo` (флаги/таймеры/лимит/счёт) и очередь
/// событий.
#[derive(Debug, Default)]
pub struct TriggerSystem {
    state: TriggerState,
    controls: Vec<TriggerControl>,
    events: Vec<TriggerEvent>,
    loaded: bool,
}

impl TriggerSystem {
    pub fn new() -> Self {
        Self::default()
    }

    /// Такт после мировой логики: как `GameController.processTick`
    /// (`GameController.java:299-309`) — сперва лимит и таймеры, затем
    /// деревья триггеров. `players` — участники уровня (`world.players`).
    pub fn tick(
        &mut self,
        kwd: &KwdFile,
        players: &HashSet<u8>,
        game_time: f64,
        tpf: f32,
    ) {
        if !self.loaded {
            self.loaded = true;
            self.load(kwd, players);
        }
        self.state.tick(tpf);
        let state = &mut self.state;
        let events = &mut self.events;
        for control in &mut self.controls {
            control.update(state, game_time, tpf, events);
        }
    }

    fn load(&mut self, kwd: &KwdFile, players: &HashSet<u8>) {
        let Some(triggers) = kwd.triggers.as_ref() else {
            return;
        };
        // Уровневый `TriggerControl` создаётся первым (`GameController.java:179-182`).
        if let Some(level) = kwd.level.as_ref() {
            if let Some(control) = TriggerControl::load(triggers, level.trigger_id, None) {
                self.controls.push(control);
            }
        }
        // `PlayerTriggerLogicController`: по `Player.triggerId` участников.
        let mut ids: Vec<u8> = players.iter().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let trigger_id = kwd
                .players
                .as_ref()
                .and_then(|players| players.get(&id))
                .map_or(0, |player| player.trigger_id);
            if let Some(control) = TriggerControl::load(triggers, trigger_id, Some(id)) {
                self.controls.push(control);
            }
        }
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
        self.controls.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::triggers::{TriggerAction, TriggerCommon, TriggerGeneric};
    use ok_assets::kwd::{KwdFile, LevelInfo};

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

    fn level_kwd(triggers: Vec<Trigger>, trigger_id: u16) -> KwdFile {
        KwdFile {
            level: Some(LevelInfo {
                trigger_id,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            triggers: Some(triggers),
            ..KwdFile::default()
        }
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

    fn run(system: &mut TriggerSystem, kwd: &KwdFile, ticks: usize) {
        let players = HashSet::new();
        for _ in 0..ticks {
            system.tick(kwd, &players, 0.0, 1.0);
        }
    }

    /// `repeatTimes = 255` — всегда; `1` — действие отрабатывает один раз и
    /// удаляется; `2` — два раза, как `TriggerGenericData.subRepeatTimes`.
    #[test]
    fn repeat_times_255_is_forever_and_exhausted_actions_are_removed() {
        for (repeat_times, expected) in [(REPEAT_ALWAYS, 2), (1, 1), (2, 2)] {
            let kwd = level_kwd(
                vec![
                    always_active(1, repeat_times, 0, 2),
                    text_action(2, 0, 42),
                ],
                1,
            );
            let mut system = TriggerSystem::new();
            run(&mut system, &kwd, 6);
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
        let kwd = level_kwd(
            vec![
                always_active(1, REPEAT_ALWAYS, 3, 2),
                text_action(2, 0, 10),
                always_active(3, REPEAT_ALWAYS, 0, 4),
                text_action(4, 0, 20),
            ],
            1,
        );
        let mut system = TriggerSystem::new();
        run(&mut system, &kwd, 4);
        assert_eq!(
            system.events(),
            &[
                TriggerEvent::DisplayTextString {
                    text_id: 10,
                    trigger_id: 2
                },
                TriggerEvent::DisplayTextString {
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
        let setter = level_kwd(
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
        run(&mut system, &setter, 2);
        assert_eq!(system.state().flag(3), 7);

        // Условие FLAG: flag[3] == 7.
        let conditional = level_kwd(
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
        run(&mut system, &conditional, 4);
        assert!(system.events().is_empty(), "флаг ещё не установлен");

        system.state_mut().set_flag(3, 7);
        run(&mut system, &conditional, 2);
        assert_eq!(
            system.events(),
            &[TriggerEvent::DisplayTextString {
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
        let starter = level_kwd(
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
        run(&mut system, &starter, 2);
        assert!(system.state().timer_active(5));
        run(&mut system, &starter, 2);
        assert_eq!(system.state().timer_time(5), 2.0);

        // TIMER targetId=5 >= 2.
        let conditional = level_kwd(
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
        run(&mut system, &conditional, 3);
        assert_eq!(
            system.events(),
            &[TriggerEvent::DisplayTextString {
                text_id: 9,
                trigger_id: 2
            }]
        );
    }
}
