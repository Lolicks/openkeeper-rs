//! Голод существа: `CreatureHunger`, `CreatureController.isHungry`/`goToEat`/
//! `eat`/`sate`/`makeHungry`, `TaskManager.assignEatTask`, задача `GoToEat`
//! и состояние `EATING` из `CreatureState` (OpenKeeper, GPL-3.0-or-later).
//!
//! Еда — объекты с флагом `OBJECT_TYPE_FOOD` (компонент `Food`), например
//! курицы, расставленные уровнем. Яйца несёт Инкубатор (`hatchery.rs`), но
//! яйцо не еда; вылупившиеся куры бродят (`hatchery.rs`), и существо
//! догоняет курицу: путь строится к её точке, по приходе — заново.
//! Съеденная курица из инкубатора освобождает место в его `RoomFoodControl`.

use ok_assets::kwd::art::ArtResourceData;
use ok_assets::kwd::catalog::object_flag;
use ok_assets::kwd::creatures::{animation_type, Creature};
use ok_assets::kwd::KwdFile;

use super::research_work::AiState;
use super::{World, WorldCreatureId, WorldObjectId};
use crate::movement::position_tile;
use crate::navigation::{JavaRandom, PathFinder, Point};

/// `CreatureController.EAT_ATTEMPT_INTERVAL_TICKS`: попытки поесть не чаще раза в 4 такта.
const EAT_ATTEMPT_INTERVAL_TICKS: f64 = 4.0;

/// Порт компонента `CreatureHunger`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreatureHunger {
    pub last_eat_time: f64,
    /// Сколько ещё кур нужно, чтобы наесться.
    pub amount_needed: i32,
    /// Время последней попытки пойти поесть.
    pub last_eat_attempt_time: f64,
}

impl CreatureHunger {
    /// `new CreatureHunger(lastEatTime, amountNeeded)`: попытка сбрасывается в -∞.
    pub(super) fn new(last_eat_time: f64, amount_needed: i32) -> Self {
        Self { last_eat_time, amount_needed, last_eat_attempt_time: f64::NEG_INFINITY }
    }
}

/// Порт задачи `GoToEat`: идти к еде и съесть её. Места не резервируются,
/// существа, как в оригинале, могут «драться» за одну курицу.
#[derive(Debug, Clone, Copy)]
pub struct EatWork {
    pub food: WorldObjectId,
    /// `getTaskLocation`: тайл еды в индексе `PositionSystem`, который
    /// обновляется в начале такта логики (курица бродит между тактами),
    /// а съеденная еда остаётся в индексе до следующего такта.
    pub tile: Point,
    /// `TaskComponent.taskStarted`.
    pub started: bool,
    /// `GoToEat.executed`: задача одноразовая.
    executed: bool,
}

/// `CreatureController.getAnimationTime`: длительность одного круга анимации.
pub(super) fn animation_seconds(creature: &Creature, animation: u8) -> f64 {
    match creature.animation(animation).map(|a| &a.data) {
        Some(ArtResourceData::AnimatingMesh { frames, fps, .. }) => f64::from(*frames) / f64::from(*fps),
        _ => 0.0,
    }
}

fn object_def(kwd: &KwdFile, object_id: u8) -> Option<&ok_assets::kwd::catalog::GameObject> {
    kwd.objects.as_ref()?.get(&object_id)
}

impl World {
    /// Есть ли у объекта компонент `Food` (`ObjectsController.loadObject`).
    pub fn is_food(&self, kwd: &KwdFile, id: WorldObjectId) -> bool {
        self.object(id)
            .and_then(|object| object_def(kwd, object.object_id))
            .is_some_and(|def| def.flags & object_flag::OBJECT_TYPE_FOOD != 0)
    }

