//! Жалованье существ: `PayDaySystem`, компонент `CreaturePay` и
//! `CreatureController.goToCollectPay` (OpenKeeper, GPL-3.0-or-later).
//!
//! Часы дня выплаты хранителя запускаются, когда у него впервые есть
//! существо, которое не рабочий. Первый день выплаты наступает через
//! `TIME_BEFORE_FIRST_PAY_DAY_SECONDS`, следующие — через
//! `PAY_DAY_FREQUENCY_SECONDS`. В день выплаты каждому существу хранителя,
//! включая рабочих, начисляется жалованье его уровня поверх долга, а счётчик
//! неудачных походов за деньгами обнуляется. Существо, которому должны,
//! идёт за деньгами не больше `MAX_COLLECTION_ATTEMPTS` раз впустую, между
//! попытками ждёт `DELAY_BEFORE_PAY_REEVALUATION_SECONDS`.
//!
//! За деньгами существо идёт в ближайшую сокровищницу своего хранителя, где
//! есть золото (`TaskManager.assignCollectPayTask`), к случайному доступному
//! тайлу, и задача `CollectPay` забирает долг из этой комнаты. Ошибки
//! оригинала перенесены: золото берётся не с тайла, к которому подошло
//! существо, а из куч комнаты в порядке корзин `HashMap`; если взято не всё,
//! попытка тратится только тогда, когда не взято ничего, а время следующей
//! попытки не сдвигается; хранитель теряет золото, только если его хватает
//! на весь взятый долг. Себе существо оставляет половину взятого, не больше
//! `maxGoldHeld`.
//!
//! После дней выплаты каждый такт `updateAnger` (`mood.rs`): существу,
//! которому должны, прибавляется `angerNoPay/4` гнева без жалованья (кроме
//! рабочих, Рогатого жнеца и существ под Призывом к оружию), без долга этот
//! гнев сброшен. Удалённые (`removed`) существа не получают жалованья, не
//! копят долг и не хранят `CreaturePay`: в Java сущность удаляется целиком,
//! вместе с компонентом (E19).
//!
//! Пропуск дня выплаты для пришедших позже `PAY_DAY_CUT_OFF_TIME_SECONDS`
//! до него перенесён (`skipPayDayIfTooLate`): новорождённое существо
//! получает `CreaturePay` с `skip_next_pay_day`, ближайшая выплата его
//! пропускает и флаг гаснет (`addWage`). Пленники и пытаемые жалованья не
//! получают (`isPaid`) и не входят в стоимость дня выплаты для HUD
//! (`getPayDayCost` → [`World::pay_day_cost`]). `payDayNow` тоже перенесён.
//!
//! Часы для HUD (`PayDayClock`) отдаёт [`World::pay_day_clock`]: остаток и
//! период в целых секундах, как `PayDaySystem.updatePayDayClocks`.

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::research_work::AiState;
use super::{World, WorldCreatureId};
use crate::keeper::KEEPER1_ID;
use crate::movement::{distance_squared, position_tile, PlanePoint};
use crate::navigation::{room_accessible, JavaRandom, PathFinder, Point};
use crate::player_stats::PlayerStatsControl;

/// `CreaturePay.MAX_COLLECTION_ATTEMPTS`: сколько походов впустую до следующего дня выплаты.
pub const MAX_COLLECTION_ATTEMPTS: i32 = 2;

/// Порт компонента `CreaturePay`: долг существа.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreaturePay {
    pub unpaid: i32,
    /// Походы за деньгами, которые ничего не принесли.
    pub attempts: i32,
    /// Раньше этого времени существо за деньгами не идёт.
    pub next_attempt_time: f64,
    /// `skipNextPayDay`: ставиться только в `skipPayDayIfTooLate`
    /// (новорождённое существо ближе отсечки ко дню выплаты); ближайший
    /// день выплаты пропускает его и гасит флаг. Все прочие записи
    /// компонента в Java пишут `false`.
    pub skip_next_pay_day: bool,
}

/// Порт задачи `CollectPay`: забрать жалованье из сокровищницы.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PayWork {
    /// Номер комнаты-сокровищницы.
    pub room: u32,
    /// `getTaskLocation`: тайл, к которому идёт существо.
    pub tile: Point,
    /// `playerId` задачи: владелец существа при назначении.
    pub player: u8,
    /// Место у кучи, `None`, пока его не спрашивали.
    pub work_position: Option<PlanePoint>,
    /// `TaskComponent.taskStarted`.
    pub started: bool,
    executed: bool,
}

