//! Порт азартных игр Казино: задача `Gamble`, `CasinoBigWinner` и
//! `CollectWinnings`, часть `CasinoSystem` (объявление джекпота,
//! обратный отсчёт и гнев за просрочку) — OpenKeeper, GPL-3.0-or-later.
//!
//! Раз в секунду у существа меняются настроение и золото по режиму
//! выплат комнаты (`PayOut.SMILES`/`MONEY`), раз в 4 секунды —
//! доля казино (хранитель платит улыбки или деньги падают кучей на
//! пол комнаты), бросок `nextInt(chance) == 42` — джекпот. Победитель
//! празднует 10 секунд (`CELEBRATING`), затем собирает выигрыш в
//! Сокровищнице или Сердце; не успел за
//! `GAMBLING_JACKPOT_PAY_TIME_LIMIT` — все существа хранителя злятся.
//!
//! Не перенесено: дискотека Казино (`CasinoDisco`, состояние
//! `DANCING`, фейерверки) и рулетка (`SpinSystem`) — следующим куском;
//! переключатель выплат на мебели (`switchFurniture`, объект 95)
//! и колёса рулетки (объект 30) при постройке комнат тоже там.

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::keeper::KEEPER1_ID;
use crate::movement::{distance_squared, position_tile, PlanePoint};
use crate::navigation::{offset, room_accessible, JavaRandom, PathFinder, Point};

use super::events::{GameEvent, GameEventType};
use super::mood::{REASON_GENERAL, REASON_NO_WORK, REASON_OTHER};
use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId};

/// Комната Казино (id 15).
pub(super) const CASINO_ROOM_ID: u8 = 15;
/// Комната Сокровищницы (id 9) и Сердце (id 5) хранят золото.
const TREASURY_ROOM_ID: u8 = 9;
const DUNGEON_HEART_ROOM_ID: u8 = 5;
/// `Gamble.JACKPOT_NUMBER`.
const JACKPOT_NUMBER: u32 = 42;
/// `Gamble.CASINO_SHARE_INTERVAL_SECONDS`.
const CASINO_SHARE_INTERVAL_SECONDS: i32 = 4;
/// `CreatureController.BIG_WINNER_CELEBRATION_SECONDS`.
const BIG_WINNER_CELEBRATION_SECONDS: f64 = 10.0;
/// `CasinoController.ROULETTE_TABLE_OBJECT_ID`.
const ROULETTE_TABLE_OBJECT_ID: u8 = 87;

/// Режим выплат Казино (`Casino.PayOut`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayOut {
    Smiles,
    Money,
}

/// Порт компонента `CasinoBigWinner`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CasinoBigWinner {
    pub time_left: f64,
    pub winnings: i32,
    pub slap_count: i32,
    /// Внутреннее: `startDisco` в Java срабатывает по добавлению
    /// компонента (`EntitySet.getAddedEntities`).
    announced: bool,
}

/// Задача `Gamble` существа.
#[derive(Debug, Clone, Copy)]
pub struct GambleWork {
    pub room_index: u32,
    pub furniture_tile: Point,
    pub position: PlanePoint,
    pub face: Point,
    elapsed: f32,
    seconds_gambled: i32,
    last_time: f64,
    /// `TaskComponent.taskStarted` (пауза голода в `isHungry`).
    pub started: bool,
}

