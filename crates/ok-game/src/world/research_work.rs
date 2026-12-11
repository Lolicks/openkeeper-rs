//! `TaskManager`, `Research` и ветка WORK контроллера существа
//! (OpenKeeper, GPL-3.0-or-later). Пока подключена только профессия исследователя.

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::{animation_type, creature_flag, job_type, Creature};
use ok_assets::kwd::things::objective;
use ok_assets::kwd::KwdFile;

use super::hunger::animation_seconds;
use super::{get_tile_random, CreatureCondition, World, WorldCreatureId};
use crate::keeper::{GOOD_PLAYER_ID, KEEPER1_ID};
use crate::movement::{position_tile, PlanePoint};
use crate::movement::RouteRequest;
use crate::navigation::{offset, room_accessible, JavaRandom, PathFinder, Point};

// `world/hero_retreat.rs` объявлен здесь, потому что `world.rs` принадлежит
// другому агенту (прецедент `possessed` в `creatures.rs`). При переносе
// объявления в `world.rs` (`mod hero_retreat;`) удалить `#[path]` и эту
// строку; импорты в `hero_retreat.rs` от места объявления не зависят.
#[path = "hero_retreat.rs"]
mod hero_retreat;

const JOB_PICK_INTERVAL: f64 = 5.0;
const IDLE_RECHECK_INTERVAL: f32 = 5.0;
/// `CreatureController.HERO_IDLE_TICKS`: герой пересматривает `IDLE` через
/// 12 тактов, остальные — через 5 секунд (`COMBAT_PIT` — 4 секунды, этой
/// арены в Rust нет).
const HERO_IDLE_TICKS: f32 = 12.0;
const WANDER_RADIUS: u16 = 10;

/// Перенесённые состояния `CreatureState` существа, которое не рабочий.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiState {
    Idle,
    Work,
    /// `HERO_RECUPERATING`: раненый герой отступает в Логово героев и
    /// бродит по своей земле до полного здоровья (`hero_retreat.rs`).
    /// Стоит сразу после `Work`, чтобы не конфликтовать с вариантами в
    /// конце перечисления у других агентов.
    HeroRecuperating,
    Eating,
    Sleeping,
    /// `FIGHT`.
    Fight,
    /// `FLEE`.
    Flee,
    /// `BACK_OFF`: напуганный боец отходит от цели.
    BackOff,
    /// `MELEE_ATTACK`: замах и удар ближнего боя.
    MeleeAttack,
    /// `TELLING_OFF`: существо отчитывает мешающего работать в Библиотеке
    /// или на Тренировке.
    TellingOff,
    /// `CALL_TO_ARMS`: существо идёт к знамени Призыва к оружию.
    CallToArms,
    /// `STUNNED`: заморожено (`FreezeSystem`) — стоит до оттаивания.
    Stunned,
    /// `CHICKEN`: заклинание Chicken — клюёт землю до `chicken_end`.
    Chicken,
    /// `CELEBRATING`: крупный победитель Казино празднует 10 секунд.
    Celebrating,
    /// `DANCING`: существо танцует в диско-Казино.
    Dancing,
    /// `CAST_SPELL`: существо творит заклинание (`creature_spells.rs`).
    CastSpell,
}

