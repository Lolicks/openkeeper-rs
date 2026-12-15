//! Порт `RoomActionQueue` и серверной части `GameWorldController.build`/
//! `sell`: заявки игрока раскладываются на волны диагоналей, каждая волна
//! строит или продаёт свои тайлы в том же такте логики.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::KwdFile;

use super::{AiState, GameEvent, GameEventType, World};
use crate::navigation::Point;

/// Заявка выбора тайлов: рамка и вид действия.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomSelection {
    pub start: (i32, i32),
    pub end: (i32, i32),
    pub kind: RoomSelectionKind,
}

/// Что делает заявка: строит комнату или продаёт.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomSelectionKind {
    Build { room_id: u8 },
    Sell,
}

impl RoomSelection {
    pub fn build(start: (i32, i32), end: (i32, i32), room_id: u8) -> Self {
        Self {
            start,
            end,
            kind: RoomSelectionKind::Build { room_id },
        }
    }

    pub fn sell(start: (i32, i32), end: (i32, i32)) -> Self {
        Self {
            start,
            end,
            kind: RoomSelectionKind::Sell,
        }
    }
}

/// Активная заявка с подготовленным замыканием волны.
struct ActiveSelection {
    selection: RoomSelection,
    width: i32,
    height: i32,
    wave: i32,
    /// Прямоугольник уже проверен (`prepare`) и помечен (для стройки).
    prepared: bool,
    /// `changedTiles` Java: построенные волнами тайлы, по которым в конце
    /// рассылается `onRoomSelectionComplete` (сброс задач существ).
    changed: Vec<Point>,
}

/// Порт `RoomActionQueue`: входящие заявки и активные выборы.
///
/// В Java подготовка (`prepareRoomBuild`) возвращает `Consumer` или
/// `null`; здесь подготовка делается один раз на первой волне, а состояние
/// (выбранные тайлы для стройки) лежит в `World`.
#[derive(Default)]
pub(super) struct RoomActionQueue {
    incoming: Vec<RoomSelection>,
    active: Vec<ActiveSelection>,
}

impl RoomActionQueue {
    pub fn add(&mut self, selection: RoomSelection) {
        self.incoming.push(selection);
    }


    /// `RoomActionQueue.clear`: очередь сбрасывается при конце игры.
    #[allow(dead_code)] // Вызывается, когда игра закончится (ещё не подключено).
    pub fn clear(&mut self) {
        self.incoming.clear();
        self.active.clear();
    }

    fn take_incoming(&mut self) {
        // Java: сначала забрать все входящие, затем обходить активные.
        for selection in std::mem::take(&mut self.incoming) {
            self.active.push(ActiveSelection {
                width: (selection.start.0 - selection.end.0).abs(),
                height: (selection.start.1 - selection.end.1).abs(),
                selection,
                wave: 0,
                prepared: false,
                changed: Vec::new(),
            });
        }
    }

    /// `Selection.nextWave`: тайлы диагонали `wave` от `end` к `start`.
    fn next_wave(request: &mut ActiveSelection) -> Vec<(i32, i32)> {
        let mut tiles = Vec::new();
        let (start, end) = (request.selection.start, request.selection.end);
        let dx = start.0.cmp(&end.0) as i32;
        let dy = start.1.cmp(&end.1) as i32;
        let (width, height, wave) = (request.width, request.height, request.wave);
        let mut x_distance = 0.max(wave - height);
        while x_distance <= width.min(wave) {
            tiles.push((end.0 + dx * x_distance, end.1 + dy * (wave - x_distance)));
            x_distance += 1;
        }
        request.wave += 1;
        tiles
    }
}

impl World {
    /// Принять готовую заявку (клиентская часть собирает её в `LevelSimulation`).
    pub fn queue_room_selection(&mut self, selection: RoomSelection) {
        self.room_actions.add(selection);
    }

    /// Порт `GameWorldController.build`: заявка на стройку комнаты.
    pub fn queue_room_build(&mut self, start: (i32, i32), end: (i32, i32), room_id: u8) {
        self.room_actions.add(RoomSelection::build(start, end, room_id));
    }

    /// Порт `GameWorldController.sell`: заявка на продажу рамки.
    pub fn queue_room_sell(&mut self, start: (i32, i32), end: (i32, i32)) {
        self.room_actions.add(RoomSelection::sell(start, end));
    }

    /// Порт `GameWorldController.processRoomActions` (каждый такт логики).
    pub(super) fn process_room_actions(&mut self, kwd: &KwdFile) {
        self.room_actions.take_incoming();
        let mut completed = Vec::new();
        let mut index = 0;
        while index < self.room_actions.active.len() {
            let mut request = self.room_actions.active.remove(index);
            let done = self.process_room_action_wave(kwd, &mut request);
            if done {
                completed.push(request);
            } else {
                self.room_actions.active.insert(index, request);
                index += 1;
            }
        }
        // `notifyOnRoomSelectionComplete` → `TaskManager.resetCreatures`
        // игрока, чья заявка завершилась (в порте заявки принимает только
        // локальный игрок). Пустой список изменённых тайлов не уведомляет.
        let player_id = self.local_player();
        for request in completed {
            if !request.changed.is_empty() {
                self.reset_creatures(player_id);
            }
        }
    }