/// Состояние `PayDaySystem` и `PlayerStatsControl` хранителей.
#[derive(Debug, Default)]
pub(super) struct PayDays {
    /// `nextPayDays`: нет записи, пока часы хранителя не запущены.
    next: BTreeMap<u8, f64>,
    /// `lastPayDays`: когда часы запустились или прошла выплата. Вместе с
    /// `next` даёт `PayDayClock.period`.
    last: BTreeMap<u8, f64>,
    /// `gameTime` последнего такта `PayDaySystem.processTick`.
    now: f64,
    /// `IPlayerController.getStatsControl` хранителей.
    stats: BTreeMap<u8, PlayerStatsControl>,
    /// Индексы существ, созданных со времени прошлого такта `tick_pay_day`
    /// (`EntitySet.getAddedEntities` в Java): `skipPayDayIfTooLate`
    /// смотрит только на них. Заполняет `note_payday_added`
    /// (`push_creature` — единая точка создания существ).
    added: Vec<usize>,
    /// `InHand.startTime` для `CreatureMoodSystem.applyInHandAnger`: когда
    /// существо подняли в руку. Карта мира, а не компонент существа, потому
    /// что `WorldCreature` ведётся другим модулем.
    pub(super) in_hand_since: BTreeMap<usize, f64>,
}

/// `WorldUtils.TILE_WIDTH`.
pub(crate) const TILE_WIDTH: f32 = 1.0;

fn center((x, z): Point) -> PlanePoint {
    [f32::from(x), f32::from(z)]
}