#[derive(Debug, Clone, Copy)]
pub struct ResearchWork {
    pub room_index: u32,
    /// Тайл мебели, от которого выбирается ближайшее место для созданной книги.
    pub furniture_tile: Point,
    pub destination: Point,
    pub position: PlanePoint,
    pub face: Point,
    /// `None` в пути, `Some(0)` в первый такт исполнения.
    pub elapsed: Option<f32>,
    rounds: u32,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn distance(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

fn research_round_seconds(creature: &Creature) -> f64 {
    animation_seconds(creature, animation_type::RESEARCHING)
}

impl World {
    pub fn logic_ticks_per_second(&self) -> u16 {
        self.ticks_per_sec.max(1)
    }

    /// Порт `GameTimeController.processTick` в списке систем `GameController`:
    /// время игры растёт до систем такта, каждая видит уже новое значение.
    pub(crate) fn advance_logic_time(&mut self, tpf: f32) {
        self.game_time += f64::from(tpf);
        self.logic_tick = self.logic_tick.wrapping_add(1);
    }

    /// Порт `getGameTime`.
    pub fn game_time(&self) -> f64 {
        self.game_time
    }

    pub(crate) fn tick_level_logic(&mut self, kwd: &KwdFile, time: f64, tpf: f32, rng: &mut JavaRandom) {
        self.advance_logic_time(tpf);
        // GameLoopManager: DecaySystem — первая система такта, за ней
        // WoodenBridgeDecaySystem (GameLoopManager.java:129-132).
        self.tick_decay(kwd);
        self.tick_wooden_bridge_decay(kwd);
        // GameLoopManager: TremorSystem третья, после Decay-систем; тревоги
        // снимает DecaySystem выше по тому же сроку.
        self.tick_alarms();
        self.tick_tremors(kwd, rng);
        self.research_only = false;
        self.begin_navigation_tick();
        self.begin_gold_lookup_tick();
        self.refresh_eat_locations();
        // GameLoopManager: CreatureExperienceSystem идёт после DecaySystem,
        // WoodenBridgeDecaySystem и TremorSystem, до CreatureSleepSystem
        self.tick_creature_experience(kwd, tpf);
        // GameLoopManager: CreatureSleepSystem идёт до PlayerSpellbookSystem
        self.tick_sleep(kwd, time);
        // CreatureMoodSystem идёт сразу после CreatureSleepSystem
        self.tick_mood(kwd, time, tpf);
        // GameLoopManager: CreatureDisturbanceSystem между CreatureMoodSystem
        // и PayDaySystem
        self.tick_disturbance(kwd, time, tpf, rng);
        // PayDaySystem идёт после CreatureSleepSystem и до PlayerSpellbookSystem
        self.tick_pay_day(kwd, time);
        // SlapSystem: после PayDaySystem и до HealthSystem.
        self.tick_slap(kwd, tpf);
        // HealthSystem идёт после PayDaySystem и до PlayerSpellbookSystem
        self.tick_health(kwd, time, tpf);
        // GameLoopManager: InfernoSystem сразу после HealthSystem.
        self.tick_infernos(kwd);
        // GameLoopManager: KeeperDefeatSystem после HealthSystem и до DeathSystem.
        self.tick_defeat(kwd, time);
        // GameLoopManager: DeathSystem после HealthSystem.
        self.tick_death(kwd, tpf);
        // GameLoopManager: GraveyardSystem идёт сразу после DeathSystem
        // (GameLoopManager.java:156-158) и до остальных систем такта.
        self.tick_graveyard(kwd);
        self.tick_stored_books();
        // GameLoopManager: PlayerManufactureSystem идёт перед
        // CreatureSpawnSystem; заказы нужны существам в этом же такте.
        self.tick_manufacture(kwd, tpf);
        // GameLoopManager: CreatureSpawnSystem идёт перед ChickenSpawnSystem.
        self.tick_creature_spawn(kwd, rng);
        // GameLoopManager: ChickenSpawnSystem идёт до CreatureAiSystem
        self.tick_chicken_spawn(kwd, time, tpf, rng);
        // GameLoopManager: ManaCalculatorLogic между ChickenSpawnSystem и
        // PossessedSystem/CreatureAiSystem
        self.tick_mana(kwd, tpf);
        // GameLoopManager: SummonedReaperSystem после PossessedSystem и перед
        // CreatureAiSystem; мана Жнеца уже учтена на этом такте (C17).
        self.tick_summoned_reapers(kwd, time);
        // GameLoopManager: CallToArmsSystem после ManaCalculatorLogic и
        // перед CreatureAiSystem.
        self.tick_call_to_arms(kwd, time, rng);
        let mut unemployed = Vec::new();
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            if self.creatures[index].worker {
                if let Some(request) = self.tick_digger(kwd, id, time, tpf, rng) {
                    unemployed.push((id, request));
                }
            } else {
                self.tick_researcher(kwd, id, time, tpf, rng);
            }
        }
        // GameLoopManager: CasinoSystem после CreatureAiSystem.
        self.tick_casino(kwd, tpf, rng);
        // GameLoopManager: ChickenAiSystem после CreatureAiSystem, до TaskManager
        self.tick_chicken_ai(kwd, time, rng);
        // GameLoopManager: TrainingDummySystem после ChickenAiSystem.
        self.tick_training_dummy(kwd, time);
        // GameLoopManager: BattleSystem после DoorViewSystem.
        self.tick_battles(time);
        // GameLoopManager: SpinSystem после BattleSystem.
        self.tick_spin();
        // GameLoopManager: KeeperAiSystem после SpellSystem/ShotSystem
        // по списку систем; здесь — после битв и вращения.
        self.tick_keeper_ai(kwd, rng);
        // GameLoopManager: LooseObjectSystem после ChickenAiSystem, до TaskManager
        self.tick_loose_objects(kwd);
        // GameLoopManager: HaulingSystem сразу после LooseObjectSystem.
        self.tick_hauling();
        // PrisonOvercrowdingSystem и регистрация брошенных пленников:
        // в оригинале — отдельный такт после HaulingSystem по списку
        // систем (бросок делается при вселении в `store_prisoner`).
        self.tick_prisons(kwd);
        // GameLoopManager: CreatureTorturingSystem после PrisonOvercrowdingSystem.
        self.tick_torturing(kwd, tpf);
        // SacrificeController: жертвы, брошенные в бассейн Храма.
        self.tick_sacrifice(kwd);
        self.assign_diggers(kwd, unemployed, time, rng);
        // GameLoopManager: TrapSystem и ShotSystem после TaskManager;
        // FreezeSystem — между ними.
        self.tick_traps(kwd, time);
        self.tick_freeze(time);
        self.tick_shots(kwd, tpf);
        // Порт `FogOfWarController.processTick`: обновление из наблюдателей.
        self.update_fog_of_war(kwd, tpf);
    }

    /// Подмножество GameLoopManager: книги, затем задания существ с отдельным
    /// тактом руления. Книга, созданная в этом такте, учитывается в следующем.
    /// Усталость, оплата и конкурирующие профессии сюда не входят, задач
    /// логова и сна нет.
    pub fn tick_research_logic(
        &mut self,
        kwd: &KwdFile,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
    ) {
        self.advance_logic_time(tpf);
        self.research_only = true;
        self.begin_navigation_tick();
        self.begin_gold_lookup_tick();
        self.tick_stored_books();
        // Как InstalledResearchProbe: тикают только существа хранителей,
        // которые любят исследование.
        for index in 0..self.creatures.len() {
            let creature = &self.creatures[index];
            let prefers_research = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
                .is_some_and(|def| def.happy_jobs.iter().any(|job| job.job_type == job_type::RESEARCH));
            if i16::from(creature.owner_id) >= KEEPER1_ID && prefers_research {
                self.tick_researcher(kwd, WorldCreatureId(index), time, tpf, rng);
            }
        }
    }

    /// `CreatureController.processTick` для существа, которое не рабочий:
    /// `initState`, таймер неподвижности, таймер задачи, `stateMachine.update`
    /// и запись `CreatureAi` с временем входа в новое состояние.
    pub(super) fn tick_researcher(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
    ) {
        let creature = &self.creatures[id.0];
        if creature.worker {
            return;
        }
        if creature.condition != CreatureCondition::Mobile {
            if creature.research_work.is_some()
                || creature.train_work.is_some()
                || creature.manufacture_work.is_some()
                || creature.gamble_work.is_some()
                || creature.collect_work.is_some()
                || creature.torture_work.is_some()
                || creature.pray_work.is_some()
            {
                self.end_research_work(id);
            }
            return;
        }
        let Some(def) = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
        else {
            return;
        };

        // processTick: падающее существо (CreatureFall) дальше не обрабатывается
        if creature.falling {
            return;
        }
        // `startPossession` снимает `CreatureAi`: вселённое существо ИИ
        // не тикает, им управляет только намерение хранителя.
        if creature.possessed_movement.is_some() {
            return;
        }
        // `FreezeSystem`: замороженное существо стоит в `STUNNED`.
        if creature.frozen.is_some() {
            return;
        }
        // `SummonedReaperSystem.leave` удалил `CreatureAi`: уходящий Жнец
        // ничего не решает и не ходит до удаления (C17).
        if creature
            .summoned_reaper
            .is_some_and(|reaper| reaper.is_leaving())
        {
            return;
        }
        // Задача героя `SEND_TO_ACTION_POINT`/`WAIT` ведётся до автомата
        // (`hero_parties.rs`): маршрут к точке действия и переход в `WAIT`
        // по прибытии. У прочих существ вид `NONE` — метод выходит сразу.
        if matches!(
            self.creatures[id.0].hero_objective_kind,
            objective::SEND_TO_ACTION_POINT
                | objective::WAIT
                | objective::STEAL_GOLD
                | objective::KILL_CREATURES
                | objective::DESTROY_ROOMS
                | objective::DESTROY_WALLS
                | objective::STEAL_SPELLS
                | objective::STEAL_MAFUFACTURE_CRATES
                | objective::JAIL_BREAK
                | objective::KILL_PLAYER
        ) {
            self.hero_objective_update(kwd, id, time);
        }
        if self.creatures[id.0].ai_state.is_none() {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
        let creature = &mut self.creatures[id.0];
        creature.motionless = if creature.navigation().is_none() {
            creature.motionless + tpf
        } else {
            0.0
        };
        if let Some(elapsed) = creature.research_work.as_mut().and_then(|w| w.elapsed.as_mut()) {
            *elapsed += tpf;
        }
        if let Some(elapsed) =
            creature.manufacture_work.as_mut().and_then(|w| w.elapsed.as_mut())
        {
            *elapsed += tpf;
        }
        if let Some(work) = creature.mood_work.as_mut().filter(|work| work.started) {
            work.duration += tpf;
        }
        if let Some(work) = creature.pray_work.as_mut().filter(|work| work.started) {
            work.duration += tpf;
        }
        if let Some(feet) = position_tile(creature.pose.position) {
            self.pick_up_loose_gold(kwd, id, feet);
        }
        // Удар по двери идёт через тот же `MeleeAttack`, что и бой с
        // существом, и повторяется по перезарядке.
        self.update_door_attack(id, time);
        match self.creatures[id.0].ai_state {
            Some(AiState::Work) => self.work_update(kwd, id, def, time, rng),
            Some(AiState::HeroRecuperating) => {
                self.hero_recuperating_update(kwd, id, def, time, rng)
            }
            Some(AiState::Eating) => self.eating_update(kwd, id, def, time, rng),
            Some(AiState::Sleeping) => self.sleeping_update(kwd, id, def, time, rng),
            Some(AiState::Fight) => self.fight_update(kwd, id, def, time, rng),
            Some(AiState::Flee) => self.flee_update(kwd, id, def, time, rng),
            Some(AiState::BackOff) => self.back_off_update(kwd, id, def, time, rng),
            Some(AiState::MeleeAttack) => self.melee_attack_update(kwd, id, def, time, rng),
            Some(AiState::TellingOff) => self.telling_off_update(kwd, id, def, time, rng),
            Some(AiState::CallToArms) => {
                self.call_to_arms_update(kwd, id, def, time, rng)
            }
            Some(AiState::Chicken) => self.chicken_update(kwd, id, def, time, rng),
            Some(AiState::Celebrating) => self.celebrating_update(kwd, id, def, time, rng),
            Some(AiState::Dancing) => self.dancing_update(kwd, id, def, time, rng),
            Some(AiState::CastSpell) => self.cast_spell_update(kwd, id, def, time, rng),
            _ => self.idle_update(kwd, id, def, time, rng),
        }
        // Состояние сверяется только в конце такта: смены внутри такта
        // не сдвигают время входа, если итог тот же.
        let creature = &mut self.creatures[id.0];
        if creature.recorded_state != creature.ai_state {
            creature.recorded_state = creature.ai_state;
            creature.state_started_at = time;
        }
    }

    /// `StateMachine.changeState`: `exit` прежнего состояния, затем `enter` нового.
    pub(super) fn change_state(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        state: AiState,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        // `DefaultStateMachine.changeState` (gdx-ai 1.8.2) не сравнивает
        // состояния: всегда `exit`, смена, `enter`. Поэтому `IDLE -> IDLE`
        // перезаходит и повторно ищет работу — на этом держится
        // `convertCreature` (`sleep-convert` в `lair_parity`).
        let creature = &mut self.creatures[id.0];
        // `CAST_SPELL.exit`: отмена невыпущенного выстрела (`cancelCastShot`);
        // в `exit_state` (`health.rs`) этого состояния пока нет.
        if creature.ai_state == Some(AiState::CastSpell) && state != AiState::CastSpell {
            creature.cast_pending = None;
        }
        creature.exit_state();
        creature.ai_state = Some(state);
        match state {
            AiState::Idle => self.idle_enter(kwd, id, def, time, rng),
            AiState::Work => self.navigate_to_assigned_task(kwd, id, time, rng),
            // HERO_RECUPERATING.enter пуст: навигацию к Логову героев уже
            // создал `withdrawToHeroLair` (`hero_retreat.rs`).
            AiState::HeroRecuperating => {}
            AiState::Eating | AiState::Sleeping | AiState::MeleeAttack => {}
            // TELLING_OFF.enter пуст
            AiState::TellingOff => {}
            // FIGHT.enter и CALL_TO_ARMS.enter: unassingCurrentTask
            AiState::Fight | AiState::CallToArms => self.creatures[id.0].clear_tasks(),
            // FLEE.enter: unassingCurrentTask и бегство
            AiState::Flee => {
                self.creatures[id.0].clear_tasks();
                self.flee(kwd, id, time, rng);
            }
            AiState::BackOff => self.start_back_off(kwd, id, time),
            // STUNNED.enter пуст: заморозка уже сняла задачи и остановку.
            AiState::Stunned => {}
            // CELEBRATING.enter пуст.
            AiState::Celebrating => {}
            // DANCING.enter пуст.
            AiState::Dancing => {}
            // CAST_SPELL.enter пуст; выстрел выпускает `cast_spell_update`.
            AiState::CastSpell => {}
            // CHICKEN.enter: задачи сняты и задана точка клевания.
            AiState::Chicken => {}
        }
    }

    /// `navigateToAssignedTask` для перенесённых задач не-рабочего.
    fn navigate_to_assigned_task(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, rng: &mut JavaRandom) {
        let creature = &self.creatures[id.0];
        if let Some(task) = creature.research_work {
            self.navigate_researcher(kwd, id, task, time);
        } else if let Some(task) = creature.train_work {
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.dummy_tile),
                Some(task.position),
                Some(task.dummy_tile),
                time,
            );
        } else if let Some(task) = creature.manufacture_work {
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.bench_tile),
                Some(task.position),
                Some(task.face),
                time,
            );
        } else if let Some(task) = creature.gamble_work {
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.furniture_tile),
                Some(task.position),
                Some(task.face),
                time,
            );
        } else if let Some(task) = creature.collect_work {
            self.navigate_creature_to_work(kwd, id, center(task.tile), None, Some(task.tile), time);
        } else if let Some(task) = creature.torture_work {
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.device_tile),
                Some(task.position),
                Some(task.face),
                time,
            );
        } else if let Some(task) = creature.pray_work {
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.tile),
                Some(task.position),
                Some(task.face),
                time,
            );
        } else if let Some(work) = creature.eat_work {
            self.navigate_to_food(kwd, id, work, time);
        } else if let Some(work) = creature.lair_work {
            self.navigate_to_lair_work(kwd, id, work, time);
        } else if creature.pay_work.is_some() {
            self.navigate_to_pay(kwd, id, time, rng);
        } else if let Some(work) = creature.mood_work {
            self.navigate_to_mood_work(kwd, id, work, time);
        }
    }

    /// `IDLE.enter`.
    fn idle_enter(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        // `IDLE.enter`: вражеская дверь на соседнем тайле (C18).
        if self.attack_adjacent_door(kwd, id, def, time) {
            return;
        }
        // unassingCurrentTask снимает задачу, но оставляет начатый путь
        self.creatures[id.0].clear_tasks();
        if !self.find_stuff_to_do(kwd, id, def, time, rng) {
            self.wander(kwd, id, time, rng);
        }
    }

    /// `isTimeToReEvaluate`: герой — `HERO_IDLE_TICKS / ticksPerSec`, остальные
    /// — 5 секунд. У `COMBAT_PIT` в оригинале 4 секунды, но этой арены в Rust
    /// нет. Вызывается только из `IDLE.update`, поэтому текущее состояние —
    /// `IDLE`.
    pub(super) fn idle_recheck_interval(&self, id: WorldCreatureId) -> f32 {
        if i16::from(self.creatures[id.0].owner_id) == GOOD_PLAYER_ID {
            HERO_IDLE_TICKS / f32::from(self.logic_ticks_per_second())
        } else {
            IDLE_RECHECK_INTERVAL
        }
    }

    /// `CHICKEN.update`: по истечении срока — обратно в себя (`IDLE`);
    /// пока стоит — клюёт землю (случайная точка поблизости).
    fn chicken_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let expired = self.creatures[id.0].chicken_end.is_some_and(|end| time >= end);
        if expired {
            self.creatures[id.0].chicken_end = None;
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        if self.creatures[id.0].navigation().is_none() {
            self.navigate_to_random_point(kwd, id, time, rng);
        }
    }

    /// `IDLE.update`: ловушки и двери врага сюда пока не входят.
    fn idle_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        // `IDLE.update`: вражеская дверь на соседнем тайле (C18).
        if self.attack_adjacent_door(kwd, id, def, time) {
            return;
        }
        // Голод проверяется каждый такт, а не только при пересмотре
        if self.is_hungry(kwd, id, time) && self.go_to_eat(kwd, id, time) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return;
        }
        // Затем жалованье, тоже каждый такт
        if self.go_to_collect_pay(kwd, id, time, rng) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return;
        }
        if self.creatures[id.0].motionless >= self.idle_recheck_interval(id) {
            self.creatures[id.0].motionless = 0.0;
            if !self.find_stuff_to_do(kwd, id, def, time, rng) && self.creatures[id.0].navigation().is_none() {
                self.wander(kwd, id, time, rng);
            }
        }
    }

    /// `findStuffToDo` → `findWork`: из профессий перенесены исследование и
    /// (после гнева без работы) тренировка. Другие любимые работы и Казино
    /// не перенесены и считаются недоступными.
    /// Возвращает `foundWork`. Порядок нужд: цель героя (`KILL_PLAYER`),
    /// логово, сон, голод, жалованье. Отряд и прочие цели героя в оригинале
    /// идут раньше логова, золото рабочих и Казино — после жалованья; они
    /// пока не перенесены.
    fn find_stuff_to_do(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) -> bool {
        // Цель KILL_PLAYER у взбунтовавшегося: задача KillPlayer к Сердцу
        // хранителя-цели
        if self.follow_objective(kwd, id) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        if self.needs_lair(def, id) && !self.has_lair(id) && self.find_lair(kwd, id, rng) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        if self.has_lair(id) && self.is_need_for_sleep(def, id) && self.go_to_sleep(kwd, id, time) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        if self.is_hungry(kwd, id, time) && self.go_to_eat(kwd, id, time) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        if self.go_to_collect_pay(kwd, id, time, rng) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        // Сбор выигрыша Казино (`collectWinnings` в findStuffToDo).
        if self.try_collect_winnings(kwd, id, time, rng) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        // Танец в своём диско-Казино (`goToDisco` в findStuffToDo).
        if self.go_to_disco(kwd, id, rng) {
            self.change_state(kwd, id, def, AiState::Dancing, time, rng);
            return true;
        }
        // findWork: у нейтральных и героев своих работ нет
        let creature = &self.creatures[id.0];
        if i16::from(creature.owner_id) < KEEPER1_ID {
            return false;
        }
        // Недовольное существо раньше любимых работ ищет работу настроения
        if self.find_mood_job(kwd, id, def, time, rng) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        let creature = &self.creatures[id.0];
        let picked_lately = creature.research_job_picked_at.is_some_and(|last| time - last < JOB_PICK_INTERVAL);
        if def.happy_jobs.iter().any(|job| job.job_type == job_type::RESEARCH)
            && self.try_pick_research(kwd, id, def, time, rng)
        {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        if def.happy_jobs.iter().any(|job| job.job_type == job_type::MANUFACTURE)
            && self.try_assign_manufacture(kwd, id, def, time, rng)
        {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        if def.happy_jobs.iter().any(|job| job.job_type == job_type::TORTURE)
            && self.try_assign_torture(kwd, id, def, time, rng)
        {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        if def.happy_jobs.iter().any(|job| job.job_type == job_type::PRAY)
            && self.try_assign_pray(kwd, id, def, time, rng)
        {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        // Не нашедшее работы существо гневается, если не брало работу последние 5 секунд
        if !picked_lately {
            self.add_no_work_anger(def, id);
        }
        // Дальше — Тренировка, если вид не относится к `NOT_TRAIN_WHEN_IDLE`
        // (`findWork` в оригинале; Казино идёт после неё).
        if !def.has_flag(creature_flag::NOT_TRAIN_WHEN_IDLE)
            && self.try_assign_train(kwd, id, time, rng)
        {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        // Казино — запасной вариант, когда своих работ не нашлось
        // (`goGambling` в findStuffToDo).
        if self.go_gambling(kwd, id, def, time, rng) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return true;
        }
        false
    }

    /// `IDLE.wander` → `navigateToRandomPoint`: случайный доступный тайл в
    /// радиусе 10. Герой стоит на месте. Дверь врага на пути (`attackDoor`)
    /// пока не перенесена: такое существо остаётся без пути.
    pub(super) fn wander(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, rng: &mut JavaRandom) {
        if i16::from(self.creatures[id.0].owner_id) == GOOD_PLAYER_ID {
            return;
        }
        self.navigate_to_random_point(kwd, id, time, rng);
    }

    /// `navigateToRandomPoint`.
    pub(super) fn navigate_to_random_point(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, rng: &mut JavaRandom) {
        let creature = &self.creatures[id.0];
        let Some(start) = position_tile(creature.pose.position) else { return };
        let destination = PathFinder::new(self, kwd, self.creature_agent(kwd, creature))
            .find_random_accessible_tile(start, WANDER_RADIUS, rng);
        if let Some(target) = destination {
            let request = RouteRequest { target, face: None, work_position: None };
            self.navigate_creature(kwd, id, request, time);
        }
    }

    /// `WORK.update`: из прерываний перенесены голод, сон и жалованье.
    fn work_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        if let Some(work) = self.creatures[id.0].eat_work {
            self.eat_work_update(kwd, id, def, work, time, rng);
            return;
        }
        if let Some(work) = self.creatures[id.0].lair_work {
            self.lair_work_update(kwd, id, def, work, time, rng);
            return;
        }
        if let Some(work) = self.creatures[id.0].pay_work {
            self.pay_work_update(kwd, id, def, work, time, rng);
            return;
        }
        if let Some(work) = self.creatures[id.0].mood_work {
            self.mood_work_update(kwd, id, def, work, time, rng);
            return;
        }
        // `CollectWinnings` не входит в прерываемые голодом/сном/
        // жалованьем (`WORK.update` в оригинале).
        if self.creatures[id.0].collect_work.is_some() {
            self.collect_work_update(kwd, id, def, time, rng);
            return;
        }
        // `Torture` тоже вне прерываемого списка.
        if self.creatures[id.0].torture_work.is_some() {
            self.torture_work_update(kwd, id, def, time, rng);
            return;
        }
        // Исследование, тренировка, мастерская, молитва и азартные игры
        // прерываются голодом, затем усталостью, затем жалованьем, в том
        // числе по пути к месту. Новая задача заменила их, состояние
        // остаётся WORK.
        if (self.creatures[id.0].research_work.is_some()
            || self.creatures[id.0].train_work.is_some()
            || self.creatures[id.0].manufacture_work.is_some()
            || self.creatures[id.0].pray_work.is_some()
            || self.creatures[id.0].gamble_work.is_some())
            && ((self.is_hungry(kwd, id, time) && self.go_to_eat(kwd, id, time))
                || (self.has_lair(id) && self.is_need_for_sleep(def, id) && self.go_to_sleep(kwd, id, time))
                || self.go_to_collect_pay(kwd, id, time, rng))
        {
            // `setAssignedTask` снимает прежнюю задачу; назначения еды,
            // сна и жалованья молитву сами не снимают.
            self.creatures[id.0].pray_work = None;
            self.navigate_to_assigned_task(kwd, id, time, rng);
            return;
        }
        if self.creatures[id.0].train_work.is_some() {
            self.train_work_update(kwd, id, def, time, rng);
            return;
        }
        if self.creatures[id.0].manufacture_work.is_some() {
            self.manufacture_work_update(kwd, id, def, time, rng);
            return;
        }
        if self.creatures[id.0].gamble_work.is_some() {
            self.gamble_work_update(kwd, id, def, time, rng);
            return;
        }
        if self.creatures[id.0].pray_work.is_some() {
            self.pray_work_update(kwd, id, def, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        let Some(mut task) = creature.research_work.filter(|task| {
            self.valid_research_room(task.room_index, owner)
                && self.tile(task.furniture_tile.0, task.furniture_tile.1).and_then(|t| t.room_id)
                    == Some(task.room_index)
        }) else {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        };

        let at_target = creature.is_at_work_target(center(task.destination), task.position);
        let stopped = creature.navigation().is_none();
        // `getResearchPerTick`: бонус шлепка на первом такте секунды (C8).
        let points = self.research_per_tick_for(kwd, id, time);
        if at_target {
            let duration = task.elapsed.unwrap_or(0.0);
            let round_time = research_round_seconds(def);
            if round_time > 0.0 && f64::from(duration) >= f64::from(task.rounds) * round_time {
                if let Some(tile) = self.free_research_spot(kwd, id, task.room_index) {
                    let rounds = 7 + rng.next_int(7);
                    self.creatures[id.0].research_work =
                        Some(self.make_research_work(kwd, def, task.room_index, tile, rounds, rng));
                    // assignFreeRoomTask подменяет назначение, но не ставит
                    // Navigation до следующего обновления WORK.
                    return;
                }
            }
            task.elapsed = Some(duration);
            self.creatures[id.0].research_work = Some(task);
            self.tick_library_research(task.furniture_tile, owner, points);
        } else if stopped {
            self.navigate_researcher(kwd, id, task, time);
        }
    }

    /// `TELLING_OFF.update`: отчитав мешающего, существо возвращается в `IDLE`,
    /// когда с начала удара прошёл круг анимации `MELEE_ATTACK`
    /// (`CreatureController.isStateTimeExceeded`).
    pub(super) fn telling_off_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if animation_seconds(def, animation_type::MELEE_ATTACK) >= time - self.creatures[id.0].state_started_at {
            return;
        }
        self.change_state(kwd, id, def, AiState::Idle, time, rng);
    }

    fn end_research_work(&mut self, id: WorldCreatureId) {
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.ai_state = None;
        creature.stop_navigation();
    }

    fn try_pick_research(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if creature
            .research_job_picked_at
            .is_some_and(|last| time - last < JOB_PICK_INTERVAL)
        {
            return false;
        }
        // findWork сперва вызывает isTaskAvailable (создаёт пробный Research),
        // затем assignTask (новый выбор места и новый бросок числа раундов).
        let Some((room, _)) = self.closest_research_spot(kwd, id, rng) else {
            // `assignClosestRoomTask(RESEARCHER)`: комнат нет — просьба.
            if self.room_type_count(creature.owner_id, 6) == 0 {
                let owner = creature.owner_id;
                self.publish_room_wanted(owner, super::keeper_ai::WANTED_RESEARCHER);
            }
            return false;
        };
        rng.next_int(7);
        if !self.valid_research_room(room, creature.owner_id) {
            return false;
        }
        // chooseOnWeight по доступным любимым работам
        self.choose_on_weight();
        let Some((room, tile)) = self.closest_research_spot(kwd, id, rng) else {
            return false;
        };
        let rounds = 7 + rng.next_int(7);
        let task = self.make_research_work(kwd, def, room, tile, rounds, rng);
        self.creatures[id.0].research_work = Some(task);
        self.creatures[id.0].train_work = None;
        self.creatures[id.0].training_task = false;
        self.creatures[id.0].training_started = false;
        self.creatures[id.0].manufacture_work = None;
        self.creatures[id.0].haul_work = None;
        self.creatures[id.0].gamble_work = None;
        self.creatures[id.0].collect_work = None;
        self.creatures[id.0].torture_work = None;
        self.creatures[id.0].pray_work = None;
        self.creatures[id.0].lair_work = None;
        self.creatures[id.0].pay_work = None;
        self.creatures[id.0].mood_work = None;
        self.creatures[id.0].research_job_picked_at = Some(time);
        true
    }

    /// `assignTask(RESEARCH)` из работы настроения: `assignClosestRoomTask`
    /// без пробного `isTaskAvailable` (сценарии `mjob-lib-*`).
    pub(super) fn assign_research_task(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        rng: &mut JavaRandom,
    ) -> bool {
        let Some((room, tile)) = self.closest_research_spot(kwd, id, rng) else {
            return false;
        };
        let rounds = 7 + rng.next_int(7);
        let task = self.make_research_work(kwd, def, room, tile, rounds, rng);
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.research_work = Some(task);
        true
    }

    fn navigate_researcher(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        task: ResearchWork,
        time: f64,
    ) {
        self.navigate_creature_to_work(
            kwd,
            id,
            center(task.destination),
            Some(task.position),
            Some(task.face),
            time,
        );
    }

    fn valid_research_room(&self, room: u32, owner: u8) -> bool {
        let room_state = &self.rooms[room as usize];
        room_state.owner_id == owner
            && !room_state.destroyed
            && self
                .libraries
                .get(&room)
                .is_some_and(|lib| lib.used_capacity() < lib.max_capacity())
            && self
                .keeper(owner)
                .and_then(|keeper| keeper.current_research())
                .is_some()
    }

    fn reservations(&self, room: u32) -> Vec<Point> {
        self.creatures
            .iter()
            .filter_map(|c| {
                c.research_work
                    .filter(|work| work.room_index == room)
                    .map(|work| work.furniture_tile)
            })
            .collect()
    }

    fn closest_research_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));

        // Как TreeMap в TaskManager: более поздняя комната на той же дистанции заменяет предыдущую.
        let mut rooms = BTreeMap::new();
        for (&index, lib) in &self.libraries {
            let room = &self.rooms[index as usize];
            if room.owner_id != creature.owner_id
                || room.destroyed
                || lib.researcher_capacity() == 0
            {
                continue;
            }
            if let Some(nearest) = room
                .coordinates
                .iter()
                .map(|&tile| distance(start, tile))
                .min()
            {
                rooms.insert(nearest, index);
            }
        }
        for index in rooms.into_values() {
            let lib = &self.libraries[&index];
            let reserved = self.reservations(index);
            let mut spots: Vec<_> = lib
                .research_furniture()
                .map(|(tile, _, _)| tile)
                .filter(|&tile| room_accessible(self, kwd, None, tile, index))
                .collect();
            let free: Vec<_> = spots
                .iter()
                .copied()
                .filter(|tile| !reserved.contains(tile))
                .collect();
            if !free.is_empty() || reserved.len() >= lib.researcher_capacity() {
                spots = free;
            }
            let chosen = match spots.as_slice() {
                [] => continue,
                [only] => *only,
                _ => spots[rng.next_int(spots.len() as u32) as usize],
            };
            // Java пробует одну случайную мебель на комнату, а не все точки.
            if pathfinder.is_reachable(start, chosen) {
                return Some((index, chosen));
            }
        }
        None
    }

    fn free_research_spot(&self, kwd: &KwdFile, id: WorldCreatureId, room: u32) -> Option<Point> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let reserved = self.reservations(room);
        let target = self.libraries[&room]
            .research_furniture()
            .map(|(tile, _, _)| tile)
            .filter(|tile| {
                !reserved.contains(tile) && room_accessible(self, kwd, None, *tile, room)
            })
            .min_by_key(|&tile| distance(start, tile))?;
        PathFinder::new(self, kwd, self.creature_agent(kwd, creature))
            .is_reachable(start, target)
            .then_some(target)
    }

    fn make_research_work(
        &self,
        kwd: &KwdFile,
        def: &Creature,
        room_index: u32,
        tile: Point,
        rounds: u32,
        rng: &mut JavaRandom,
    ) -> ResearchWork {
        let origin = center(tile);
        let mut position = origin;
        let mut face = tile;
        if let Some((object, on_wall)) = self.libraries[&room_index]
            .research_furniture()
            .find_map(|(at, id, on_wall)| (at == tile).then_some((self.object(id)?, on_wall)))
        {
            let [x, _, z] = object.position;
            if on_wall {
                // Настенная мебель сдвинута к стене по ровно одной оси.
                let dx = if x == origin[0] {
                    0
                } else {
                    (x - origin[0]).signum() as i32
                };
                let dz = if z == origin[1] {
                    0
                } else {
                    (z - origin[1]).signum() as i32
                };
                position = [origin[0] + dx as f32 * 0.25, origin[1] + dz as f32 * 0.25];
                face = offset(tile, dx, dz).unwrap_or(tile);
            } else {
                use std::f32::consts::PI;
                let mut angle = f32::from(tile.1 & 1) * PI;
                if get_tile_random((i32::from(tile.0), i32::from(tile.1)), 3) == 2
                    && rng.next_int(2) == 1
                {
                    angle += PI;
                }
                let width = kwd
                    .objects
                    .as_ref()
                    .and_then(|objects| objects.get(&object.object_id))
                    .map_or(0.0, |object| object.width);
                let distance = (width + def.attributes.width) * 0.5;
                position = [x + angle.sin() * distance, z - angle.cos() * distance];
            }
        }
        ResearchWork {
            room_index,
            furniture_tile: tile,
            destination: position_tile(position).unwrap_or(tile),
            position,
            face,
            elapsed: None,
            rounds,
        }
    }
}

/// Задача `RESEARCH` для сценарных тестов: `started` соответствует
/// `TaskComponent.taskStarted` (`Some` после первого такта исполнения).
#[cfg(test)]
pub(crate) fn test_research_work(started: bool) -> ResearchWork {
    ResearchWork {
        room_index: 0,
        furniture_tile: (0, 0),
        destination: (0, 0),
        position: [0.0, 0.0],
        face: (0, 0),
        elapsed: started.then_some(0.0),
        rounds: 1,
    }
}