    /// Одна волна заявки. `true` — выбор закончен.
    fn process_room_action_wave(&mut self, kwd: &KwdFile, request: &mut ActiveSelection) -> bool {
        if !request.prepared {
            let valid = match request.selection.kind {
                RoomSelectionKind::Build { room_id } => {
                    let placement = self.validate_room_placement(
                        kwd,
                        (request.selection.start.0 as f32, request.selection.start.1 as f32),
                        (request.selection.end.0 as f32, request.selection.end.1 as f32),
                        self.local_player(),
                        room_id,
                        self.keeper(self.local_player()).map_or(0, |keeper| keeper.gold()),
                    );
                    placement.is_valid()
                }
                RoomSelectionKind::Sell => true,
            };
            if !valid {
                return true;
            }
            request.prepared = true;
        }
        let wave = RoomActionQueue::next_wave(request);
        let changed = match request.selection.kind {
            RoomSelectionKind::Build { room_id } => self.apply_build_wave(kwd, room_id, &wave),
            RoomSelectionKind::Sell => self.apply_sell_wave(kwd, &wave),
        };
        request.changed.extend(changed);
        request.wave > request.width + request.height
    }

    /// Игрок заявок: в одиночной игре первый хранитель уровня.
    fn local_player(&self) -> u8 {
        self.players.iter().copied().min().unwrap_or(0)
    }

    /// `TaskManager.resetCreatures(playerId)` по завершении выбора комнаты:
    /// существа игрока сбрасывают задачи в `IDLE`, если они стоят в `IDLE`
    /// (не рабочий или без пути) или это не рабочий в `WORK`, идущий к
    /// комнате задачи (`isWalkingToJobRoom`). Существа в бою, еде, сне и
    /// прочих состояниях не трогаются.
    ///
    /// `stopCreature` в Java снимает только `Navigation`. В порте
    /// безработный рабочий получает новую задачу из очереди только по
    /// `worker_lost_task` (так `IDLE` замечает снятую задачу), а `exit_state`
    /// для `WORK` очищает задачи; поэтому флаг ставится, если у существа
    /// была задача.
    pub(super) fn reset_creatures(&mut self, player_id: u8) {
        let time = self.game_time;
        for index in 0..self.creatures.len() {
            let creature = &self.creatures[index];
            if creature.owner_id != player_id || creature.removed {
                continue;
            }
            let in_idle = creature.ai_state.is_none_or(|state| state == AiState::Idle);
            let reset = if in_idle {
                !creature.worker || creature.navigation().is_none()
            } else {
                !creature.worker
                    && creature.ai_state == Some(AiState::Work)
                    && Self::walks_to_job_room(self, index)
            };
            if reset {
                // `changeState(IDLE)`: `exit` прежнего состояния (у WORK
                // снимает задачи), `enter` нового в порте отложен до такта
                // безработных; флаг заставляет его искать работу.
                let had_work = self.creatures[index].ai_state == Some(AiState::Work);
                self.creatures[index].stop_navigation();
                self.creatures[index].exit_state();
                if had_work {
                    self.creatures[index].worker_lost_task = true;
                }
                self.creatures[index].ai_state = Some(AiState::Idle);
                self.creatures[index].state_started_at = time;
            }
        }
    }

    /// `TaskManager.isWalkingToJobRoom`: задача не `CLAIM_LAIR`, цель не
    /// достигнута, и существо ещё не в комнате цели (внутри комнаты ходьба
    /// часть работы). Цель задачи (`TaskComponent.targetLocation`):
    /// логово, еда, жалованье, тренировка и т.п. — тайл их задачи.
    fn walks_to_job_room(&self, index: usize) -> bool {
        let creature = &self.creatures[index];
        if matches!(creature.lair_work, Some(super::LairWork::Claim { .. })) {
            return false;
        }
        let target = creature.lair_work.map(|work| work.tile()).or_else(|| {
            creature.pay_work.map(|work| work.tile)
        });
        let Some(target) = target else {
            return false;
        };
        if creature.is_at_work_target(
            [f32::from(target.0), f32::from(target.1)],
            [f32::from(target.0), f32::from(target.1)],
        ) {
            return false;
        }
        let Some(creature_tile) = crate::movement::position_tile(creature.pose.position) else {
            return false;
        };
        let room_of = |tile: Point| self.tile(tile.0, tile.1).and_then(|tile| tile.room_id);
        let target_room = room_of(target);
        target_room.is_none() || target_room != room_of(creature_tile)
    }