    /// `CreatureController.isHungry`. Каждые `hungerRate` секунд без еды
    /// добавляют `hungerFill` кур к потребности, и отсчёт начинается заново.
    /// В азартной игре пауза: часы держатся на одной пропущенной еде.
    pub(super) fn is_hungry(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> bool {
        let creature = &self.creatures[id.0];
        let Some(hunger) = creature.hunger else { return false };
        let hunger_rate = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
            .map_or(0.0, |def| def.attributes.hunger_rate);
        // Как в Java: double / float, затем (int)
        let meals_missed = if hunger_rate > 0.0 {
            ((time - hunger.last_eat_time) / f64::from(hunger_rate)) as i32
        } else {
            0
        };
        if meals_missed > 0 {
            // В Казино (`GAMBLE` с начатой работой) голод не
            // накапливается: часы держатся на одной пропущенной еде.
            if creature.gamble_work.is_some_and(|work| work.started) {
                self.creatures[id.0].hunger = Some(CreatureHunger {
                    last_eat_time: time - f64::from(hunger_rate),
                    amount_needed: hunger.amount_needed,
                    last_eat_attempt_time: hunger.last_eat_attempt_time,
                });
                return hunger.amount_needed > 0;
            }
            let fill = creature.hunger_fill;
            // int * float даёт float, затем double + float
            self.creatures[id.0].hunger = Some(CreatureHunger {
                last_eat_time: hunger.last_eat_time + f64::from(meals_missed as f32 * hunger_rate),
                amount_needed: hunger.amount_needed + meals_missed * fill,
                last_eat_attempt_time: hunger.last_eat_attempt_time,
            });
            return true;
        }
        hunger.amount_needed > 0
    }

    /// `CreatureController.goToEat`: не чаще раза в 4 такта, затем `assignEatTask`.
    pub(super) fn go_to_eat(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> bool {
        let interval = EAT_ATTEMPT_INTERVAL_TICKS / f64::from(self.logic_ticks_per_second());
        let Some(hunger) = self.creatures[id.0].hunger.as_mut() else { return false };
        if time - hunger.last_eat_attempt_time < interval {
            return false;
        }
        hunger.last_eat_attempt_time = time;
        self.assign_eat_task(kwd, id)
    }

    /// `TaskManager.assignEatTask`: ближайшая по манхэттену доступная еда
    /// своего игрока. Сортировка устойчивая, при равных расстояниях первой
    /// идёт еда, загруженная раньше (у Java это порядок `HashSet` малых id).
    /// Без еды — просьба о Инкубаторе (`ROOM_WANTED` FOOD).
    fn assign_eat_task(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let Some(start) = position_tile(creature.pose.position) else { return false };
        let mut foods: Vec<(WorldObjectId, Point)> = self
            .objects()
            .filter(|&(food, object)| object.owner_id == creature.owner_id && self.is_food(kwd, food))
            .filter_map(|(food, object)| Some((food, position_tile([object.position[0], object.position[2]])?)))
            .collect();
        if foods.is_empty() {
            let owner = self.creatures[id.0].owner_id;
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_FOOD);
            return false;
        }
        let distance = |p: Point| u32::from(start.0.abs_diff(p.0)) + u32::from(start.1.abs_diff(p.1));
        foods.sort_by_key(|&(_, tile)| distance(tile));
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let Some((food, tile)) = foods.into_iter().find(|&(_, tile)| pathfinder.is_reachable(start, tile)) else {
            return false;
        };
        // `setAssignedTask` снимает прежнюю задачу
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
        creature.lair_work = None;
        creature.pay_work = None;
        creature.mood_work = None;
        creature.eat_work = Some(EatWork { food, tile, started: false, executed: false });
        true
    }

    /// `PositionSystem.processTick` для задач `GoToEat`: тайл еды по её
    /// позиции на начало такта. Съеденная еда сохраняет последний тайл.
    pub(super) fn refresh_eat_locations(&mut self) {
        for index in 0..self.creatures.len() {
            let Some(work) = self.creatures[index].eat_work else { continue };
            let tile = self.object(work.food).and_then(|food| position_tile([food.position[0], food.position[2]]));
            if let (Some(tile), Some(work)) = (tile, self.creatures[index].eat_work.as_mut()) {
                work.tile = tile;
            }
        }
    }

    /// `GoToEat.getTarget`: точное место еды, `None`, если её уже нет.
    fn eat_target(&self, work: EatWork) -> Option<[f32; 2]> {
        self.object(work.food).map(|object| [object.position[0], object.position[2]])
    }

    /// `navigateToAssignedTask` для `GoToEat`: рабочая позиция совпадает с целью.
    pub(super) fn navigate_to_food(&mut self, kwd: &KwdFile, id: WorldCreatureId, work: EatWork, time: f64) {
        if let Some(target) = self.eat_target(work) {
            self.navigate_creature_to_work(kwd, id, target, None, None, time);
        }
    }

    /// `GoToEat.isValid`: ещё не съедено, еда на месте и существо голодно.
    fn eat_work_valid(&mut self, kwd: &KwdFile, id: WorldCreatureId, work: EatWork, time: f64) -> bool {
        !work.executed && self.is_food(kwd, work.food) && self.is_hungry(kwd, id, time)
    }

    // An interrupted or completed meal must return a worker to the worker
    // queue in this tick, not to the room-job picker in idle_enter.
    fn idle_after_meal(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let creature = &mut self.creatures[id.0];
        if creature.worker {
            creature.exit_state();
            creature.ai_state = Some(AiState::Idle);
            creature.worker_lost_task = true;
        } else {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
    }

    /// `WORK.update` с задачей `GoToEat`: её голод не прерывает, рабочий
    /// избыток золота у не-рабочего не бывает.
    pub(super) fn eat_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        work: EatWork,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if !self.eat_work_valid(kwd, id, work, time) {
            self.idle_after_meal(kwd, id, def, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        let Some(target) = self.eat_target(work) else { return };
        if creature.is_at_work_target(target, target) {
            // executeAssignedTask: отметка начала, повторная проверка, затем executeTask
            let mut work = work;
            work.started = true;
            self.creatures[id.0].eat_work = Some(work);
            if self.eat_work_valid(kwd, id, work, time) {
                // GoToEat.executeTask: одноразовая задача отмечается после eat
                self.eat(kwd, id, def, work.food, time, rng);
                if let Some(work) = self.creatures[id.0].eat_work.as_mut() {
                    work.executed = true;
                }
            }
        } else if creature.navigation().is_none() {
            self.navigate_to_food(kwd, id, work, time);
        }
    }

    /// `CreatureController.eat`: еда исчезает сразу, чтобы её не съел другой.
    /// Существо, занятое своим делом (`IDLE`, `WORK`), садится есть;
    /// прочие состояния здесь не встречаются, им достаётся сытость без
    /// остановки, если существо не выведено из строя (`isIncapacitated`).
    /// Еда без `Health` (`hp` = 0) не съедается вовсе.
    fn eat(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, food: WorldObjectId, time: f64, rng: &mut JavaRandom) {
        let has_health = self
            .object(food)
            .and_then(|object| object_def(kwd, object.object_id))
            .is_some_and(|def| def.hp > 0);
        if !has_health {
            return;
        }
        // EntityController.remove: removeFromRoomStrorage, затем removeEntity
        self.remove_chicken(food);
        self.objects[food.0] = None;
        // `EAT_INTERRUPTIBLE_STATES` Java: IDLE, WANDER, WORK, DANCING.
        // Блуждание в порте — не отдельное состояние (пустое у `IDLE`),
        // поэтому хватает IDLE/WORK/Dancing.
        if matches!(
            self.creatures[id.0].ai_state,
            Some(AiState::Idle | AiState::Work | AiState::Dancing)
        ) {
            self.change_state(kwd, id, def, AiState::Eating, time, rng);
        } else if !self.creatures[id.0].is_incapacitated() {
            self.sate(kwd, id, time);
        }
    }

    /// `CreatureController.sate`: сытого курица не кормит, каждая съеденная
    /// снова запускает отсчёт голода и лечит на `hpFromChicken` через
    /// `Damage`, который `HealthSystem` применит в следующем такте, и снимает
    /// гнев без еды.
    pub(super) fn sate(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        if !self.is_hungry(kwd, id, time) {
            return;
        }
        let creature = &mut self.creatures[id.0];
        if let Some(hunger) = creature.hunger.filter(|h| h.amount_needed > 0) {
            creature.hunger = Some(CreatureHunger::new(time, hunger.amount_needed - 1));
        }
        // Каждая съеденная курица снимает гнев без еды
        if let Some(mood) = creature.mood.as_mut() {
            mood.clear(super::mood::REASON_NO_FOOD);
        }
        let hp_from_chicken = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
            .map_or(0, |def| i32::from(def.attributes.hp_from_chicken));
        self.set_damage(id, -hp_from_chicken);
    }

    /// `CreatureController.makeHungry` (действие триггера): потребность
    /// становится полной `hungerFill`, отсчёт не сбрасывается. Триггеры
    /// существ, которые его вызывают, пока не перенесены.
    pub fn make_creature_hungry(&mut self, id: WorldCreatureId) {
        if let Some(creature) = self.creatures.get_mut(id.0) {
            if let Some(hunger) = creature.hunger {
                creature.hunger = Some(CreatureHunger::new(hunger.last_eat_time, creature.hunger_fill));
            }
        }
    }

    /// `EATING.update`: когда круг анимации еды прошёл, существо наедается
    /// и, если всё ещё голодно, идёт за следующей едой.
    pub(super) fn eating_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let started = self.creatures[id.0].state_started_at;
        // isStateTimeExceeded: stateTargetTime < timeSpent
        if animation_seconds(def, animation_type::EATING) >= time - started {
            return;
        }
        self.sate(kwd, id, time);
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        if self.is_hungry(kwd, id, time) && self.go_to_eat(kwd, id, time) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return;
        }
        self.idle_after_meal(kwd, id, def, time, rng);
    }
}