/// Задача `CollectWinnings`: забрать выигрыш из Сокровищницы/Сердца.
#[derive(Debug, Clone, Copy)]
pub struct CollectWork {
    pub room_index: u32,
    pub tile: Point,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn manhattan(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

struct GambleSettings {
    smiles_gold: i32,
    money_gold: i32,
    smiles_anger: i32,
    money_anger: i32,
    smiles_chance: i32,
    money_chance: i32,
    jackpot_amount: i32,
    jackpot_pay_time_limit: i32,
    max_gold_pile: i32,
}

fn gamble_settings(kwd: &KwdFile) -> GambleSettings {
    let get = |kind: MiscType| misc_value(kwd, kind) as i32;
    GambleSettings {
        smiles_gold: get(MiscType::GamblingModifyCreatureMoneySmilesPerSecond),
        money_gold: get(MiscType::GamblingModifyCreatureMoneyMoneyPerSecond),
        smiles_anger: get(MiscType::GamblingModifyCreatureAngerSmilesPerSecond),
        money_anger: get(MiscType::GamblingModifyCreatureAngerMoneyPerSecond),
        smiles_chance: get(MiscType::GamblingCreatureJackpotChanceSmilesPerSecond),
        money_chance: get(MiscType::GamblingCreatureJackpotChanceMoneyPerSecond),
        jackpot_amount: get(MiscType::GamblingJackpotBasicAmount),
        jackpot_pay_time_limit: get(MiscType::GamblingJackpotPayTimeLimit),
        max_gold_pile: get(MiscType::MaxGoldPileOutsideTreasury),
    }
}

impl World {
    /// Режим выплат комнаты (`CasinoController.getPayOut`; по умолчанию
    /// `SMILES` — конструктор ставит его при отсутствии компонента).
    pub fn casino_pay_out(&self, room_index: u32) -> PayOut {
        self.casinos
            .get(&room_index)
            .map_or(PayOut::Smiles, |room| room.pay_out)
    }

    /// Установка режима выплат (`CasinoController.setPayOut`).
    pub fn set_casino_pay_out(&mut self, room_index: u32, pay_out: PayOut) {
        self.casinos.entry(room_index).or_default().pay_out = pay_out;
    }

    fn valid_casino_room(&self, room: u32, owner: u8) -> bool {
        self.rooms.get(room as usize).is_some_and(|r| {
            r.room_id == CASINO_ROOM_ID && r.owner_id == owner && !r.destroyed
        })
    }

    /// `Gamble.isValid`: может покрыть ставку, не крупный победитель,
    /// комната цела (дискотеки в порту пока нет).
    fn gamble_task_valid(&self, kwd: &KwdFile, id: WorldCreatureId, task: &GambleWork) -> bool {
        let creature = &self.creatures[id.0];
        let settings = gamble_settings(kwd);
        creature.gold > settings.money_gold.abs()
            && creature.casino_big_winner.is_none()
            && self.valid_casino_room(task.room_index, creature.owner_id)
            && self
                .tile(task.furniture_tile.0, task.furniture_tile.1)
                .and_then(|t| t.room_id)
                == Some(task.room_index)
    }

    fn casino_benches(&self, kwd: &KwdFile, room_index: u32) -> (Vec<Point>, i32) {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return (Vec::new(), 0);
        };
        let (floor, wall) = self.room_furniture_tiles(kwd, room);
        let furniture = floor.len() + wall.len();
        let capacity = if furniture > 0 { furniture as i32 + 1 } else { 0 };
        let mut benches = floor;
        benches.extend(wall);
        (benches, capacity)
    }

    /// Ближайший свободный предмет мебели ближайшего Казино
    /// (`assignClosestRoomTask` для `GAMBLER`: объект занимает один
    /// игрок, свободные точки обязательны).
    fn closest_casino_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let owner = creature.owner_id;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.room_id != CASINO_ROOM_ID || room.owner_id != owner || room.destroyed {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for index in rooms.into_values() {
            let (benches, capacity) = self.casino_benches(kwd, index);
            if capacity == 0 {
                continue;
            }
            let reserved: Vec<Point> = self
                .creatures
                .iter()
                .filter_map(|c| {
                    c.gamble_work
                        .filter(|work| work.room_index == index)
                        .map(|work| work.furniture_tile)
                })
                .collect();
            let occupants = self
                .creatures
                .iter()
                .filter(|c| c.gamble_work.is_some_and(|w| w.room_index == index))
                .count() as i32;
            if occupants >= capacity {
                continue;
            }
            let free: Vec<Point> = benches
                .into_iter()
                .filter(|&tile| {
                    !reserved.contains(&tile) && room_accessible(self, kwd, None, tile, index)
                })
                .collect();
            if free.is_empty() {
                continue;
            }
            // `assignClosestRoomTask` пробует одну случайную точку.
            let chosen = free[rng.next_int(free.len() as u32) as usize];
            if pathfinder.is_reachable(start, chosen) {
                return Some((index, chosen));
            }
        }
        None
    }

    fn make_gamble_work(
        &self,
        kwd: &KwdFile,
        def: &Creature,
        room_index: u32,
        tile: Point,
        time: f64,
        rng: &mut JavaRandom,
    ) -> GambleWork {
        let mut position = center(tile);
        let mut face = tile;
        if let Some((object_id, object_position, on_wall)) = self.furniture_at(kwd, room_index, tile)
        {
            let width = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object_id))
                .map_or(0.0, |object| object.width);
            let distance = 1.1 * (width + def.attributes.width) * 0.5;
            let angle = if object_id == ROULETTE_TABLE_OBJECT_ID {
                if rng.next_boolean() {
                    std::f32::consts::FRAC_PI_2
                } else {
                    -std::f32::consts::FRAC_PI_2
                }
            } else if on_wall {
                (f32::from(tile.0) - object_position[0])
                    .atan2(object_position[2] - f32::from(tile.1))
                    + (rng.next_float() - 0.5) * std::f32::consts::FRAC_PI_2
            } else {
                rng.next_float() * std::f32::consts::TAU
            };
            position = [
                object_position[0] + angle.sin() * distance,
                object_position[2] - angle.cos() * distance,
            ];
            if on_wall {
                let dx = (object_position[0] - f32::from(tile.0)).signum() as i32;
                let dz = (object_position[2] - f32::from(tile.1)).signum() as i32;
                face = offset(tile, dx, dz).unwrap_or(tile);
            }
        }
        GambleWork {
            room_index,
            furniture_tile: tile,
            position,
            face,
            elapsed: 0.0,
            seconds_gambled: 0,
            last_time: time,
            started: false,
        }
    }

    /// `CreatureController.goGambling`: не рабочий, золото больше
    /// ставки, задача `DRINK` доступна.
    pub(super) fn go_gambling(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if creature.worker || i16::from(creature.owner_id) < KEEPER1_ID {
            return false;
        }
        let settings = gamble_settings(kwd);
        if creature.casino_big_winner.is_some() || creature.gold <= settings.money_gold.abs() {
            return false;
        }
        let Some((room_index, tile)) = self.closest_casino_spot(kwd, id, rng) else {
            return false;
        };
        let task = self.make_gamble_work(kwd, def, room_index, tile, time, rng);
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.gamble_work = Some(task);
        true
    }

    /// `WORK.update` для задачи `Gamble`.
    pub(super) fn gamble_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(mut task) = self.creatures[id.0].gamble_work else {
            return;
        };
        if !self.gamble_task_valid(kwd, id, &task) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let dt = ((time - task.last_time).max(0.0)) as f32;
        task.last_time = time;
        let creature = &self.creatures[id.0];
        let at_target = creature.is_at_work_target(center(task.furniture_tile), task.position);
        if at_target {
            task.elapsed += dt;
            task.started = true;
            self.creatures[id.0].gamble_work = Some(task);
            self.gamble_execute(kwd, id, rng);
        } else if creature.navigation().is_none() {
            self.creatures[id.0].gamble_work = Some(task);
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.furniture_tile),
                Some(task.position),
                Some(task.face),
                time,
            );
        } else {
            self.creatures[id.0].gamble_work = Some(task);
        }
    }

    /// `Gamble.executeTask`: по секунде за раз, пока хватает ставки.
    fn gamble_execute(&mut self, kwd: &KwdFile, id: WorldCreatureId, rng: &mut JavaRandom) {
        loop {
            let (room_index, seconds, elapsed) = {
                let Some(task) = self.creatures[id.0].gamble_work else {
                    return;
                };
                (task.room_index, task.seconds_gambled, task.elapsed)
            };
            if seconds + 1 > elapsed as i32 {
                return;
            }
            let settings = gamble_settings(kwd);
            let creature = &self.creatures[id.0];
            if creature.casino_big_winner.is_some() || creature.gold <= settings.money_gold.abs() {
                return;
            }
            if let Some(task) = self.creatures[id.0].gamble_work.as_mut() {
                task.seconds_gambled += 1;
            }
            self.gamble_second(kwd, id, room_index, settings, rng);
        }
    }

    fn gamble_second(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        room_index: u32,
        settings: GambleSettings,
        rng: &mut JavaRandom,
    ) {
        let pay_out = self.casino_pay_out(room_index);
        let smiles = pay_out == PayOut::Smiles;
        let owner = self.creatures[id.0].owner_id;
        // Настроение: три причины сразу.
        let anger = if smiles { settings.smiles_anger } else { settings.money_anger };
        if let Some(mood) = self.creatures[id.0].mood.as_mut() {
            mood.add(REASON_OTHER, anger);
            mood.add(REASON_GENERAL, anger);
            mood.add(REASON_NO_WORK, anger);
        }
        // Золото существа.
        if smiles {
            let creature = &mut self.creatures[id.0];
            let added = settings.smiles_gold.min(creature.max_gold - creature.gold);
            if added > 0 {
                creature.gold += added;
            }
        } else {
            let creature = &mut self.creatures[id.0];
            let taken = creature.gold.min(settings.money_gold.abs());
            creature.gold -= taken;
        }
        // Доля казино раз в 4 секунды.
        let seconds = self.creatures[id.0].gamble_work.map_or(0, |work| work.seconds_gambled);
        if seconds % CASINO_SHARE_INTERVAL_SECONDS == 0 {
            if smiles {
                self.substract_gold(CASINO_SHARE_INTERVAL_SECONDS * settings.smiles_gold, owner);
            } else if let Some(room) = self.rooms.get(room_index as usize) {
                if let Some(centre) = room.center() {
                    let amount = CASINO_SHARE_INTERVAL_SECONDS * settings.money_gold.abs();
                    self.add_loose_gold_pile(kwd, (centre.0, centre.1), amount, rng);
                }
            }
        }
        // Джекпот.
        let chance = if smiles {
            settings.smiles_chance
        } else {
            settings.money_chance
        };
        if chance > 0 && rng.next_int(chance as u32) == JACKPOT_NUMBER {
            self.hit_jackpot(kwd, id, owner, &settings);
        }
    }

    /// `ObjectsController.addLooseGold`: одна куча со случайным
    /// сдвигом в пределах тайла.
    pub(super) fn add_loose_gold_pile(
        &mut self,
        kwd: &KwdFile,
        tile: (i32, i32),
        amount: i32,
        rng: &mut JavaRandom,
    ) {
        if amount <= 0 {
            return;
        }
        let dx = rng.next_float() - 0.5;
        let dz = rng.next_float() - 0.5;
        self.push_object(super::WorldObject {
            object_id: super::OBJECT_GOLD_ID,
            owner_id: super::NEUTRAL_PLAYER_ID,
            position: [tile.0 as f32 + dx, super::FLOOR_HEIGHT, tile.1 as f32 + dz],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: Some(amount),
            health: super::object_health(kwd, super::OBJECT_GOLD_ID),
            damage: 0,
            regeneration: super::object_regeneration(kwd, super::OBJECT_GOLD_ID),
            regeneration_time: None,
            decay: None,
        });
    }

    /// `Gamble.hitJackpot`: один крупный победитель на хранителя,
    /// выигрыш — больший из базового джекпота и зарплат всех существ.
    fn hit_jackpot(
        &mut self,
        _kwd: &KwdFile,
        id: WorldCreatureId,
        owner: u8,
        settings: &GambleSettings,
    ) -> bool {
        let has_winner = self
            .creatures
            .iter()
            .any(|creature| creature.owner_id == owner && creature.casino_big_winner.is_some());
        if has_winner {
            return false;
        }
        let wages: i32 = self
            .creatures
            .iter()
            .filter(|creature| !creature.removed && creature.owner_id == owner)
            .map(|creature| creature.pay)
            .sum();
        self.creatures[id.0].casino_big_winner = Some(CasinoBigWinner {
            time_left: f64::from(settings.jackpot_pay_time_limit),
            winnings: settings.jackpot_amount.max(wages),
            slap_count: 0,
            announced: false,
        });
        true
    }

    /// Порт `CasinoSystem.processTick` (без дискотеки): объявление
    /// победителя, отсчёт времени на получение, гнев за просрочку.
    pub(super) fn tick_casino(&mut self, kwd: &KwdFile, tpf: f32) {
        let pct = misc_value(
            kwd,
            MiscType::GamblingJackpotPayTimeLimitMissedAngerPercentageModifier,
        ) as i32;
        // Объявление новых победителей (startDisco без дискотеки).
        let new_winners: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| {
                creature
                    .casino_big_winner
                    .is_some_and(|winner| !winner.announced)
            })
            .map(|(index, _)| WorldCreatureId(index))
            .collect();
        for id in new_winners {
            if let Some(winner) = self.creatures[id.0].casino_big_winner.as_mut() {
                winner.announced = true;
            }
            let (owner, creature_id, position) = {
                let creature = &self.creatures[id.0];
                (creature.owner_id, creature.creature_id, creature.pose.position)
            };
            let event = GameEvent::new(GameEventType::CasinoJackpot)
                .about_creature(id, creature_id, [position[0], position[1]]);
            self.emit_game_event(event);
            self.emit_game_event(
                GameEvent::new(GameEventType::CasinoJackpotAnnounced).to_player(owner),
            );
            // Празднование: дальше `CELEBRATING.update` сам ведёт
            // собирать выигрыш. Состояние ставится здесь, как в
            // `startDisco` (смена состояния в обход `change_state`).
            let creature = &mut self.creatures[id.0];
            creature.clear_tasks();
            creature.ai_state = Some(AiState::Celebrating);
            creature.state_started_at = self.game_time;
            creature.recorded_state = Some(AiState::Celebrating);
        }
        // Отсчёт времени на получение выигрыша.
        let mut missed: Vec<WorldCreatureId> = Vec::new();
        for (index, creature) in self.creatures.iter_mut().enumerate() {
            let Some(winner) = creature.casino_big_winner.as_mut() else {
                continue;
            };
            winner.time_left -= f64::from(tpf);
            if winner.time_left <= 0.0 {
                missed.push(WorldCreatureId(index));
            }
        }
        for id in missed {
            let owner = self.creatures[id.0].owner_id;
            self.creatures[id.0].casino_big_winner = None;
            for other in self.creatures.iter_mut().filter(|creature| {
                !creature.removed && creature.owner_id == owner
            }) {
                if let Some(mood) = other.mood.as_mut() {
                    let bonus = mood.get(REASON_OTHER) * pct / 100;
                    mood.add(REASON_OTHER, bonus);
                }
            }
        }
    }

    /// `CreatureController.collectWinnings` (без награды за Шлепок):
    /// есть ли крупный победитель и задача сбора.
    pub(super) fn try_collect_winnings(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        if self.creatures[id.0].casino_big_winner.is_none() {
            return false;
        }
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        let Some(start) = position_tile(creature.pose.position) else {
            return false;
        };
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: Vec<(u32, i32)> = Vec::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.owner_id != owner
                || room.destroyed
                || !(room.room_id == TREASURY_ROOM_ID || room.room_id == DUNGEON_HEART_ROOM_ID)
            {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.push((index as u32, nearest as i32));
            }
        }
        rooms.sort_by_key(|&(_, distance)| distance);
        for (room_index, _) in rooms {
            let room = &self.rooms[room_index as usize];
            let tiles: Vec<Point> = room
                .coordinates
                .iter()
                .copied()
                .filter(|&tile| room_accessible(self, kwd, None, tile, room_index))
                .collect();
            if tiles.is_empty() {
                continue;
            }
            let target = tiles[rng.next_int(tiles.len() as u32) as usize];
            if pathfinder.is_reachable(start, target) {
                let creature = &mut self.creatures[id.0];
                creature.clear_tasks();
                creature.collect_work = Some(CollectWork {
                    room_index,
                    tile: target,
                });
                return true;
            }
        }
        false
    }

    /// `WORK.update` для `CollectWinnings`: у цели один раз платим,
    /// сколько есть, и уходим (недоплату доберёт позже, пока не истёк срок).
    pub(super) fn collect_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(work) = self.creatures[id.0].collect_work else {
            return;
        };
        let valid_room = self.rooms.get(work.room_index as usize).is_some_and(|room| {
            room.owner_id == self.creatures[id.0].owner_id
                && !room.destroyed
                && (room.room_id == TREASURY_ROOM_ID || room.room_id == DUNGEON_HEART_ROOM_ID)
        });
        if !valid_room || self.creatures[id.0].casino_big_winner.is_none() {
            self.creatures[id.0].collect_work = None;
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        let at_target = creature.is_at_work_target(center(work.tile), center(work.tile));
        if at_target {
            let owner = creature.owner_id;
            let Some(winner) = creature.casino_big_winner else {
                return;
            };
            let winnings = winner.winnings;
            let paid = winnings - self.substract_gold(winnings, owner);
            let creature = &mut self.creatures[id.0];
            let kept = paid.min(creature.max_gold - creature.gold).max(0);
            creature.gold += kept;
            if paid >= winnings {
                creature.casino_big_winner = None;
            } else if let Some(winner) = creature.casino_big_winner.as_mut() {
                winner.winnings -= paid;
            }
            creature.collect_work = None;
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        } else if creature.navigation().is_none() {
            self.navigate_creature_to_work(kwd, id, center(work.tile), None, Some(work.tile), time);
        }
    }

    /// `CELEBRATING.update`: через 10 секунд — собирать выигрыш.
    pub(super) fn celebrating_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let creature = &self.creatures[id.0];
        if time - creature.state_started_at < BIG_WINNER_CELEBRATION_SECONDS {
            return;
        }
        if self.try_collect_winnings(kwd, id, time, rng) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
        } else {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
    }

    /// Шлепок по крупному победителю (`SlapSystem.slapBigWinner`):
    /// четверть выигрыша кучей на пол, собственный гнев +other/4,
    /// повторный шлепок злит всех существ хранителя. Здоровье куч
    /// берётся из кэша каталога (вызов — из действия игрока без KWD).
    pub(super) fn slap_big_winner(&mut self, id: WorldCreatureId) {
        let Some(winner) = self.creatures[id.0].casino_big_winner else {
            return;
        };
        let owner = self.creatures[id.0].owner_id;
        let dropped = (winner.winnings / 4).min(self.creatures[id.0].gold);
        if dropped > 0 {
            self.creatures[id.0].gold -= dropped;
            let piles = if dropped < 1000 { 1 } else if dropped < 3000 { 2 } else { 3 };
            let tile = position_tile(self.creatures[id.0].pose.position).unwrap_or((0, 0));
            let each = dropped / piles;
            for _ in 0..piles {
                let dx = self.fast_math.next_float() - 0.5;
                let dz = self.fast_math.next_float() - 0.5;
                self.push_object(super::WorldObject {
                    object_id: super::OBJECT_GOLD_ID,
                    owner_id: super::NEUTRAL_PLAYER_ID,
                    position: [f32::from(tile.0) + dx, super::FLOOR_HEIGHT, f32::from(tile.1) + dz],
                    rotation: 0.0,
                    additional_mesh: None,
                    library_item: None,
                    loose_gold: Some(each),
                    health: self.hand_catalog.gold_health,
                    damage: 0,
                    regeneration: self.hand_catalog.gold_regeneration,
                    regeneration_time: None,
                    decay: None,
                });
            }
        }
        if let Some(mood) = self.creatures[id.0].mood.as_mut() {
            let bonus = mood.get(REASON_OTHER) / 4;
            mood.add(REASON_OTHER, bonus);
        }
        if winner.slap_count > 0 {
            for (index, creature) in self.creatures.iter_mut().enumerate() {
                if index != id.0 && !creature.removed && creature.owner_id == owner {
                    if let Some(mood) = creature.mood.as_mut() {
                        mood.add(REASON_OTHER, 5000);
                    }
                }
            }
        }
        if let Some(winner) = self.creatures[id.0].casino_big_winner.as_mut() {
            winner.slap_count += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::creatures::CreatureAttributes;
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscVariable, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;

    fn fixture() -> (KwdFile, World, WorldCreatureId) {
        let misc = |kind: MiscType, value: f32| {
            let id = kind.value();
            (id, MiscVariable { variable_id: id, value, unknown1: 0, unknown2: 0 })
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&y) {
                                15
                            } else if (8..=9).contains(&x) && (6..=7).contains(&y) {
                                9
                            } else {
                                1
                            },
                            player_id: OWNER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (9, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (15, terrain_flag::ROOM | terrain_flag::OWNABLE),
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
                [
                    Room {
                        room_id: 15,
                        terrain_id: 15,
                        flags: room_flag::SPECIAL_TILES,
                        objects: [32, 0, 0, 0, 0, 0, 0, 0],
                        ..Room::default()
                    },
                    Room { room_id: 9, terrain_id: 9, ..Room::default() },
                ]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [(
                    2,
                    Creature {
                        creature_id: 2,
                        lair_object_id: 21,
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
            ),
            vars: Variables {
                variables: [
                    misc(MiscType::GamblingModifyCreatureMoneySmilesPerSecond, 1.0),
                    misc(MiscType::GamblingModifyCreatureMoneyMoneyPerSecond, -8.0),
                    misc(MiscType::GamblingModifyCreatureAngerSmilesPerSecond, -2000.0),
                    misc(MiscType::GamblingModifyCreatureAngerMoneyPerSecond, 100.0),
                    misc(MiscType::GamblingCreatureJackpotChanceSmilesPerSecond, 5000.0),
                    misc(MiscType::GamblingCreatureJackpotChanceMoneyPerSecond, 20000.0),
                    misc(MiscType::GamblingJackpotBasicAmount, 1000.0),
                    misc(MiscType::GamblingJackpotPayTimeLimit, 240.0),
                    misc(
                        MiscType::GamblingJackpotPayTimeLimitMissedAngerPercentageModifier,
                        100.0,
                    ),
                    misc(MiscType::MaxGoldPileOutsideTreasury, 5000.0),
                ]
                .into_iter()
                .collect(),
                ..Variables::default()
            },
            things: Some(vec![
                Thing::KeeperCreature(KeeperCreature {
                    player_id: OWNER,
                    base: CreatureThing {
                        creature_id: 2,
                        pos_x: 6,
                        pos_y: 5,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
                Thing::KeeperCreature(KeeperCreature {
                    player_id: OWNER,
                    base: CreatureThing {
                        creature_id: 2,
                        pos_x: 7,
                        pos_y: 5,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
            ]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER]).expect("world");
        world.creatures[0].gold = 1000;
        world.creatures[0].max_gold = 100000;
        world.creatures[0].mood = Some(super::super::CreatureMood::default());
        world.creatures[1].mood = Some(super::super::CreatureMood::default());
        world.creatures[1].mood.as_mut().expect("mood").add(REASON_OTHER, 1000);
        let casino = world
            .rooms
            .iter()
            .position(|room| room.room_id == CASINO_ROOM_ID)
            .expect("casino") as u32;
        world.set_casino_pay_out(casino, PayOut::Money);
        (kwd, world, WorldCreatureId(0))
    }

    #[test]
    fn gambling_money_mode_and_casino_share() {
        let (kwd, mut world, id) = fixture();
        let mut rng = JavaRandom::new(5);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let task = world.creatures[id.0].gamble_work.expect("gamble assigned");
        assert_eq!(task.furniture_tile, (2, 2));
        world.creatures[id.0].pose.position = task.position;
        world.creatures[id.0].stop_navigation();
        world.tick_researcher(&kwd, id, 0.5, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[id.0].gold, 1000);
        // Секунды 1..4: -8 золота в секунду, на 4-й — куча доли.
        for t in [1.5, 2.5, 3.5, 4.5] {
            world.tick_researcher(&kwd, id, t, 1.0 / 30.0, &mut rng);
        }
        assert_eq!(world.creatures[id.0].gold, 1000 - 32);
        let mood = world.creatures[id.0].mood.expect("mood");
        assert_eq!(mood.get(REASON_OTHER), 400);
        assert!(world.objects().any(|(_, object)| object.loose_gold == Some(32)));
    }

    #[test]
    fn jackpot_celebrates_collects_and_missed_angers() {
        let (kwd, mut world, id) = fixture();
        let other = WorldCreatureId(1);
        let settings = gamble_settings(&kwd);
        world.creatures[id.0].pay = 10;
        assert!(world.hit_jackpot(&kwd, id, OWNER, &settings));
        // Второй джекпот тому же хранителю не даётся.
        assert!(!world.hit_jackpot(&kwd, other, OWNER, &settings));
        let winner = world.creatures[id.0].casino_big_winner.expect("winner");
        assert_eq!(winner.winnings, 1000);
        // Объявление: празднование.
        world.tick_casino(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Celebrating));
        // Просрочка: гнев остальных существ хранителя удваивается (100%).
        world.creatures[id.0].casino_big_winner.as_mut().expect("winner").time_left = 0.01;
        world.tick_casino(&kwd, 0.1);
        assert!(world.creatures[id.0].casino_big_winner.is_none());
        let mood = world.creatures[other.0].mood.expect("mood");
        assert_eq!(mood.get(REASON_OTHER), 2000);
    }

    #[test]
    fn collect_winnings_pays_from_treasury() {
        let (kwd, mut world, id) = fixture();
        let settings = gamble_settings(&kwd);
        assert!(world.hit_jackpot(&kwd, id, OWNER, &settings));
        // Золото хранителя в Сокровищнице.
        let treasury_tile = (8u16, 6u16);
        world.add_gold(&kwd, OWNER, Some(treasury_tile), 5000);
        let mut rng = JavaRandom::new(5);
        // Празднование истекло: существо идёт собирать выигрыш.
        world.creatures[id.0].ai_state = Some(AiState::Celebrating);
        world.creatures[id.0].state_started_at = 0.0;
        world.celebrating_update(&kwd, id, &kwd.creatures.as_ref().expect("defs")[&2], 11.0, &mut rng);
        assert!(world.creatures[id.0].collect_work.is_some());
        let work = world.creatures[id.0].collect_work.expect("collect");
        world.creatures[id.0].pose.position = center(work.tile);
        world.creatures[id.0].stop_navigation();
        let before = world.creatures[id.0].gold;
        world.collect_work_update(&kwd, id, &kwd.creatures.as_ref().expect("defs")[&2], 11.1, &mut rng);
        assert_eq!(world.creatures[id.0].gold, before + 1000);
        assert!(world.creatures[id.0].casino_big_winner.is_none());
    }
}

/// Состояние Казино (`Casino` на комнате).
#[derive(Debug, Clone, Copy)]
pub(super) struct CasinoRoom {
    pub(super) pay_out: PayOut,
}

impl Default for CasinoRoom {
    fn default() -> Self {
        Self { pay_out: PayOut::Smiles }
    }
}
