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
//! Не перенесено: гнев за невыплату (`updateAnger`, `CreatureMood` в Rust
//! нет), пропуск дня выплаты для пришедших позже `PAY_DAY_CUT_OFF_TIME_SECONDS`
//! до него (`skipPayDayIfTooLate`: существа в Rust посреди игры не
//! появляются), Призыв к оружию, пленники и пытаемые (их тоже нет),
//! часы и стоимость дня выплаты для HUD (`PayDayClock`), `payDayNow`.

use std::collections::BTreeMap;

use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{World, WorldCreatureId};
use crate::keeper::KEEPER1_ID;
use crate::player_stats::PlayerStatsControl;

/// `CreaturePay.MAX_COLLECTION_ATTEMPTS`: сколько походов впустую до следующего дня выплаты.
pub const MAX_COLLECTION_ATTEMPTS: i32 = 2;

/// Порт компонента `CreaturePay`: долг существа. Флаг `skipNextPayDay`
/// не перенесён вместе с `skipPayDayIfTooLate`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreaturePay {
    pub unpaid: i32,
    /// Походы за деньгами, которые ничего не принесли.
    pub attempts: i32,
    /// Раньше этого времени существо за деньгами не идёт.
    pub next_attempt_time: f64,
}

/// Состояние `PayDaySystem` и `PlayerStatsControl` хранителей.
#[derive(Debug, Default)]
pub(super) struct PayDays {
    /// `nextPayDays`: нет записи, пока часы хранителя не запущены.
    next: BTreeMap<u8, f64>,
    /// `IPlayerController.getStatsControl` хранителей.
    stats: BTreeMap<u8, PlayerStatsControl>,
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

    /// `PayDaySystem.processTick`: хранители по возрастанию id (`HashMap<Short>`).
    pub(super) fn tick_pay_day(&mut self, kwd: &KwdFile, time: f64) {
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
    }

    /// `startPayDayClock`: только при существе хранителя, которое не рабочий.
    /// Как в оригинале, в счёт идут и трупы (у них тоже `CreatureComponent`).
    fn start_pay_day_clock(&mut self, kwd: &KwdFile, keeper: u8, time: f64) {
        if self.creatures.iter().any(|c| c.owner_id == keeper && !c.worker) {
            let first = misc_value(kwd, MiscType::TimeBeforeFirstPayDaySeconds);
            self.pay_days.next.insert(keeper, time + first);
        }
    }

    /// `payDay`: жалованье всем существам хранителя, включая рабочих и,
    /// как в оригинале, трупы; затем отметка в статистике и следующий день.
    fn pay_day(&mut self, kwd: &KwdFile, keeper: u8, time: f64) {
        for creature in self.creatures.iter_mut().filter(|c| c.owner_id == keeper) {
            // addWage → setPay(unpaid + pay, 0, gameTime)
            let unpaid = creature.creature_pay.map_or(0, |pay| pay.unpaid) + creature.pay;
            creature.creature_pay =
                (unpaid > 0).then_some(CreaturePay { unpaid, attempts: 0, next_attempt_time: time });
        }
        self.pay_days.stats.entry(keeper).or_default().pay_day();
        let frequency = misc_value(kwd, MiscType::PayDayFrequencySeconds);
        self.pay_days.next.insert(keeper, time + frequency);
    }

    /// `CreatureController.goToCollectPay`: поход за деньгами, если должны,
    /// попытки не исчерпаны и время пришло. Неудачный выбор сокровищницы —
    /// тоже попытка, следующая не раньше `DELAY_BEFORE_PAY_REEVALUATION_SECONDS`.
    pub(super) fn go_to_collect_pay(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> bool {
        let Some(pay) = self.creatures[id.0].creature_pay else { return false };
        if pay.unpaid <= 0 || pay.attempts >= MAX_COLLECTION_ATTEMPTS || time < pay.next_attempt_time {
            return false;
        }
        if self.assign_collect_pay_task(kwd, id) {
            return true;
        }
        let delay = misc_value(kwd, MiscType::DelayBeforePayReevaluationSeconds);
        self.creatures[id.0].creature_pay =
            Some(CreaturePay { unpaid: pay.unpaid, attempts: pay.attempts + 1, next_attempt_time: time + delay });
        false
    }

    /// `TaskManager.assignCollectPayTask`. Сокровищниц пока нет, поэтому
    /// задачи `CollectPay` не бывает.
    fn assign_collect_pay_task(&mut self, _kwd: &KwdFile, _id: WorldCreatureId) -> bool {
        false
    }
}