    /// Порт тела `Consumer.accept` из `prepareRoomBuild`: строит тайлы
    /// волны, которые всё ещё подходят, и оплачивает каждый. Возвращает
    /// построенные тайлы (`changedTiles` в Java).
    fn apply_build_wave(&mut self, kwd: &KwdFile, room_id: u8, wave: &[(i32, i32)]) -> Vec<Point> {
        let player_id = self.local_player();
        let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)).cloned() else {
            return Vec::new();
        };
        let mut built = Vec::new();
        for &(x, y) in wave {
            let (Ok(tx), Ok(ty)) = (u16::try_from(x), u16::try_from(y)) else {
                continue;
            };
            if !self.is_buildable(kwd, tx, ty, player_id, room_id) {
                continue;
            }
            if !self.pay_for_room(&room, 1, player_id) {
                continue;
            }
            let was_room = self.tile(tx, ty).and_then(|tile| tile.room_id).is_some();
            self.build_room_tile(kwd, tx, ty, &room, player_id);
            if !was_room {
                built.push((tx, ty));
            }
        }
        if built.is_empty() {
            return built;
        }
        for &(x, y) in &built {
            self.emit_game_event(
                GameEvent::new(GameEventType::RoomTileBuilt)
                    .about_room(u32::MAX, room_id, Some((x, y))),
            );
        }
        // Одно объявление на всю постановку (`notifyBuildEvents`).
        if let Some(&(x, y)) = built.first() {
            self.emit_game_event(
                GameEvent::new(GameEventType::RoomTilesLaid)
                    .about_room(u32::MAX, room_id, Some((x, y))),
            );
        }
        built
    }

    /// Один тайл стройки: смена владельца и террейна, затем регистрация
    /// инстанса (загрузка комнаты, если тайл уже в комнате).
    fn build_room_tile(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        room: &ok_assets::kwd::catalog::Room,
        player_id: u8,
    ) {
        if let Some(tile) = self.tile_mut(x, y) {
            // `buildRoomTiles`: владелец и террейн комнаты.
            tile.owner_id = player_id;
        }
        self.change_terrain(kwd, x, y, room.terrain_id);
        // `mapController.updateRooms`: loadRoom на построенных тайлах;
        // новый инстанс сразу получает мебель и хранилища (`construct`) и
        // регистрацию золота (`addGoldCapacityToPlayer` уже внутри).
        self.load_room(kwd, x, y, None);
        if let Some(room_index) = self.tile(x, y).and_then(|tile| tile.room_id) {
            self.construct_single_room_furniture(kwd, room_index);
            self.register_built_room(kwd, room_index);
            // `MapController.notifyTileChange` -> `onTileOwnerChanged` и
            // `PlayerRoomControl.onBuild` -> `onRoomBuilt`.
            self.on_tile_owner_changed(&[(x, y)]);
            self.on_room_built_fog(player_id, room_index);
        }
        self.mark_dirty(kwd, x, y);
    }

    /// Продажа тайлов волны: снимает комнату целиком при первом проданном
    /// тайле (в порте `sell_room` продаёт всю комнату, как и Java, где
    /// `removeSoldRoomInstances` удаляет инстанс целиком). Тайл комнаты,
    /// не продаваемый игроком (`isSellable`), не попадает и в `sellTiles`.
    fn apply_sell_wave(&mut self, kwd: &KwdFile, wave: &[(i32, i32)]) -> Vec<Point> {
        let player_id = self.local_player();
        let mut sold_rooms = Vec::new();
        let mut changed = Vec::new();
        for &(x, y) in wave {
            let (Ok(tx), Ok(ty)) = (u16::try_from(x), u16::try_from(y)) else {
                continue;
            };
            if !self.is_sellable(kwd, tx, ty, player_id) {
                continue;
            }
            let Some(room_index) = self.tile(tx, ty).and_then(|tile| tile.room_id) else {
                continue;
            };
            if sold_rooms.contains(&room_index) {
                continue;
            }
            if self.sell_room(kwd, room_index, player_id).is_some() {
                sold_rooms.push(room_index);
                changed.push((tx, ty));
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_sweep_diagonals_from_end() {
        // start (0, 0), end (2, 1): width 2, height 1.
        let mut request = ActiveSelection {
            selection: RoomSelection::sell((0, 0), (2, 1)),
            width: 2,
            height: 1,
            wave: 0,
            prepared: false,
            changed: Vec::new(),
        };
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(2, 1)]);
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(2, 0), (1, 1)]);
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(1, 0), (0, 1)]);
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(0, 0)]);
        // Заканчивается после wave > width + height.
        assert!(request.wave > request.width + request.height);
    }

    #[test]
    fn single_tile_is_one_wave() {
        let mut request = ActiveSelection {
            selection: RoomSelection::sell((3, 3), (3, 3)),
            width: 0,
            height: 0,
            wave: 0,
            prepared: false,
            changed: Vec::new(),
        };
        assert_eq!(RoomActionQueue::next_wave(&mut request), vec![(3, 3)]);
        assert!(request.wave > request.width + request.height);
    }
}