fn distance(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

/// Сколько золота существо оставляет себе из собранного жалованья
/// (`CollectPay.executeTask`: половина, не больше `maxGold`). Нулевая
/// вместимость у синтетических существ Java не ограничивает переносимое.
fn clamp_kept_gold(current: i32, kept: i32, max_gold: i32) -> i32 {
    let total = current + kept;
    if max_gold > 0 {
        total.min(max_gold)
    } else {
        total
    }
}

/// Переменная уровня как `float` (`MiscVariable.getValue`), 0 без неё.
pub(super) fn misc_value(kwd: &KwdFile, kind: MiscType) -> f64 {
    kwd.vars.variables.get(&kind.value()).map_or(0.0, |v| f64::from(v.value))
}

impl World {
    /// Долг существа, `None` без компонента `CreaturePay`.
    pub fn creature_pay(&self, id: WorldCreatureId) -> Option<CreaturePay> {
        self.creatures.get(id.0)?.creature_pay
    }

    /// Сколько дней выплаты было у хранителя (`PlayerStatsControl.getPayDays`).
    pub fn pay_days(&self, player_id: u8) -> i32 {
        self.pay_days.stats.get(&player_id).map_or(0, PlayerStatsControl::pay_days)
    }

    /// `PayDaySystem.updatePayDayClocks`: `(timeLeft, period)` в целых
    /// секундах. `timeLeft` — `ceil(nextPayDay - gameTime)`, `period` —
    /// `round(nextPayDay - lastPayDay)`. `None`, пока часы не запущены.
    pub fn pay_day_clock(&self, player_id: u8) -> Option<(i32, i32)> {
        let next = *self.pay_days.next.get(&player_id)?;
        let last = *self.pay_days.last.get(&player_id)?;
        let time_left = (next - self.pay_days.now).ceil() as i32;
        let period = (next - last).round() as i32;
        Some((time_left, period))
    }

    /// `PlayerStatsControl` игрока; запись создаётся, как у контроллера игрока.
    pub(super) fn player_stats_mut(&mut self, player: u8) -> &mut PlayerStatsControl {
        self.pay_days.stats.entry(player).or_default()
    }

    /// Сколько раз существо получало шлепок у игрока.
    pub fn slap_count(&self, player: u8, creature_id: i16) -> i32 {
        self.pay_days
            .stats
            .get(&player)
            .map_or(0, |stats| stats.slap_count(creature_id))
    }

    /// Отметить только что созданное существо для ближайшего
    /// `skipPayDayIfTooLate` (аналог `getAddedEntities`). Вызывается из
    /// `push_creature` — единой точки создания существ (загрузка уровня
    /// и внутренний спавн). На первом такте часы выплаты ещё не запущены,
    /// поэтому загруженные существа отсечкой не затрагиваются, как в Java.
    pub(super) fn note_payday_added(&mut self, id: WorldCreatureId) {
        self.pay_days.added.push(id.0);
    }

    /// `PayDaySystem.getPayDayCost`: жалованья существ хранителя, которым
    /// платят в ближайший день выплаты: свой хранитель, не пленник и не
    /// пытаемый (`isPaid`), без `skipNextPayDay`. Удалённые сущности в
    /// Java отсутствуют, в Rust их отрезает итератор `creatures()`.
    pub fn pay_day_cost(&self, player_id: u8) -> i32 {
        self.creatures()
            .filter(|(_, creature)| {
                creature.owner_id == player_id
                    && !creature.imprisoned
                    && !creature.tortured
                    && !creature.creature_pay.is_some_and(|pay| pay.skip_next_pay_day)
            })
            .fold(0i32, |sum, (_, creature)| sum.wrapping_add(creature.pay))
    }

    /// `PayDaySystem.payDayNow`: ближайший день выплаты — на следующем
    /// такте. До запуска часов хранителя ничего не делает
    /// (`nextPayDays.replace` по отсутствующему ключу).
    pub fn pay_day_now(&mut self, player_id: u8) {
        if let Some(next) = self.pay_days.next.get_mut(&player_id) {
            *next = 0.0;
        }
    }

    /// `PayDaySystem.skipPayDayIfTooLate`: новорождённое существо, до
    /// дня выплаты которого осталось меньше отсечки
    /// (`PAY_DAY_CUT_OFF_TIME_SECONDS`, в «тиках» оригинала: значение /
    /// `ticksPerSec`), получает пустой долг с `skip_next_pay_day` —
    /// ближайшую выплату оно пропустит. Отсечка применяется только
    /// когда `CreaturePay` у существа ещё нет (условие `pay == null`).
    fn skip_payday_if_too_late(&mut self, kwd: &KwdFile, time: f64) {
        let added = std::mem::take(&mut self.pay_days.added);
        if added.is_empty() {
            return;
        }
        let ticks_per_sec =
            f64::from(kwd.level.as_ref().map_or(30, |level| level.ticks_per_sec).max(1));
        let cut_off = misc_value(kwd, MiscType::PayDayCutOffTimeSeconds) / ticks_per_sec;
        for index in added {
            let Some(creature) = self.creatures.get(index) else { continue };
            if creature.removed || creature.creature_pay.is_some() {
                continue;
            }
            let owner_id = creature.owner_id;
            if self
                .pay_days
                .next
                .get(&owner_id)
                .is_some_and(|&next| next - time < cut_off)
            {
                self.creatures[index].creature_pay = Some(CreaturePay {
                    unpaid: 0,
                    attempts: 0,
                    next_attempt_time: 0.0,
                    skip_next_pay_day: true,
                });
            }
        }
    }

    /// `PayDaySystem.processTick`: хранители по возрастанию id (`HashMap<Short>`).
    pub(super) fn tick_pay_day(&mut self, kwd: &KwdFile, time: f64) {
        self.pay_days.now = time;
        self.drop_removed_creature_pay();
        // Java `processTick`: сначала отсечка для только что добавленных
        // существ, затем часы и выплаты хранителей.
        self.skip_payday_if_too_late(kwd, time);
        let mut keepers: Vec<u8> =
            self.players.iter().copied().filter(|&id| i16::from(id) >= KEEPER1_ID).collect();
        keepers.sort_unstable();
        for keeper in keepers {
            match self.pay_days.next.get(&keeper) {
                None => self.start_pay_day_clock(kwd, keeper, time),
                Some(&next) if time >= next => self.pay_day(kwd, keeper, time),
                Some(_) => {}
            }
        }
        for index in 0..self.creatures.len() {
            self.update_pay_anger(kwd, WorldCreatureId(index));
        }
    }

    /// `PayDaySystem.updateAnger`: каждый такт у каждого существа с настроением.
    fn update_pay_anger(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let creature = &self.creatures[id.0];
        if creature.removed || creature.mood.is_none() {
            return;
        }
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id));
        let owed = creature.creature_pay.is_some_and(|pay| pay.unpaid > 0);
        let held = def.is_some_and(|def| {
            super::mood::is_need_anger_held(def, creature)
                || super::mood::is_held_by_call_to_arms(self, creature)
        });
        let creature = &mut self.creatures[id.0];
        let Some(mood) = creature.mood.as_mut() else { return };
        if !owed {
            mood.clear(super::mood::REASON_NO_PAY);
            return;
        }
        let anger = def.map_or(0, |def| super::CreatureMood::runtime_value(i32::from(def.attributes.anger_no_pay)));
        if anger != 0 && !held {
            mood.add(super::mood::REASON_NO_PAY, anger);
        }
    }

    /// `EntityController.remove`/`DeathSystem.removeEntity` убирают сущность
    /// целиком, поэтому у удалённого существа нет и компонента `CreaturePay`:
    /// долг не остаётся и не растёт (E19).
    fn drop_removed_creature_pay(&mut self) {
        for creature in &mut self.creatures {
            if creature.removed {
                creature.creature_pay = None;
            }
        }
    }

    /// `startPayDayClock`: только при существе хранителя, которое не рабочий
    /// и ещё не удалено. Как в оригинале, в счёт идут и трупы (у них тоже
    /// `CreatureComponent`).
    fn start_pay_day_clock(&mut self, kwd: &KwdFile, keeper: u8, time: f64) {
        if self
            .creatures
            .iter()
            .any(|c| !c.removed && c.owner_id == keeper && !c.worker)
        {
            let first = misc_value(kwd, MiscType::TimeBeforeFirstPayDaySeconds);
            self.pay_days.next.insert(keeper, time + first);
            self.pay_days.last.insert(keeper, time);
        }
    }

    /// `payDay`: жалованье всем существам хранителя, включая рабочих и,
    /// как в оригинале, трупы; но не удалённым, не пленникам и не
    /// пытаемым (`isPaid`) и не удержанным Призывом к оружию
    /// (`isHeldByCallToArms`). Затем отметка в статистике и следующий
    /// день.
    fn pay_day(&mut self, kwd: &KwdFile, keeper: u8, time: f64) {
        self.drop_removed_creature_pay();
        for index in 0..self.creatures.len() {
            let paid = {
                let creature = &self.creatures[index];
                creature.owner_id == keeper
                    && !creature.removed
                    && !creature.imprisoned
                    && !creature.tortured
                    && !super::mood::is_held_by_call_to_arms(self, creature)
            };
            if !paid {
                continue;
            }
            let creature = &mut self.creatures[index];
            // addWage: с `skipNextPayDay` жалованье пропускается, долг и
            // попытки сбрасываются (setPay(unpaid, 0, gameTime)), флаг
            // гаснет; без него — setPay(unpaid + pay, 0, gameTime). Java
            // удаляет компонент, когда долга не осталось (E20).
            if let Some(pay) = creature.creature_pay.filter(|pay| pay.skip_next_pay_day) {
                let unpaid = pay.unpaid;
                creature.creature_pay = (unpaid > 0).then_some(CreaturePay {
                    unpaid,
                    attempts: 0,
                    next_attempt_time: time,
                    skip_next_pay_day: false,
                });
            } else {
                let unpaid = creature.creature_pay.map_or(0, |pay| pay.unpaid) + creature.pay;
                creature.creature_pay = (unpaid > 0).then_some(CreaturePay {
                    unpaid,
                    attempts: 0,
                    next_attempt_time: time,
                    skip_next_pay_day: false,
                });
            }
        }
        self.pay_days.stats.entry(keeper).or_default().pay_day();
        let frequency = misc_value(kwd, MiscType::PayDayFrequencySeconds);
        self.pay_days.next.insert(keeper, time + frequency);
        self.pay_days.last.insert(keeper, time);
    }

    /// `CreatureController.goToCollectPay`: поход за деньгами, если должны,
    /// попытки не исчерпаны и время пришло. Неудачный выбор сокровищницы —
    /// тоже попытка, следующая не раньше `DELAY_BEFORE_PAY_REEVALUATION_SECONDS`.
    pub(super) fn go_to_collect_pay(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, rng: &mut JavaRandom) -> bool {
        let creature = &self.creatures[id.0];
        if creature.removed {
            return false;
        }
        let Some(pay) = creature.creature_pay else { return false };
        if pay.unpaid <= 0 || pay.attempts >= MAX_COLLECTION_ATTEMPTS || time < pay.next_attempt_time {
            return false;
        }
        if self.assign_collect_pay_task(kwd, id, rng) {
            return true;
        }
        let delay = misc_value(kwd, MiscType::DelayBeforePayReevaluationSeconds);
        self.creatures[id.0].creature_pay =
            Some(CreaturePay {
                unpaid: pay.unpaid,
                attempts: pay.attempts + 1,
                next_attempt_time: time + delay,
                skip_next_pay_day: false,
            });
        false
    }

    /// `TaskManager.assignCollectPayTask`: сокровищницы игрока с золотом,
    /// ближайшая по манхэттену первой (сортировка устойчивая), в каждой —
    /// случайный доступный тайл, если до него есть путь.
    fn assign_collect_pay_task(&mut self, kwd: &KwdFile, id: WorldCreatureId, rng: &mut JavaRandom) -> bool {
        if self.research_only {
            return false;
        }
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        let Some(start) = position_tile(creature.pose.position) else { return false };
        let mut rooms: Vec<(u32, u32)> = self
            .treasuries()
            .filter(|&(index, treasury)| self.rooms[index as usize].owner_id == owner && treasury.used_capacity() > 0)
            .map(|(index, _)| {
                let nearest = self.rooms[index as usize].coordinates.iter().map(|&tile| distance(start, tile)).min();
                (index, nearest.unwrap_or(i32::MAX as u32))
            })
            .collect();
        // Порядок при равной дистанции: устойчивая сортировка сохраняет
        // порядок реестра комнат (BTreeMap) — расхождение с HashMap в Java
        // осознанно оставлено (L5, на суммы не влияет).
        rooms.sort_by_key(|&(_, nearest)| nearest);
        for (room, _) in rooms {
            let tiles: Vec<Point> = self.rooms[room as usize]
                .coordinates
                .iter()
                .copied()
                .filter(|&tile| room_accessible(self, kwd, None, tile, room))
                .collect();
            let target = match tiles.as_slice() {
                [] => continue,
                [only] => *only,
                _ => tiles[rng.next_int(tiles.len() as u32) as usize],
            };
            let creature = &self.creatures[id.0];
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            if pathfinder.is_reachable(start, target) {
                // setAssignedTask снимает прежнюю задачу
                let creature = &mut self.creatures[id.0];
                creature.research_work = None;
                creature.train_work = None;
                creature.manufacture_work = None;
                creature.haul_work = None;
                creature.gamble_work = None;
                creature.collect_work = None;
                creature.torture_work = None;
                creature.pray_work = None;
                creature.guard_work = None;
                creature.training_task = false;
                creature.training_started = false;
                creature.eat_work = None;
                creature.lair_work = None;
                creature.mood_work = None;
                creature.pay_work = Some(PayWork {
                    room,
                    tile: target,
                    player: owner,
                    work_position: None,
                    started: false,
                    executed: false,
                });
                return true;
            }
        }
        false
    }

    /// `CollectPay.getWorkPosition`: одно из 8 мест сетки 3×3 на тайле (без
    /// середины), выбирается один раз при первом вопросе.
    fn pay_work_position(&mut self, id: WorldCreatureId, rng: &mut JavaRandom) -> Option<PlanePoint> {
        let work = self.creatures[id.0].pay_work.as_mut()?;
        if work.work_position.is_none() {
            let mut spot = rng.next_int(8);
            if spot >= 4 {
                spot += 1;
            }
            let [x, z] = center(work.tile);
            work.work_position = Some([
                x + ((spot % 3) as f32 - 1.0) * TILE_WIDTH / 3.0,
                z + ((spot / 3) as f32 - 1.0) * TILE_WIDTH / 3.0,
            ]);
        }
        work.work_position
    }

    /// `navigateToAssignedTask` для `CollectPay`: сначала ожидание повтора
    /// пути, затем рабочая позиция; существо поворачивается к куче.
    pub(super) fn navigate_to_pay(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, rng: &mut JavaRandom) {
        let creature = &self.creatures[id.0];
        let Some(work) = creature.pay_work else { return };
        if creature.retry.is_some_and(|retry| retry.is_waiting(work.tile, time)) {
            return;
        }
        let Some(position) = self.pay_work_position(id, rng) else { return };
        self.navigate_creature_to_work(kwd, id, center(work.tile), Some(position), Some(work.tile), time);
    }

    /// `CollectPay.isValid`: полная сокровищница годится, как и любая;
    /// `!room.isRemoved()` в порте — `!destroyed` (снятие инстанса ставит
    /// флаг в `detach_gold_room`).
    fn pay_work_valid(&self, work: PayWork) -> bool {
        let room = &self.rooms[work.room as usize];
        !work.executed && room.owner_id == work.player && !room.destroyed
    }

    /// `WORK.update` с задачей `CollectPay`: нужды её не прерывают.
    pub(super) fn pay_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        work: PayWork,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if !self.pay_work_valid(work) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        // isAtAssignedTaskTarget: рабочая позиция спрашивается, только если
        // существо не у середины тайла
        let creature = &self.creatures[id.0];
        let at_target = creature.stopped_or_at_walk_end()
            && (distance_squared(creature.pose.position, center(work.tile)) < 0.5 || {
                let position = self.pay_work_position(id, rng);
                let creature = &self.creatures[id.0];
                position.is_some_and(|p| distance_squared(creature.pose.position, p) < 0.25 * 0.25)
            });
        if at_target {
            // executeAssignedTask: отметка начала, повторная проверка, затем executeTask
            let Some(work) = self.creatures[id.0].pay_work.as_mut() else { return };
            work.started = true;
            let work = *work;
            if self.pay_work_valid(work) {
                self.collect_pay(id, work);
            }
        } else if self.creatures[id.0].navigation().is_none() {
            self.navigate_to_pay(kwd, id, time, rng);
        }
    }

    /// `CollectPay.executeTask`: золото из сокровищницы на тайле задачи.
    /// Ничего не взяв, существо тратит попытку. Себе оно оставляет половину
    /// взятого, сколько унесёт. Задача одноразовая.
    fn collect_pay(&mut self, id: WorldCreatureId, work: PayWork) {
        if let Some(pay) = self.creatures[id.0].creature_pay {
            let unpaid = self.substract_gold_at(pay.unpaid, work.player, work.tile);
            let collected = pay.unpaid - unpaid;
            let creature = &mut self.creatures[id.0];
            creature.creature_pay = (unpaid > 0).then_some(CreaturePay {
                unpaid,
                attempts: if collected > 0 { pay.attempts } else { pay.attempts + 1 },
                next_attempt_time: pay.next_attempt_time,
                // CollectPay в Java всегда пишет `skipNextPayDay = false`.
                skip_next_pay_day: false,
            });
            if collected > 1 {
                creature.gold = clamp_kept_gold(creature.gold, collected / 2, creature.max_gold);
            }
        }
        if let Some(work) = self.creatures[id.0].pay_work.as_mut() {
            work.executed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{AiState, CreatureMood, WorldBanner, REASON_NO_PAY};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::terrain_flag;
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const WIDTH: u16 = 8;
    const HEIGHT: u16 = 6;

    fn fixture(starts: &[(u8, u16, u16)]) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: OWNER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    ok_assets::kwd::terrain::Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..ok_assets::kwd::terrain::Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            pay: 10,
                            anger_no_pay: 40,
                            distance_can_see: 5.0,
                            distance_can_hear: 5.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(
                starts
                    .iter()
                    .map(|&(owner, x, z)| {
                        Thing::KeeperCreature(KeeperCreature {
                            player_id: owner,
                            base: CreatureThing {
                                creature_id: 1,
                                pos_x: i32::from(x),
                                pos_y: i32::from(z),
                                level: 1,
                                initial_health: 100,
                                flags: thing_creature_flag::WILL_FIGHT,
                                ..CreatureThing::default()
                            },
                            ..KeeperCreature::default()
                        })
                    })
                    .collect(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    fn up_banner(owner_id: u8) -> WorldBanner {
        WorldBanner {
            owner_id,
            position: (2, 2),
            wave_time: 0.0,
            upkeep_time: 0.0,
            call_time: 0.0,
            calls: 0,
            remove_time: -1.0,
            mana_generation: 0,
        }
    }

    /// E19: удалённая сущность (труп после распада, ушедший через портал)
    /// не получает жалованья и не копит долг; компонент `CreaturePay`
    /// исчезает вместе с сущностью, как в Java.
    #[test]
    fn removed_creature_gets_no_wage_or_anger() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (3, 3, 3)]);
        let removed = WorldCreatureId(1);
        world.creatures[removed.0].removed = true;
        world.creatures[removed.0].creature_pay =
            Some(CreaturePay { unpaid: 7, attempts: 0, next_attempt_time: 0.0, skip_next_pay_day: false });
        world.creatures[removed.0].mood = Some(CreatureMood::default());

        world.pay_day(&kwd, OWNER, 10.0);
        assert_eq!(world.creatures[removed.0].creature_pay, None);

        world.update_pay_anger(&kwd, removed);
        assert_eq!(world.creatures[removed.0].mood.expect("mood").get(REASON_NO_PAY), 0);
    }

    /// E19: удалённому существу не начисляется долг и при простом такте,
    /// без явного дня выплаты.
    #[test]
    fn removed_creature_debt_is_dropped_on_tick() {
        let (kwd, mut world) = fixture(&[(3, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[id.0].removed = true;
        world.creatures[id.0].creature_pay =
            Some(CreaturePay { unpaid: 9, attempts: 1, next_attempt_time: 5.0, skip_next_pay_day: false });

        world.tick_pay_day(&kwd, 1.0);

        assert_eq!(world.creatures[id.0].creature_pay, None);
    }

    /// E20: `setPay` в Java удаляет компонент при `unpaid == 0`, Rust не
    /// должен хранить `CreaturePay { 0, .. }`.
    #[test]
    fn pay_day_removes_component_when_nothing_is_owed() {
        let (kwd, mut world) = fixture(&[(3, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[id.0].pay = 0;
        world.creatures[id.0].creature_pay =
            Some(CreaturePay { unpaid: 0, attempts: 1, next_attempt_time: 0.0, skip_next_pay_day: false });

        world.pay_day(&kwd, OWNER, 10.0);

        assert_eq!(world.creatures[id.0].creature_pay, None);
    }

    /// C14: под Призывом к оружию своего владельца существо не получает
    /// жалованья и не копит гнев нужд.
    #[test]
    fn call_to_arms_suppresses_wage_and_no_pay_anger() {
        let (kwd, mut world) = fixture(&[(3, 2, 2)]);
        let id = WorldCreatureId(0);
        world.banners.push(Some(up_banner(OWNER)));
        world.creatures[id.0].creature_pay =
            Some(CreaturePay { unpaid: 5, attempts: 0, next_attempt_time: 0.0, skip_next_pay_day: false });

        world.pay_day(&kwd, OWNER, 10.0);
        assert_eq!(world.creatures[id.0].creature_pay.map(|pay| pay.unpaid), Some(5));
        world.update_pay_anger(&kwd, id);
        assert_eq!(world.creatures[id.0].mood.expect("mood").get(REASON_NO_PAY), 0);

        // Знамя опущено — жалованье приходит, гнев без жалованья растёт.
        world.banners[0].as_mut().expect("banner").remove_time = 0.0;
        world.pay_day(&kwd, OWNER, 11.0);
        assert_eq!(world.creatures[id.0].creature_pay.map(|pay| pay.unpaid), Some(15));
        world.update_pay_anger(&kwd, id);
        assert_eq!(world.creatures[id.0].mood.expect("mood").get(REASON_NO_PAY), 40 / 4);
    }

    /// C14/E18: состояние `CALL_TO_ARMS` удерживает и без знамени (Java
    /// `CreatureAi.getCreatureState() == CALL_TO_ARMS`): ни жалованья, ни
    /// гнева `NO_PAY`, но день выплаты всё равно считается.
    #[test]
    fn call_to_arms_state_suppresses_wage_without_banner() {
        let (kwd, mut world) = fixture(&[(3, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[id.0].ai_state = Some(AiState::CallToArms);
        world.creatures[id.0].creature_pay =
            Some(CreaturePay { unpaid: 5, attempts: 0, next_attempt_time: 0.0, skip_next_pay_day: false });
        let days_before = world.pay_days(OWNER);

        world.pay_day(&kwd, OWNER, 10.0);
        assert_eq!(world.creatures[id.0].creature_pay.map(|pay| pay.unpaid), Some(5));
        // `PayDaySystem.payDay` вызывает `statsControl.payDay()` и при
        // поднятом Призыве к оружию.
        assert_eq!(world.pay_days(OWNER), days_before + 1);

        world.update_pay_anger(&kwd, id);
        assert_eq!(world.creatures[id.0].mood.expect("mood").get(REASON_NO_PAY), 0);
    }

    /// `PayDaySystem.updatePayDayClocks`: остаток округляется вверх, период —
    /// от прошлой выплаты (или запуска часов) до следующей.
    #[test]
    fn pay_day_clock_matches_java_time_left_and_period() {
        let (_kwd, mut world) = fixture(&[(3, 2, 2)]);
        world.pay_days.next.insert(OWNER, 110.0);
        world.pay_days.last.insert(OWNER, 10.0);
        world.pay_days.now = 60.25;

        assert_eq!(world.pay_day_clock(OWNER), Some((50, 100)));
        assert_eq!(world.pay_day_clock(4), None);
    }

    fn set_misc(kwd: &mut KwdFile, kind: ok_assets::kwd::variables::MiscType, value: f32) {
        let id = kind.value();
        kwd.vars.variables.insert(
            id,
            ok_assets::kwd::variables::MiscVariable {
                variable_id: id,
                value,
                ..ok_assets::kwd::variables::MiscVariable::default()
            },
        );
    }

    /// Часы выплаты: первая через 100 с, дальше каждые 100 с, отсечка
    /// `120 / 30 tps = 4` с до дня выплаты (как `PAY_DAY_CUT_OFF_TIME_SECONDS`).
    fn clock_fixture() -> (KwdFile, World) {
        let (mut kwd, world) = fixture(&[(3, 2, 2)]);
        set_misc(&mut kwd, ok_assets::kwd::variables::MiscType::TimeBeforeFirstPayDaySeconds, 100.0);
        set_misc(&mut kwd, ok_assets::kwd::variables::MiscType::PayDayFrequencySeconds, 100.0);
        set_misc(&mut kwd, ok_assets::kwd::variables::MiscType::PayDayCutOffTimeSeconds, 120.0);
        (kwd, world)
    }

    /// `skipPayDayIfTooLate`: существо, созданное ближе 4 с до дня
    /// выплаты, день пропускает (флаг гаснет, долга нет), а со следующего
    /// дня выплаты получает жалованье как все.
    #[test]
    fn spawned_too_late_skips_next_pay_day() {
        let (kwd, mut world) = clock_fixture();
        let veteran = WorldCreatureId(0);
        world.tick_pay_day(&kwd, 0.0);
        assert_eq!(world.creatures[veteran.0].creature_pay, None);

        let recruit = world.spawn_creature(&kwd, 1, OWNER, [4.0, 4.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        world.tick_pay_day(&kwd, 97.0);
        assert_eq!(
            world.creatures[recruit.0].creature_pay,
            Some(CreaturePay { unpaid: 0, attempts: 0, next_attempt_time: 0.0, skip_next_pay_day: true })
        );
        // В стоимость ближайшего дня выплаты новичок не входит.
        assert_eq!(world.pay_day_cost(OWNER), 10);

        world.tick_pay_day(&kwd, 100.0);
        assert_eq!(world.creatures[veteran.0].creature_pay.map(|pay| pay.unpaid), Some(10));
        assert_eq!(world.creatures[recruit.0].creature_pay, None);

        world.tick_pay_day(&kwd, 200.0);
        assert_eq!(
            world.creatures[recruit.0].creature_pay,
            Some(CreaturePay { unpaid: 10, attempts: 0, next_attempt_time: 200.0, skip_next_pay_day: false })
        );
    }

    /// Граница отсечки строгая (`<` в Java): ровно за 4 с до дня выплаты
    /// существо ещё получает жалованье на нём.
    #[test]
    fn spawned_at_cut_off_boundary_is_paid() {
        let (kwd, mut world) = clock_fixture();
        world.tick_pay_day(&kwd, 0.0);
        let recruit = world.spawn_creature(&kwd, 1, OWNER, [4.0, 4.0], 1, crate::world::SpawnKind::Place).expect("spawn");

        world.tick_pay_day(&kwd, 96.0);
        assert_eq!(world.creatures[recruit.0].creature_pay, None);

        world.tick_pay_day(&kwd, 100.0);
        assert_eq!(world.creatures[recruit.0].creature_pay.map(|pay| pay.unpaid), Some(10));
    }

    /// `isPaid`: пленник и пытаемый жалованья не получают и в стоимость
    /// дня выплаты не входят; с `skipNextPayDay` — тоже не входит.
    #[test]
    fn imprisoned_and_tortured_get_no_wage_or_cost() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (3, 3, 3)]);
        let prisoner = WorldCreatureId(0);
        let tortured = WorldCreatureId(1);
        world.creatures[prisoner.0].imprisoned = true;
        world.creatures[tortured.0].tortured = true;
        assert_eq!(world.pay_day_cost(OWNER), 0);

        world.pay_day(&kwd, OWNER, 10.0);
        assert_eq!(world.creatures[prisoner.0].creature_pay, None);
        assert_eq!(world.creatures[tortured.0].creature_pay, None);

        world.creatures[prisoner.0].imprisoned = false;
        assert_eq!(world.pay_day_cost(OWNER), 10);
        world.creatures[prisoner.0].creature_pay =
            Some(CreaturePay { unpaid: 0, attempts: 0, next_attempt_time: 0.0, skip_next_pay_day: true });
        assert_eq!(world.pay_day_cost(OWNER), 0);
    }

    /// L5: при нулевой вместимости собранное не обрезается в ноль.
    #[test]
    fn kept_gold_is_not_clamped_to_zero_capacity() {
        assert_eq!(clamp_kept_gold(0, 25, 0), 25);
        assert_eq!(clamp_kept_gold(10, 25, 0), 35);
        assert_eq!(clamp_kept_gold(10, 25, 30), 30);
        assert_eq!(clamp_kept_gold(10, 5, 30), 15);
    }

    /// `payDayNow`: выплата на следующем такте, дальше — по частоте;
    /// для хранителя без запущенных часов — no-op, как `replace` в Java.
    #[test]
    fn pay_day_now_brings_pay_day_forward() {
        let (kwd, mut world) = clock_fixture();
        let id = WorldCreatureId(0);
        world.tick_pay_day(&kwd, 0.0);
        assert_eq!(world.pay_day_clock(OWNER), Some((100, 100)));

        world.pay_day_now(4);
        assert_eq!(world.pay_day_clock(4), None);

        world.pay_day_now(OWNER);
        world.tick_pay_day(&kwd, 1.0);
        assert_eq!(world.creatures[id.0].creature_pay.map(|pay| pay.unpaid), Some(10));
        assert_eq!(world.pay_days(OWNER), 1);
        assert_eq!(world.pay_day_clock(OWNER), Some((100, 100)));
    }
}
