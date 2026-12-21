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
//! Дискотека: крупный победитель празднует, его Казино уходит в
//! дискотеку на 90 с (или до пустой комнаты): остальные существа
//! хранителя танцуют (`DANCING`, анимация `DANCE`), каждые 12 с —
//! фейерверк над случайным тайлом. Колёса рулетки крутятся 21 такт
//! (`SpinSystem`; визуальное состояние вращения в рендере не задано,
//! recorded только время конца вращения).
//!
//! Не перенесено: анимации азартной игры с циклами
//! (`getGambleAnimation` в `CreatureViewSystem`).

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::keeper::KEEPER1_ID;
use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{offset, room_accessible, JavaRandom, PathFinder, Point};

use super::events::{GameEvent, GameEventType};
use super::mood::{REASON_GENERAL, REASON_NO_WORK, REASON_OTHER};
use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId, WorldObjectId};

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
/// `CasinoController.ROULETTE_WHEEL_OBJECT_ID`.
const ROULETTE_WHEEL_OBJECT_ID: u8 = 30;
/// `CasinoController.OBJECT_PAY_OUT_ADJUSTER_ID`.
pub(super) const PAY_OUT_ADJUSTER_OBJECT_ID: u8 = 95;
/// `CasinoController.ROULETTE_WHEEL_OFFSET` (2000/4096 тайла).
const ROULETTE_WHEEL_OFFSET: f32 = 2000.0 / 4096.0;
/// `CasinoSystem.DISCO_DURATION_SECONDS`.
const DISCO_DURATION_SECONDS: f64 = 90.0;
/// `CasinoSystem.FIREWORKS_INTERVAL_SECONDS`.
const FIREWORKS_INTERVAL_SECONDS: f64 = 12.0;
/// `SpinSystem.SPIN_TICKS`.
const SPIN_TICKS: f64 = 21.0;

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
    pub(super) elapsed: f32,
    pub(super) seconds_gambled: i32,
    pub(super) last_time: f64,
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

    /// Установка режима выплат (`CasinoController.setPayOut` +
    /// `showPayOut`): индикатор переключателя показывает первый
    /// аддишнл-ресурс в улыбках и второй в деньгах всегда, а не
    /// только по клику (меши 0/1 — та же семантика, что у клика).
    pub fn set_casino_pay_out(&mut self, room_index: u32, pay_out: PayOut) {
        self.casinos.entry(room_index).or_default().pay_out = pay_out;
        let mesh = match pay_out {
            PayOut::Smiles => 0,
            PayOut::Money => 1,
        };
        let adjusters: Vec<WorldObjectId> = self
            .objects()
            .filter(|(_, object)| object.object_id == PAY_OUT_ADJUSTER_OBJECT_ID)
            .filter(|(_, object)| {
                position_tile([object.position[0], object.position[2]])
                    .and_then(|(x, y)| self.tile(x, y))
                    .and_then(|tile| tile.room_id)
                    == Some(room_index)
            })
            .map(|(id, _)| id)
            .collect();
        for id in adjusters {
            if let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) {
                object.additional_mesh = Some(mesh);
            }
        }
    }

    fn valid_casino_room(&self, room: u32, owner: u8) -> bool {
        self.rooms.get(room as usize).is_some_and(|r| {
            r.room_id == CASINO_ROOM_ID && r.owner_id == owner && !r.destroyed
        })
    }

    /// `Gamble.isValid`: может покрыть ставку, не крупный победитель,
    /// комната цела и не в дискотеке (`CasinoDisco` на комнате).
    fn gamble_task_valid(&self, kwd: &KwdFile, id: WorldCreatureId, task: &GambleWork) -> bool {
        let creature = &self.creatures[id.0];
        let settings = gamble_settings(kwd);
        creature.gold > settings.money_gold.abs()
            && creature.casino_big_winner.is_none()
            && !self.casino_discos.contains_key(&task.room_index)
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
            if room.room_id != CASINO_ROOM_ID
                || room.owner_id != owner
                || room.destroyed
                || self.casino_discos.contains_key(&(index as u32))
            {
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

    pub(super) fn drink_available(
        &mut self, kwd: &KwdFile, id: WorldCreatureId, rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if creature.worker || i16::from(creature.owner_id) < KEEPER1_ID
            || creature.casino_big_winner.is_some()
            || creature.gold <= gamble_settings(kwd).money_gold.abs()
        {
            return false;
        }
        let owner = creature.owner_id;
        let Some((room, _)) = self.closest_casino_spot(kwd, id, rng) else {
            if self.room_type_count(owner, 15) == 0 {
                self.publish_room_wanted(owner, super::keeper_ai::WANTED_GAMBLER);
            }
            return false;
        };
        !self.casino_discos.contains_key(&room)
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
            if self.room_type_count(creature.owner_id, 15) == 0 {
                let owner = creature.owner_id;
                self.publish_room_wanted(owner, super::keeper_ai::WANTED_GAMBLER);
            }
            return false;
        };
        if self.casino_discos.contains_key(&room_index) {
            return false;
        }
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
            if self.casino_discos.contains_key(&room_index) {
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
            // Одно из колёс рулетки на тайле мебели крутится.
            if let Some(task) = self.creatures[id.0].gamble_work {
                self.spin_roulette_wheel(task.furniture_tile, rng);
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

    /// `ObjectsController.addLooseGold`: новые кучи не больше
    /// `MAX_GOLD_PILE_OUTSIDE_TREASURY` (потолок кучи из `Gamble`)
    /// через общий спавн `add_loose_gold_pile_new` (`world.rs`).
    pub(super) fn add_loose_gold_pile(
        &mut self,
        kwd: &KwdFile,
        tile: (i32, i32),
        amount: i32,
        _rng: &mut JavaRandom,
    ) {
        let cap = gamble_settings(kwd).max_gold_pile;
        let tile = (
            u16::try_from(tile.0).unwrap_or(0),
            u16::try_from(tile.1).unwrap_or(0),
        );
        self.add_loose_gold_pile_new(tile, amount, cap);
    }

    /// `CheatController.hitJackpot`: only an already-started Gamble task
    /// owned by the requesting keeper can win. Use the ordinary winner path.
    pub(crate) fn force_casino_jackpot(&mut self, kwd: &KwdFile, owner: u8) -> bool {
        let gambler = self.creatures().find_map(|(id, creature)| {
            (creature.owner_id == owner && creature.gamble_work.is_some_and(|task| task.started))
                .then_some(id)
        });
        gambler.is_some_and(|id| self.hit_jackpot(kwd, id, owner, &gamble_settings(kwd)))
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

    /// Порт `CasinoSystem.processTick`: объявление победителя и
    /// дискотека, отсчёт времени на получение, гнев за просрочку.
    pub(super) fn tick_casino(&mut self, kwd: &KwdFile, tpf: f32, rng: &mut JavaRandom) {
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
            // собирать выигрыш. Вход — сменой состояния, как
            // `CasinoSystem.startDisco` в Java (`changeState`): выход
            // прежнего состояния (`WORK.exit` и т.п.) обязан отработать.
            // Время входа запишет `recorded_state` в конце такта ИИ,
            // как у всех переходов через `change_state`.
            let creature_id = self.creatures[id.0].creature_id;
            if let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature_id)) {
                let time = self.game_time;
                self.change_state(kwd, id, def, AiState::Celebrating, time, rng);
            }
            self.start_disco(kwd, id, owner, position, rng);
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

        // Дискотеки: конец по времени/пустоте, фейерверки раз в 12 с.
        let now = self.game_time;
        let disco_rooms: Vec<u32> = self.casino_discos.keys().copied().collect();
        for room_index in disco_rooms {
            let Some(&start) = self.casino_discos.get(&room_index) else {
                continue;
            };
            let disco_time = now - start;
            let has_creatures = self.creatures.iter().any(|creature| {
                !creature.removed
                    && position_tile(creature.pose.position).is_some_and(|tile| {
                        self.tile(tile.0, tile.1).and_then(|t| t.room_id) == Some(room_index)
                    })
            });
            if disco_time > DISCO_DURATION_SECONDS || !has_creatures {
                self.casino_discos.remove(&room_index);
                let (room_id, centre) = self
                    .rooms
                    .get(room_index as usize)
                    .map(|room| (room.room_id, room.center()))
                    .unwrap_or((CASINO_ROOM_ID, None));
                self.emit_game_event(
                    GameEvent::new(GameEventType::CasinoDiscoEnd)
                        .about_room(room_index, room_id, centre.map(|(x, y)| (x.max(0) as u16, y.max(0) as u16))),
                );
            } else if (disco_time / FIREWORKS_INTERVAL_SECONDS) as i64
                > ((disco_time - f64::from(tpf)) / FIREWORKS_INTERVAL_SECONDS) as i64
            {
                // `fireworks`: случайный тайл Казино.
                if let Some(room) = self.rooms.get(room_index as usize) {
                    if !room.coordinates.is_empty() {
                        let tile =
                            room.coordinates[rng.next_int(room.coordinates.len() as u32) as usize];
                        let mut event = GameEvent::new(GameEventType::CasinoFireworks)
                            .at_position([f32::from(tile.0), 0.0, f32::from(tile.1)]);
                        event.tile = Some(tile);
                        self.emit_game_event(event);
                    }
                }
            }
        }
    }

    /// `CasinoSystem.startDisco` (без самого события джекпота):
    /// дискотека комнаты победителя и танцующие сограждане.
    fn start_disco(
        &mut self,
        kwd: &KwdFile,
        winner: WorldCreatureId,
        owner: u8,
        position: [f32; 2],
        rng: &mut JavaRandom,
    ) {
        let Some(tile) = position_tile(position) else { return };
        let Some(room_index) = self.tile(tile.0, tile.1).and_then(|t| t.room_id) else {
            return;
        };
        let Some(room) = self.rooms.get(room_index as usize) else {
            return;
        };
        if room.room_id != CASINO_ROOM_ID || self.casino_discos.contains_key(&room_index) {
            return;
        }
        let centre = room.center();
        self.casino_discos.insert(room_index, self.game_time);
        self.emit_game_event(
            GameEvent::new(GameEventType::CasinoDiscoStart).about_room(
                room_index,
                room.room_id,
                centre.map(|(x, y)| (x.max(0) as u16, y.max(0) as u16)),
            ),
        );
        // Остальные существа хранителя в Казино начинают танцевать.
        let dancers: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(index, creature)| {
                *index != winner.0
                    && !creature.removed
                    && creature.owner_id == owner
                    && creature.condition == super::CreatureCondition::Mobile
                    && position_tile(creature.pose.position).is_some_and(|tile| {
                        self.tile(tile.0, tile.1).and_then(|t| t.room_id) == Some(room_index)
                    })
            })
            .map(|(index, _)| WorldCreatureId(index))
            .collect();
        for dancer in dancers {
            if self.go_to_disco(kwd, dancer, rng) {
                // Как `startDisco` в Java: танец сменой состояния
                // (выход прежнего состояния снимает задачу).
                let creature_id = self.creatures[dancer.0].creature_id;
                if let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature_id)) {
                    let time = self.game_time;
                    self.change_state(kwd, dancer, def, AiState::Dancing, time, rng);
                }
            }
        }
    }

    /// `CreatureController.isAtDisco`: комната существа — дискотека
    /// его же хранителя.
    fn is_at_disco(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let Some(tile) = position_tile(creature.pose.position) else {
            return false;
        };
        let Some(room_index) = self.tile(tile.0, tile.1).and_then(|t| t.room_id) else {
            return false;
        };
        self.casino_discos.contains_key(&room_index)
            && self
                .rooms
                .get(room_index as usize)
                .is_some_and(|room| room.owner_id == creature.owner_id)
    }

    /// `CreatureController.goToDisco`: рабочий/нейтральный/без анимации
    /// танца — нельзя; уже на дискотеке — танцевать на месте; иначе
    /// случайный доступный тайл первого своего диско-Казино (только оно
    /// и пробуется, `:3233-3240`).
    pub(super) fn go_to_disco(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if creature.worker || i16::from(creature.owner_id) < KEEPER1_ID {
            return false;
        }
        let has_dance = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
            .is_some_and(|def| {
                def.animation(ok_assets::kwd::creatures::animation_type::DANCE).is_some()
            });
        if !has_dance {
            return false;
        }
        if self.is_at_disco(id) {
            return true;
        }
        let owner = creature.owner_id;
        // Как в Java (`CreatureController.goToDisco`): пробуется только
        // первая дискотека владельца — недостижимость в ней означает
        // отказ, следующая комната не пробуется.
        let room_index = self
            .casino_discos
            .keys()
            .copied().find(|&room_index| {
                self.rooms
                    .get(room_index as usize)
                    .is_some_and(|room| room.owner_id == owner && !room.destroyed)
            });
        let Some(room_index) = room_index else {
            return false;
        };
        let tiles: Vec<Point> = self.rooms[room_index as usize]
            .coordinates
            .iter()
            .copied()
            .filter(|&tile| room_accessible(self, kwd, None, tile, room_index))
            .collect();
        if tiles.is_empty() {
            return false;
        }
        let destination = tiles[rng.next_int(tiles.len() as u32) as usize];
        let order = self.navigate_creature_to_work(
            kwd,
            id,
            center(destination),
            None,
            Some(destination),
            self.game_time,
        );
        // Успех — созданный приказ (`!createNavigation` в Java: путь
        // найден, в том числе приказ ломать дверь); ожидание повтора,
        // недоступность и неуказанность — отказ, но только для этой
        // первой комнаты: следующая дискотека не пробуется.
        matches!(
            order,
            super::CreatureOrder::Moving | super::CreatureOrder::AttackDoor(_)
        )
    }

    /// `DANCING.update`: сначала бой/бегство, затем танцевать, пока
    /// дискотека не закончилась.
    pub(super) fn dancing_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        let stopped = self.creatures[id.0].navigation().is_none();
        if stopped && !self.is_at_disco(id) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
    }

    /// `Gamble.spinRouletteWheel`: одно из колёс рулетки на тайле
    /// мебели начинает крутиться (`SpinSystem` остановит через 21 такт).
    fn spin_roulette_wheel(&mut self, furniture_tile: Point, rng: &mut JavaRandom) {
        let wheels: Vec<WorldObjectId> = self
            .objects()
            .filter(|(_, object)| {
                object.object_id == ROULETTE_WHEEL_OBJECT_ID
                    && object.position[0].round() as i32 == i32::from(furniture_tile.0)
                    && object.position[2].round() as i32 == i32::from(furniture_tile.1)
            })
            .map(|(id, _)| id)
            .collect();
        if wheels.is_empty() {
            return;
        }
        let wheel = wheels[rng.next_int(wheels.len() as u32) as usize];
        let end = self.game_time + SPIN_TICKS / f64::from(self.logic_ticks_per_second().max(1));
        self.spinning.insert(wheel, end);
    }

    /// Порт `SpinSystem.processTick`: истёкшее вращение снимается.
    pub(super) fn tick_spin(&mut self) {
        let now = self.game_time;
        self.spinning.retain(|_, end| *end > now);
    }

    /// Постройка Казино (`CasinoController.constructObjects`):
    /// переключатель выплат вместо первой мебели без мебели над ней
    /// и колёса у каждой рулетки. Вызывается после общей мебели комнат.
    pub(super) fn construct_casino_objects(&mut self, kwd: &KwdFile) {
        let casino_rooms: Vec<u32> = self
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, room)| room.room_id == CASINO_ROOM_ID && !room.destroyed)
            .map(|(index, _)| index as u32)
            .collect();
        for room_index in casino_rooms {
            self.construct_casino_room(kwd, room_index);
        }
    }

    /// Объекты одного Казино (также для свежепостроенных комнат ИИ).
    pub(super) fn construct_casino_room(&mut self, kwd: &KwdFile, room_index: u32) {
        {
            let Some(room) = self.rooms.get(room_index as usize).cloned() else {
                return;
            };
            let Some(def) = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&room.terrain_id))
                .cloned()
            else {
                return;
            };
            let floor_ids: Vec<u8> =
                def.objects[0..3].iter().copied().filter(|&id| id != 0).collect();
            // Мебель пола комнаты по тайлам.
            let mut furniture: Vec<(Point, WorldObjectId, u8)> = Vec::new();
            for (object_id, object) in self.objects() {
                if !floor_ids.contains(&object.object_id) {
                    continue;
                }
                let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                    continue;
                };
                if self.tile(tile.0, tile.1).and_then(|t| t.room_id) == Some(room_index) {
                    furniture.push((tile, object_id, object.object_id));
                }
            }
            let furniture_tiles: std::collections::HashSet<Point> =
                furniture.iter().map(|(tile, _, _)| *tile).collect();
            // Preserve the primary casino controller's existing payout mode.
            let payout_mesh = match self.casino_pay_out(room_index) {
                PayOut::Smiles => 0,
                PayOut::Money => 1,
            };
            // Переключатель выплат.
            for &point in &room.coordinates {
                let Some((_, object, _)) = furniture.iter().find(|(tile, _, _)| *tile == point)
                else {
                    continue;
                };
                let above = [(point.0.wrapping_sub(1), point.1.wrapping_sub(1)), (point.0, point.1.wrapping_sub(1)), (point.0 + 1, point.1.wrapping_sub(1))];
                if above.iter().any(|tile| furniture_tiles.contains(tile)) {
                    continue;
                }
                let object = *object;
                if object.0 < self.objects.len() {
                    self.objects[object.0] = None;
                }
                self.push_object(super::WorldObject {
                    object_id: PAY_OUT_ADJUSTER_OBJECT_ID,
                    owner_id: room.owner_id,
                    position: [
                        f32::from(point.0),
                        super::object_position_y(PAY_OUT_ADJUSTER_OBJECT_ID),
                        f32::from(point.1),
                    ],
                    rotation: 0.0,
                    additional_mesh: Some(payout_mesh),
                    library_item: None,
                    loose_gold: None,
                    loose_gold_max: None,
                    health: super::object_health(kwd, PAY_OUT_ADJUSTER_OBJECT_ID),
                    damage: 0,
                    regeneration: super::object_regeneration(kwd, PAY_OUT_ADJUSTER_OBJECT_ID),
                    regeneration_time: None,
                    decay: None,
                });
                break;
            }
            // Колёса рулетки у каждой рулетки.
            let tables: Vec<[f32; 3]> = furniture
                .iter()
                .filter(|(_, _, object_id)| *object_id == ROULETTE_TABLE_OBJECT_ID)
                .filter_map(|(_, object, _)| self.object(*object).map(|o| o.position))
                .collect();
            for position in tables {
                for dz in [ROULETTE_WHEEL_OFFSET, -ROULETTE_WHEEL_OFFSET] {
                    self.push_object(super::WorldObject {
                        object_id: ROULETTE_WHEEL_OBJECT_ID,
                        owner_id: super::NEUTRAL_PLAYER_ID,
                        position: [position[0], position[1], position[2] + dz],
                        rotation: 0.0,
                        additional_mesh: None,
                        library_item: None,
                        loose_gold: None,
                        loose_gold_max: None,
                        health: super::object_health(kwd, ROULETTE_WHEEL_OBJECT_ID),
                        damage: 0,
                        regeneration: super::object_regeneration(kwd, ROULETTE_WHEEL_OBJECT_ID),
                        regeneration_time: None,
                        decay: None,
                    });
                }
            }
        }
    }

    /// Снятие Казино (`CasinoController.remove`): переключатель и
    /// колёса исчезают вместе с комнатой; состояние и дискотека тоже.
    pub(super) fn remove_casino_objects(&mut self, room_index: u32) {
        self.casinos.remove(&room_index);
        self.casino_discos.remove(&room_index);
        self.remove_casino_furniture(room_index);
    }

    /// Construct replaces the furniture without removing the casino controller.
    pub(super) fn remove_casino_furniture(&mut self, room_index: u32) {
        let targets: Vec<WorldObjectId> = self
            .objects()
            .filter(|(_, object)| {
                (object.object_id == PAY_OUT_ADJUSTER_OBJECT_ID
                    || object.object_id == ROULETTE_WHEEL_OBJECT_ID)
                    && position_tile([object.position[0], object.position[2]])
                        .is_some_and(|tile| {
                            self.tile(tile.0, tile.1).and_then(|t| t.room_id)
                                == Some(room_index)
                        })
            })
            .map(|(id, _)| id)
            .collect();
        for object in targets {
            if object.0 < self.objects.len() {
                self.objects[object.0] = None;
            }
            self.spinning.remove(&object);
        }
    }

    /// Порт `CasinoController.switchFurniture`: клик по переключателю
    /// меняет режим выплат (индикатор — `additional_mesh` 0/1).
    /// Вызывается из `take_hand_object_at_for_player`
    /// (`GameWorldController.switchRoomFurniture`); владельца комнаты
    /// там же проверяет вызывающий, здесь — тип и целостность комнаты.
    pub fn switch_casino_pay_out(&mut self, object: WorldObjectId) -> bool {
        let Some(object_data) = self.object(object) else { return false };
        if object_data.object_id != PAY_OUT_ADJUSTER_OBJECT_ID {
            return false;
        }
        let position = object_data.position;
        let Some(tile) = position_tile([position[0], position[2]]) else {
            return false;
        };
        let Some(room_index) = self.tile(tile.0, tile.1).and_then(|t| t.room_id) else {
            return false;
        };
        let Some(room) = self.rooms.get(room_index as usize) else {
            return false;
        };
        if room.room_id != CASINO_ROOM_ID || room.destroyed {
            return false;
        }
        let next = match self.casino_pay_out(room_index) {
            PayOut::Smiles => PayOut::Money,
            PayOut::Money => PayOut::Smiles,
        };
        self.set_casino_pay_out(room_index, next);
        if let Some(object) = self.objects.get_mut(object.0).and_then(Option::as_mut) {
            object.additional_mesh = Some(match next {
                PayOut::Smiles => 0,
                PayOut::Money => 1,
            });
        }
        true
    }

    /// `CreatureController.collectWinnings` (без награды за Шлепок):
    /// есть ли крупный победитель и задача сбора.
    pub(super) fn try_collect_winnings(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        _time: f64,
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
        // `isStateTimeExceeded`: выход строго после 10 секунд (`<`).
        if time - creature.state_started_at <= BIG_WINNER_CELEBRATION_SECONDS {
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
                    loose_gold_max: None,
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
    use ok_assets::kwd::catalog::{room_flag, Room, TileConstruction};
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
                            terrain_id: if (1..=4).contains(&x) && (1..=4).contains(&y) {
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
                    Room {
                        room_id: 9,
                        name: "Treasury".to_string(),
                        terrain_id: 9,
                        tile_construction: TileConstruction::Normal,
                        ..Room::default()
                    },
                ]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [(
                    2,
                    {
                        let mut def = Creature {
                            creature_id: 2,
                            lair_object_id: 21,
                            attributes: CreatureAttributes {
                                width: 0.75,
                                hp: 100,
                                speed: 2.0,
                                ..CreatureAttributes::default()
                            },
                            ..Creature::default()
                        };
                        def.animations.insert(
                            ok_assets::kwd::creatures::animation_type::DANCE,
                            Some(ok_assets::kwd::art::ArtResource {
                                name: "dance".to_string(),
                                flags: 0,
                                type_raw: 6,
                                r#type: Some(ok_assets::kwd::art::ArtResourceType::AnimatingMesh),
                                sometimes_one: 0,
                                start_af: None,
                                end_af: None,
                                unknown_n: None,
                                data: ok_assets::kwd::art::ArtResourceData::AnimatingMesh {
                                    frames: 10,
                                    fps: 10,
                                    start_dist: 0,
                                    end_dist: 0,
                                },
                            }),
                        );
                        def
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
                    misc(MiscType::MaxGoldPerTreasuryTile, 1000.0),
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
        // Первая мебель (2,2) заменена переключателем выплат Казино.
        assert_eq!(task.furniture_tile, (3, 3));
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
    fn console_unlock_commands_apply_the_same_research_state_as_cheat_phrases() {
        use crate::cheat_console::{execute_cheat, execute_console, CheatOutcome, CheatType, ConsoleCommand};
        use crate::researchable::ResearchableType;
        use ok_assets::kwd::catalog2::{Door, KeeperSpell, Trap};
        use ok_assets::kwd::variables::{Availability, AvailabilityType, AvailabilityValue};

        let (mut kwd, _, _) = fixture();
        // The map fixture only needs the terrain lookup, while the cheat enumerates
        // the canonical room catalog. Fill both as the KWD loader would.
        let rooms_by_terrain = kwd.rooms_by_terrain_id.as_mut().expect("room terrain lookup");
        rooms_by_terrain.get_mut(&CASINO_ROOM_ID).expect("casino").flags |= room_flag::BUILDABLE;
        kwd.rooms = Some(rooms_by_terrain.values().map(|room| (room.room_id, room.clone())).collect());
        kwd.doors = Some([(1, Door { door_id: 1, ..Door::default() })].into_iter().collect());
        kwd.traps = Some([(2, Trap { trap_id: 2, ..Trap::default() })].into_iter().collect());
        kwd.keeper_spells = Some([(3, KeeperSpell { keeper_spell_id: 3, ..KeeperSpell::default() })]
            .into_iter().collect());
        kwd.vars.availabilities.push(Availability {
            r#type: AvailabilityType::Room as u16,
            player_id: u16::from(OWNER),
            type_id: i32::from(CASINO_ROOM_ID),
            value: AvailabilityValue::UnavailableRoom as i32,
        });

        let mut world = World::new(&kwd, &[OWNER, OWNER + 1]).expect("console world");
        let mut phrase_world = World::new(&kwd, &[OWNER, OWNER + 1]).expect("phrase world");
        let room_index = world.tile(2, 2).unwrap().room_id.unwrap();
        let kinds = [
            (ResearchableType::Room, i16::from(CASINO_ROOM_ID)),
            (ResearchableType::Door, 1),
            (ResearchableType::Trap, 2),
            (ResearchableType::Spell, 3),
        ];
        let is_discovered = |world: &World, kind, id| {
            world.keeper(OWNER).unwrap().available_researchable(kind, id)
                .is_some_and(|entry| entry.is_discovered())
        };
        for world in [&mut world, &mut phrase_world] {
            assert!(is_discovered(world, kinds[0].0, kinds[0].1));
            world.transfer_room(&kwd, room_index, OWNER + 1);
            for (kind, id) in kinds {
                assert!(!is_discovered(world, kind, id));
            }
        }

        for (command, cheat) in [
            (ConsoleCommand::UnlockRooms, CheatType::UnlockRooms),
            (ConsoleCommand::UnlockSpells, CheatType::UnlockSpells),
            (ConsoleCommand::UnlockDoorsTraps, CheatType::UnlockDoorsTraps),
        ] {
            assert_eq!(execute_console(&mut world, &kwd, command), CheatOutcome::Executed(cheat));
            execute_cheat(&mut phrase_world, &kwd, cheat);
        }

        for world in [&mut world, &mut phrase_world] {
            // Explicit unlock must stay in effect after another capture/loss cycle.
            world.transfer_room(&kwd, room_index, OWNER);
            world.transfer_room(&kwd, room_index, OWNER + 1);
            for (kind, id) in kinds {
                assert!(is_discovered(world, kind, id), "{kind:?} {id}");
            }
            assert!(!is_discovered(world, ResearchableType::Room, i16::from(TREASURY_ROOM_ID)));
        }
    }

    #[test]
    fn debug_jackpot_uses_only_a_started_gamble_task_of_the_requesting_keeper() {
        use crate::cheat_console::{execute_console, CheatOutcome, CheatType, ConsoleCommand, ConsoleError};
        let (kwd, mut world, id) = fixture();
        assert_eq!(execute_console(&mut world, &kwd, ConsoleCommand::Jackpot),
            CheatOutcome::Error(ConsoleError::JackpotUnavailable));
        let mut rng = JavaRandom::new(5);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let task = world.creatures[id.0].gamble_work.expect("gamble assigned");
        assert!(!task.started);
        assert!(!world.force_casino_jackpot(&kwd, OWNER));
        world.creatures[id.0].pose.position = task.position;
        world.creatures[id.0].stop_navigation();
        world.tick_researcher(&kwd, id, 0.5, 1.0 / 30.0, &mut rng);
        assert!(!world.force_casino_jackpot(&kwd, OWNER + 1));
        assert_eq!(execute_console(&mut world, &kwd, ConsoleCommand::Jackpot),
            CheatOutcome::Executed(CheatType::Jackpot));
        assert_eq!(world.creatures[id.0].casino_big_winner.expect("winner").winnings, 1000);
        assert!(!world.force_casino_jackpot(&kwd, OWNER));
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
        let mut rng = JavaRandom::new(5);
        world.tick_casino(&kwd, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Celebrating));
        // Просрочка: гнев остальных существ хранителя удваивается (100%).
        world.creatures[id.0].casino_big_winner.as_mut().expect("winner").time_left = 0.01;
        world.tick_casino(&kwd, 0.1, &mut rng);
        assert!(world.creatures[id.0].casino_big_winner.is_none());
        let mood = world.creatures[other.0].mood.expect("mood");
        assert_eq!(mood.get(REASON_OTHER), 2000);
    }

    #[test]
    fn disco_starts_dancers_and_ends_when_empty() {
        let (kwd, mut world, id) = fixture();
        let other = WorldCreatureId(1);
        let settings = gamble_settings(&kwd);
        assert!(world.hit_jackpot(&kwd, id, OWNER, &settings));
        // Победитель и сосед — на тайлах Казино.
        world.creatures[id.0].pose.position = [2.0, 2.0];
        world.creatures[id.0].stop_navigation();
        world.creatures[other.0].pose.position = [1.0, 2.0];
        world.creatures[other.0].stop_navigation();
        let mut rng = JavaRandom::new(5);
        world.tick_casino(&kwd, 1.0 / 30.0, &mut rng);
        assert_eq!(world.casino_discos.len(), 1);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Celebrating));
        assert_eq!(world.creatures[other.0].ai_state, Some(AiState::Dancing));
        // Казино опустело — дискотека заканчивается.
        world.creatures[id.0].pose.position = [6.0, 5.0];
        world.creatures[other.0].pose.position = [7.0, 5.0];
        world.game_time = 1.0;
        world.tick_casino(&kwd, 1.0 / 30.0, &mut rng);
        assert!(world.casino_discos.is_empty());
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

    #[test]
    fn pay_out_adjuster_click_flips_mode_for_owner_only() {
        const ENEMY: u8 = 4;
        let (kwd, mut world, _) = fixture();
        let casino = world
            .rooms
            .iter()
            .position(|room| room.room_id == CASINO_ROOM_ID)
            .expect("casino") as u32;
        let (adjuster, tile) = world
            .objects()
            .find_map(|(id, object)| {
                let tile = position_tile([object.position[0], object.position[2]])?;
                (object.object_id == PAY_OUT_ADJUSTER_OBJECT_ID).then_some((id, tile))
            })
            .expect("pay-out adjuster");
        // Фикстура ставит Money.
        assert_eq!(world.casino_pay_out(casino), PayOut::Money);
        // L5: индикатор следует режиму сразу от `set_casino_pay_out`,
        // без клика (Money — второй аддишнл, меш 1).
        assert_eq!(
            world.object(adjuster).and_then(|object| object.additional_mesh),
            Some(1)
        );
        // Чужой клик режим не переключает.
        assert!(world.take_hand_object_at_for_player(&kwd, tile, ENEMY).is_none());
        assert_eq!(world.casino_pay_out(casino), PayOut::Money);
        // Свой клик: предмет не поднят, режим Money -> Smiles.
        assert!(world.take_hand_object_at_for_player(&kwd, tile, OWNER).is_none());
        assert!(world.object(adjuster).is_some());
        assert_eq!(world.casino_pay_out(casino), PayOut::Smiles);
        assert_eq!(world.object(adjuster).and_then(|object| object.additional_mesh), Some(0));
        // Второй клик обратно: Smiles -> Money.
        assert!(world.take_hand_object_at_for_player(&kwd, tile, OWNER).is_none());
        assert_eq!(world.casino_pay_out(casino), PayOut::Money);
        assert_eq!(world.object(adjuster).and_then(|object| object.additional_mesh), Some(1));
    }

    /// Дискотека останавливает азартные игры везде: задача
    /// невалидна, исполнение молчит, новая не назначается (H2).
    #[test]
    fn disco_blocks_gambling() {
        let (kwd, mut world, id) = fixture();
        let casino = world
            .rooms
            .iter()
            .position(|room| room.room_id == CASINO_ROOM_ID)
            .expect("casino") as u32;
        let mut rng = JavaRandom::new(5);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let task = world.creatures[id.0].gamble_work.expect("gamble assigned");
        assert!(world.gamble_task_valid(&kwd, id, &task));

        world.casino_discos.insert(casino, world.game_time);
        assert!(!world.gamble_task_valid(&kwd, id, &task), "дискотека: задача невалидна");
        world.creatures[id.0].gamble_work.as_mut().expect("task").elapsed = 10.0;
        let gold_before = world.creatures[id.0].gold;
        world.gamble_execute(&kwd, id, &mut rng);
        assert_eq!(world.creatures[id.0].gold, gold_before, "исполнения в дискотеке нет");
        assert_eq!(
            world.creatures[id.0].gamble_work.expect("task").seconds_gambled,
            0
        );

        let other = WorldCreatureId(1);
        world.creatures[other.0].gold = 1000;
        world.creatures[other.0].max_gold = 100000;
        let def = &kwd.creatures.as_ref().expect("defs")[&2];
        assert!(!world.go_gambling(&kwd, other, def, 0.0, &mut rng));
        assert!(world.creatures[other.0].gamble_work.is_none());
    }

    /// Доля казино режется кучами не больше
    /// `MAX_GOLD_PILE_OUTSIDE_TREASURY` (L6; в фикстуре потолок 5000).
    #[test]
    fn loose_gold_pile_splits_at_cap() {
        use std::collections::HashSet;
        let (kwd, mut world, _) = fixture();
        let before: HashSet<WorldObjectId> = world
            .objects()
            .filter(|(_, object)| object.loose_gold.is_some())
            .map(|(id, _)| id)
            .collect();
        let mut rng = JavaRandom::new(5);
        world.add_loose_gold_pile(&kwd, (2, 2), 12_000, &mut rng);
        let mut chunks: Vec<i32> = world
            .objects()
            .filter(|(id, object)| object.loose_gold.is_some() && !before.contains(id))
            .filter_map(|(_, object)| object.loose_gold)
            .collect();
        chunks.sort_unstable();
        assert_eq!(chunks, vec![2_000, 5_000, 5_000]);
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
