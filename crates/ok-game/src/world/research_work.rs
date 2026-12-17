//! `TaskManager`, `Research` и ветка WORK контроллера существа
//! (OpenKeeper, GPL-3.0-or-later). Пока подключена только профессия исследователя.

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::{animation_type, creature_flag, job_type, offset_type, Creature};
use ok_assets::kwd::things::objective;
use ok_assets::kwd::KwdFile;

use super::combat::java_distance;
use super::hunger::animation_seconds;
use super::surroundings::Sensed;
use super::{
    get_tile_random, CreatureCondition, World, WorldCreature, WorldCreatureId, NEUTRAL_PLAYER_ID,
};
use crate::keeper::{GOOD_PLAYER_ID, KEEPER1_ID};
use crate::movement::{distance_squared, position_tile, PlanePoint};
use crate::movement::RouteRequest;
use crate::navigation::{offset, room_accessible, JavaRandom, PathFinder, Point};

// `world/hero_retreat.rs` объявлен здесь, потому что `world.rs` принадлежит
// другому агенту (прецедент `possessed` в `creatures.rs`). При переносе
// объявления в `world.rs` (`mod hero_retreat;`) удалить `#[path]` и эту
// строку; импорты в `hero_retreat.rs` от места объявления не зависят.
#[path = "hero_retreat.rs"]
mod hero_retreat;

// `world/guard.rs` объявлен здесь по той же причине (`world.rs`
// принадлежит другому агенту); `GuardWork` нужен полям существа
// в `creatures.rs`, поэтому реэкспортируется на уровне модуля.
#[path = "guard.rs"]
pub(super) mod guard;
pub use guard::GuardWork;

const JOB_PICK_INTERVAL: f64 = 5.0;
const IDLE_RECHECK_INTERVAL: f32 = 5.0;
/// `CreatureController.HERO_IDLE_TICKS`: герой пересматривает `IDLE` через
/// 12 тактов, остальные — через 5 секунд (`COMBAT_PIT` — 4 секунды).
const HERO_IDLE_TICKS: f32 = 12.0;
const WANDER_RADIUS: u16 = 10;
/// `CreatureController.isTimeToReEvaluate` для `COMBAT_PIT`: боец Ямы
/// пересматривает место каждые 4 неподвижных секунды.
const COMBAT_PIT_RECHECK_INTERVAL: f32 = 4.0;
/// `TrapAttackTarget.WORKER_REACH`: рабочий идёт к ловушке врага,
/// только если она ближе корня из половины тайла: `(float) Math.sqrt(0.5)`.
const TRAP_WORKER_REACH: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// `TrapAttackTarget.JACK_IN_THE_BOX_ID`: никогда не цель.
const JACK_IN_THE_BOX_TRAP_ID: u8 = 16;
/// `ATTACK_WORK_MODIFIER` из `combat.rs` (приватная там): перезарядка
/// ближнего удара делится на 0.8 (`isAttackRecharged`).
const ATTACK_WORK_MODIFIER: f32 = 0.8;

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
    /// `ENTERING_DUNGEON`: анимация входа у портала до сдвига на
    /// `PORTAL_ENTRANCE` (`completeDungeonEntrance`).
    EnteringDungeon,
    /// `FOLLOW`: ведомый член партии держится рядом с лидером.
    Follow,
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
    /// `COMBAT_PIT`: боец Ямы ждёт соперника на месте боя.
    CombatPit,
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

impl WorldCreature {
    /// `CreatureController.isStateTimeExceeded` для `ENTERING_DUNGEON`
    /// (`getAnimationTime(ENTRANCE)`, строго меньше прошедшего) и
    /// `completeDungeonEntrance` (`CreatureController.java:287-298`):
    /// позиция += смещение `PORTAL_ENTRANCE` (x — `offset.x`, z —
    /// `offset.y`). Возвращает `true`, если вход завершён; сдвиг
    /// применяется ровно один раз — до смены состояния вызывающим.
    pub(super) fn try_complete_dungeon_entrance(&mut self, def: &Creature, time: f64) -> bool {
        if animation_seconds(def, animation_type::ENTRANCE) >= time - self.state_started_at {
            return false;
        }
        let offset = def.animation_offsets[offset_type::PORTAL_ENTRANCE as usize];
        self.pose.position[0] += offset[0];
        self.pose.position[1] += offset[1];
        true
    }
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

    pub(crate) fn tick_level_logic(
        &mut self,
        kwd: &KwdFile,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
        triggers: &mut crate::TriggerSystem,
    ) {
        // In Java the shared timer advances after sleep and ordinary triggers.
        // Leave the end-of-step clock in place; pass the prior snapshot only
        // to verified consumers rather than moving unrelated systems.
        let pre_controller_time = self.game_time;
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
        // TurncoatSystem идёт сразу после SlapSystem и до HealthSystem
        // (GameLoopManager.java:143-146).
        self.tick_turncoat();
        // HealthSystem идёт после PayDaySystem и до PlayerSpellbookSystem
        self.tick_health(kwd, time, tpf);
        // GameLoopManager: InfernoSystem сразу после HealthSystem.
        self.tick_infernos(kwd);
        // GameLoopManager:150–156 — до KeeperDefeatSystem и DeathSystem.
        self.tick_torturing(kwd, tpf);
        self.tick_prisons(kwd);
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
        // GameController.processTick: заявки стройки/продажи игрока
        // разбираются волнами в слоте GameController, после
        // PlayerManufactureSystem и до KeeperAiSystem.
        self.process_room_actions(kwd);
        // GameController: условия видят состояние до ИИ, спавна и начисления маны.
        triggers.tick_with_phase_time(kwd, self, time, pre_controller_time, tpf);
        // GameController: `EffectGeneratorsController` тикает в слоте
        // GameController, после триггеров и до PositionSystem
        // (GameController.java:175-176).
        self.tick_effect_generators(kwd);
        // GameLoopManager: KeeperAiSystem идёт после GameController и
        // перед CreatureSpawnSystem (строки 163-170 списка), до
        // ManaCalculatorLogic и такта существ.
        self.tick_keeper_ai(kwd);
        // GameLoopManager: CreatureSpawnSystem идёт перед ChickenSpawnSystem.
        self.tick_creature_spawn(kwd, rng);
        // GameLoopManager: ChickenSpawnSystem идёт до CreatureAiSystem
        self.tick_chicken_spawn(kwd, time, tpf, rng);
        // GameLoopManager: ManaCalculatorLogic между ChickenSpawnSystem и
        // PossessedSystem/CreatureAiSystem
        self.tick_mana(kwd, tpf);
        self.tick_possessed_logic(kwd, tpf);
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
        // CreatureAiSystem заканчивается `taskManager.processUnemployedWorkerQueue()`
        // (CreatureAiSystem.java:81-82): рабочий получает задачу до
        // CasinoSystem, ChickenAiSystem, BattleSystem и HaulingSystem этого
        // же такта, а не после них.
        self.assign_diggers(kwd, unemployed, time, rng);
        // GameLoopManager: CasinoSystem после CreatureAiSystem.
        self.tick_casino(kwd, tpf, rng);
        // GameLoopManager: ChickenAiSystem после CreatureAiSystem, до TaskManager
        self.tick_chicken_ai(kwd, time, rng);
        // GameLoopManager: TrainingDummySystem после ChickenAiSystem.
        self.tick_training_dummy(kwd, time);
        // GameLoopManager: CreatureViewSystem и DoorViewSystem между
        // TrainingDummySystem и BattleSystem (GameLoopManager.java:184-188).
        // Вид существ обновляет рендер, а двери открываются, пока на их
        // тайле стоит существо владельца, — это логическое состояние.
        self.tick_door_views(time);
        // GameLoopManager: BattleSystem после DoorViewSystem.
        self.tick_battles(time);
        // GameLoopManager: SpinSystem после BattleSystem.
        self.tick_spin();
        // GameLoopManager: LooseObjectSystem после ChickenAiSystem, до TaskManager
        self.tick_loose_objects(kwd);
        // GameLoopManager: HaulingSystem сразу после LooseObjectSystem.
        self.tick_hauling();
        // SacrificeController: жертвы, брошенные в бассейн Храма.
        self.tick_sacrifice(kwd);
        // GameLoopManager: SpecialIdleEffectSystem идёт после HaulingSystem
        // и до TrapSystem (GameLoopManager.java:192-193).
        self.tick_special_idle(kwd);
        // GameLoopManager: TrapSystem и ShotSystem после TaskManager;
        // FreezeSystem — между ними.
        self.tick_traps(kwd, time);
        self.tick_freeze(time);
        self.tick_shots(kwd, tpf);
        // GameLoopManager: OnFireSystem после ShotSystem и перед TaskManager
        // (GameLoopManager.java:197-199).
        self.tick_on_fire(kwd, rng);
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

    /// `CreatureState.ENTERING_DUNGEON.update`: по истечении анимации
    /// `ENTRANCE` — `completeDungeonEntrance` и `changeState(IDLE)`;
    /// запись `CreatureAi` — как в конце такта `tick_researcher`.
    fn entering_dungeon_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if !self.creatures[id.0].try_complete_dungeon_entrance(def, time) {
            return;
        }
        self.change_state(kwd, id, def, AiState::Idle, time, rng);
        let creature = &mut self.creatures[id.0];
        if creature.recorded_state != creature.ai_state {
            creature.recorded_state = creature.ai_state;
            creature.state_started_at = time;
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
        // `CreatureController.processTick`: снятие истёкшего `Armour`.
        // В такте это после `HealthSystem` и `InfernoSystem` (цикл
        // существ в `tick_level_logic` идёт позже них), поэтому броня
        // ещё действует против урона и адского огня этого такта.
        if self.creatures[id.0]
            .armour
            .is_some_and(|end| end <= time)
        {
            self.creatures[id.0].armour = None;
        }
        let creature = &self.creatures[id.0];
        if creature.worker {
            return;
        }
        // `putToKeeperHand` removes `CreatureAi`: a creature in hand has
        // no AI tick at all (the strip itself is in `creatures.rs`).
        if creature.hand_carried {
            return;
        }
        // An actor already put to bed runs SLEEPING even while Unconscious
        // is still present for the health and view systems (Java ECS).
        if creature.condition != CreatureCondition::Mobile && !creature.is_rescued_into_bed() {
            if creature.research_work.is_some()
                || creature.train_work.is_some()
                || creature.manufacture_work.is_some()
                || creature.gamble_work.is_some()
                || creature.collect_work.is_some()
                || creature.torture_work.is_some()
                || creature.pray_work.is_some()
                || creature.guard_work.is_some()
                || creature.eat_work.is_some()
                || creature.lair_work.is_some()
                || creature.pay_work.is_some()
                || creature.mood_work.is_some()
            {
                self.end_research_work(id);
            }
            // `processUnconscious`: `CreatureAi` пишется в состоянии на
            // момент выбытия, иначе настроение/сон видят старый `FIGHT`.
            let creature = &mut self.creatures[id.0];
            creature.recorded_state = creature.ai_state;
            return;
        }
        // Conscious captive: Java `IMPRISONED`/`TORTURED.update` is empty,
        // so no state update runs — including `shouldFleeOrAttack`, the
        // only caller of `checkSurroundings` in the original (conversion
        // of a captive itself is the prison/torture systems' work).
        if creature.imprisoned || creature.tortured_info.is_some() {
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
        // Лидер партии выбыл сам (`PartyController.checkPartyLeader`
        // при любом обращении к партии): преемник назначается здесь,
        // а ведомые проверяют то же в `FOLLOW.update`.
        if creature.is_leader
            && creature.hero_party_id != 0
            && creature.is_incapacitated()
        {
            let _ = self.hero_party_leader(id);
        }
        // Приземление: Java `CreatureFallSystem` входит в `IDLE` сменой
        // состояния; в рулении нет rng для `IDLE.enter`, поэтому вход
        // отложен флагом до этого такта (`creatures.rs`).
        if self.creatures[id.0].landed_pending_idle {
            self.creatures[id.0].landed_pending_idle = false;
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
        // `ENTERING_DUNGEON.update` пуст, кроме завершения входа: ни
        // работы, ни боя, ни окружения — только срок анимации `ENTRANCE`
        // и переход в `IDLE` (`entering_dungeon_update`).
        if self.creatures[id.0].ai_state == Some(AiState::EnteringDungeon) {
            self.entering_dungeon_update(kwd, id, def, time, rng);
            return;
        }
        // Задача героя `SEND_TO_ACTION_POINT`/`WAIT` ведётся до автомата
        // (`hero_parties.rs`): маршрут к точке действия и переход в `WAIT`
        // по прибытии. У прочих существ вид `NONE` — метод выходит сразу.
        // Ведомые партии задачу не исполняют (`FOLLOW`): цель копию
        // получает только лидер, преемник — при смене лидера. Одиночный
        // герой без партии задачу исполняет сам.
        let runs_hero_objective = {
            let creature = &self.creatures[id.0];
            creature.hero_party_id == 0 || creature.is_leader
        };
        if runs_hero_objective
            && matches!(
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
        if let Some(work) = creature.guard_work.as_mut().filter(|work| work.started) {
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
            Some(AiState::Follow) => self.follow_update(kwd, id, def, time, rng),
            Some(AiState::CombatPit) => self.combat_pit_update(kwd, id, def, time, rng),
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
        // `FOLLOW.exit`: сброс цели следования и остановка.
        if creature.ai_state == Some(AiState::Follow) && state != AiState::Follow {
            creature.follow_target = None;
            creature.stop_navigation();
        }
        // `SLEEPING.exit`: `stopRecuperating` возвращает кровать на вид
        // (`setLairVisible(true)`).
        let bed = (creature.ai_state == Some(AiState::Sleeping))
            .then(|| creature.sleep.and_then(|sleep| sleep.lair))
            .flatten();
        creature.exit_state();
        self.creatures[id.0].ai_state = Some(state);
        if let Some(bed) = bed {
            self.set_object_visible(bed, true);
        }
        match state {
            AiState::Idle => self.idle_enter(kwd, id, def, time, rng),
            AiState::Work => self.navigate_to_assigned_task(kwd, id, time, rng),
            // HERO_RECUPERATING.enter пуст: навигацию к Логову героев уже
            // создал `withdrawToHeroLair` (`hero_retreat.rs`).
            AiState::HeroRecuperating => {}
            // ENTERING_DUNGEON.enter пуст: состояние ставит спавн
            // портала, позицию двигает завершение входа.
            AiState::EnteringDungeon => {}
            // FOLLOW.enter пуст (цель ставит `findStuffToDo`).
            AiState::Follow => {}
            // COMBAT_PIT.enter/exit пусты в порте: задача уже снята
            // выходом прежнего состояния (`WORK.exit`/`FIGHT.enter`).
            AiState::CombatPit => {}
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
                None, // Pray наследует AbstractTask.isFaceTarget() == false
                time,
            );
        } else if let Some(task) = creature.guard_work {
            self.navigate_creature_to_work(kwd, id, center(task.post), None, Some(task.post), time);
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
        // `IDLE.enter`: боец Ямы уходит в `COMBAT_PIT` до всего прочего.
        // Сюда же сворачивает `FIGHT` без цели (`combat.rs` перенаправить
        // не может): `FIGHT.update` без цели меняет состояние на `IDLE`.
        if self.creatures[id.0].combat_pit_fighter {
            self.change_state(kwd, id, def, AiState::CombatPit, time, rng);
            return;
        }
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        // `IDLE.enter`: вражеская ловушка в поле зрения.
        if self.attack_visible_trap(kwd, id, def, time) {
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
    /// — 5 секунд (у `COMBAT_PIT` — 4 секунды, `combat_pit_update`).
    /// Вызывается только последователями/`IDLE`, поэтому текущее
    /// состояние — `IDLE` (для героя — особые такты).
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
        let expired = self.creatures[id.0].chicken_end.is_some_and(|end| time > end);
        if expired {
            self.creatures[id.0].chicken_end = None;
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        if self.creatures[id.0].navigation().is_none() {
            self.navigate_to_random_point(kwd, id, time, rng);
        }
    }

    /// Лидер геройской партии существа с наследованием при выбытии
    /// (`PartyController.checkPartyLeader`): первый в порядке членов
    /// партии стоящий ведомый с флагом вещи `FOLLOWER` получает задачу
    /// прежнего лидера (порядок и флаг хранит существо с момента спавна).
    pub(super) fn hero_party_leader(&mut self, id: WorldCreatureId) -> Option<WorldCreatureId> {
        // Java CreatureController.getParty() looks up the Party component's
        // instance ID. Re-spawning the same KWD thing makes a separate party.
        let party = self.creatures[id.0].party_id?;
        let old = self.creatures.iter().position(|creature| {
            creature.party_id == Some(party) && creature.is_leader && !creature.removed
        })?;
        if !self.creatures[old].is_incapacitated() {
            return Some(WorldCreatureId(old));
        }
        let candidate = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| {
                creature.party_id == Some(party)
                    && !creature.is_leader
                    && !creature.removed
                    && !creature.is_incapacitated()
                    && creature.hero_follower
            })
            .min_by_key(|(_, creature)| creature.hero_party_member_index)
            .map(|(index, _)| index);
        let Some(new) = candidate else {
            return Some(WorldCreatureId(old));
        };
        let (kind, target) = (
            self.creatures[old].hero_objective_kind,
            self.creatures[old].hero_objective_target,
        );
        self.creatures[old].is_leader = false;
        self.creatures[new].is_leader = true;
        self.creatures[new].hero_objective_kind = kind;
        self.creatures[new].hero_objective_target = target;
        // Nonworkers must still see their old stored target and leave
        // FOLLOW via the normal state transition. Keep the worker
        // dispatcher's existing retarget behavior until its re-entry is ported.
        if self.creatures[new].worker {
            self.creatures[new].follow_target = None;
        }
        for creature in self.creatures.iter_mut() {
            if creature.worker
                && creature.party_id == Some(party)
                && creature.follow_target == Some(WorldCreatureId(old))
            {
                creature.follow_target = Some(WorldCreatureId(new));
            }
        }
        Some(WorldCreatureId(new))
    }

    /// Лидер, за которым ведомое существо может идти сейчас: стоящий
    /// и не само существо (преемник лидером не следует).
    fn party_follow_leader(&mut self, id: WorldCreatureId) -> Option<WorldCreatureId> {
        let leader = self.hero_party_leader(id)?;
        if leader == id || self.creatures[leader.0].is_incapacitated() {
            None
        } else {
            Some(leader)
        }
    }

    /// Есть ли у существа назначенная задача любого вида.
    fn any_work_present(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        creature.research_work.is_some()
            || creature.train_work.is_some()
            || creature.manufacture_work.is_some()
            || creature.gamble_work.is_some()
            || creature.collect_work.is_some()
            || creature.torture_work.is_some()
            || creature.pray_work.is_some()
            || creature.guard_work.is_some()
            || creature.eat_work.is_some()
            || creature.lair_work.is_some()
            || creature.pay_work.is_some()
            || creature.mood_work.is_some()
    }

    /// `FOLLOW.update`: цель выбыла — в `IDLE`; затем бой/бегство,
    /// затем задача лидера, иначе — рядом с лидером
    /// (`shouldNavigateToFollowTarget`: стоим и дальше 1.5 тайла
    /// или дальше 2.5 в движении, `navigateToRandomPointAroundTarget`
    /// с радиусом 1).
    fn follow_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let Some(leader) = self.creatures[id.0].follow_target.filter(|target| {
            self.creatures.get(target.0).is_some_and(|leader| !leader.is_incapacitated())
        }) else {
            // FOLLOW.exit clears the old route. IDLE.enter handles urgent
            // threats before it can acquire the replacement on this tick.
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        };
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        if self.any_work_present(id) {
            self.change_state(kwd, id, def, AiState::Work, time, rng);
            return;
        }
        self.follow_target_navigation(kwd, id, leader, time, rng);
    }

    /// Steady FOLLOW distance and navigation, shared by both AI dispatchers.
    pub(super) fn follow_target_navigation(
        &mut self, kwd: &KwdFile, id: WorldCreatureId, leader: WorldCreatureId, time: f64, rng: &mut JavaRandom,
    ) {
        let creature = &self.creatures[id.0];
        let stopped = creature.navigation().is_none();
        let distance2 = distance_squared(
            creature.pose.position,
            self.creatures[leader.0].pose.position,
        );
        if (stopped && distance2 > 1.5 * 1.5) || distance2 > 2.5 * 2.5 {
            self.navigate_around_follow_target(kwd, id, leader, time, rng);
        }
    }

    /// `navigateToRandomPointAroundTarget(target, 1)`: случайный
    /// доступный тайл в радиусе 1 от цели навигации лидера (или от
    /// самого лидера, если он стоит).
    fn navigate_around_follow_target(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        leader: WorldCreatureId,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let target_creature = &self.creatures[leader.0];
        let destination = target_creature
            .navigation()
            .map(|route| route.target)
            .or_else(|| position_tile(target_creature.pose.position));
        let Some(destination) = destination else {
            return;
        };
        let creature = &self.creatures[id.0];
        let Some(ours) = position_tile(creature.pose.position) else {
            return;
        };
        let Some(point) = PathFinder::new(self, kwd, self.creature_agent(kwd, creature))
            .find_random_accessible_tile(destination, 1, rng)
        else {
            return;
        };
        if point == ours {
            return;
        }
        self.navigate_creature(
            kwd,
            id,
            RouteRequest { target: point, face: None, work_position: None },
            time,
        );
    }

    /// `COMBAT_PIT.update`: не боец — в `IDLE`; соперник — в `FIGHT`;
    /// каждые 4 неподвижных секунды — случайный внутренний тайл Ямы
    /// с гневом без работы (`navigateToRandomPointInCombatPit`).
    fn combat_pit_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        if !self.creatures[id.0].combat_pit_fighter {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        if self.combat_pit_opponent(kwd, id).is_some() {
            self.change_state(kwd, id, def, AiState::Fight, time, rng);
            return;
        }
        if self.creatures[id.0].motionless < COMBAT_PIT_RECHECK_INTERVAL {
            return;
        }
        self.creatures[id.0].motionless = 0.0;
        let creature = &self.creatures[id.0];
        let Some(start) = position_tile(creature.pose.position) else {
            return;
        };
        let Some(room_index) = self.tile(start.0, start.1).and_then(|tile| tile.room_id) else {
            return;
        };
        let tiles: Vec<Point> = self.rooms[room_index as usize]
            .inside_coordinates()
            .into_iter()
            .filter(|&tile| room_accessible(self, kwd, None, tile, room_index))
            .collect();
        if tiles.is_empty() {
            return;
        }
        let destination = tiles[rng.next_int(tiles.len() as u32) as usize];
        self.add_no_work_anger(def, id);
        self.navigate_creature_to_work(kwd, id, center(destination), None, Some(destination), time);
    }

    /// Сторона-владелец ловушки — враг существа (`isEnemy` для
    /// не-существа; в `combat.rs` эта проверка приватна).
    fn trap_enemy_owner(&self, kwd: &KwdFile, id: WorldCreatureId, their_owner: u8) -> bool {
        let ours = self.creature_side_id(id);
        let allied = kwd.vars.player_alliances.iter().any(|alliance| {
            let pair = (alliance.player_id_one, alliance.player_id_two);
            pair == (i32::from(ours), i32::from(their_owner))
                || pair == (i32::from(their_owner), i32::from(ours))
        });
        self.keeper(ours)
            .is_some_and(|keeper| keeper.is_enemy(i16::from(their_owner)) && !allied)
    }

    /// `CreatureController.attackVisibleTrap`: ближайшая видимая
    /// вражеская ловушка (не чертёж, не скрытая, не Jack-in-the-Box,
    /// с здоровьем) в дальности зрения, достижимая для удара; в
    /// досягаемости — удар как по двери, иначе — путь к ней.
    pub(super) fn attack_visible_trap(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if creature.peaceful || def.fight_style == 0 || creature.owner_id == NEUTRAL_PLAYER_ID {
            return false;
        }
        let worker = creature.worker;
        let see = def.attributes.distance_can_see;
        let mut candidates: Vec<(usize, f32)> = Vec::new();
        for entity in self.sensed_entities(kwd, id) {
            let Sensed::Trap(index) = entity else {
                continue;
            };
            let trap = &self.traps[index];
            if trap.blueprint || trap.hidden || trap.trap_id == JACK_IN_THE_BOX_TRAP_ID || trap.health <= 0 {
                continue;
            }
            let Some(point) = trap.point else {
                continue;
            };
            if !self.trap_enemy_owner(kwd, id, trap.owner_id) {
                continue;
            }
            let distance = java_distance(
                creature.pose.position,
                [f32::from(point.0), f32::from(point.1)],
            );
            if distance > see || (worker && distance >= TRAP_WORKER_REACH) {
                continue;
            }
            candidates.push((index, distance));
        }
        candidates.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let Some(start) = position_tile(creature.pose.position) else {
            return false;
        };
        for (index, distance) in candidates {
            let point = self.traps[index].point.unwrap();
            let within = distance <= self.creatures[id.0].melee.range;
            let reachable = within
                || PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0]))
                    .is_reachable(start, point);
            if !reachable {
                continue;
            }
            if within {
                self.creatures[id.0].stop_navigation();
                self.attack_trap_now(index, id, time);
            } else {
                self.navigate_creature_to_work(kwd, id, center(point), None, Some(point), time);
            }
            return true;
        }
        false
    }

    /// Удар по ловушке как `attackDoor` в `combat.rs`: перезарядка
    /// ближнего боя, состояние `MELEE_ATTACK`, урон сразу в здоровье
    /// ловушки (у `MeleeHit` цели-ловушки в порте нет).
    fn attack_trap_now(&mut self, trap_index: usize, id: WorldCreatureId, time: f64) {
        let melee = self.creatures[id.0].melee;
        if melee
            .started_at
            .is_some_and(|started| started + f64::from(melee.recharge / ATTACK_WORK_MODIFIER) >= time)
        {
            return;
        }
        let mut updated = melee;
        updated.started_at = Some(time);
        self.creatures[id.0].melee = updated;
        if self.creatures[id.0].ai_state != Some(AiState::MeleeAttack) {
            self.creatures[id.0].exit_state();
            let creature = &mut self.creatures[id.0];
            creature.ai_state = Some(AiState::MeleeAttack);
            creature.state_started_at = time;
        }
        let trap = &mut self.traps[trap_index];
        trap.health = (trap.health - melee.damage).max(0);
    }

    /// `IDLE.update`: боец Ямы, бегство/бой, ловушка, дверь, нужды, поиск работы.
    fn idle_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        // `IDLE.update`: боец Ямы уходит в `COMBAT_PIT`.
        if self.creatures[id.0].combat_pit_fighter {
            self.change_state(kwd, id, def, AiState::CombatPit, time, rng);
            return;
        }
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        // `IDLE.update`: вражеская ловушка в поле зрения.
        if self.attack_visible_trap(kwd, id, def, time) {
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
        // `findStuffToDo`: ведомый член партии прежде всего идёт за
        // лидером (`FOLLOW`); лидер при этом должен стоять на ногах —
        // выбывший лидер сначала сменяется преемником.
        if self.creatures[id.0].hero_party_id != 0 && !self.creatures[id.0].is_leader {
            if let Some(leader) = self.party_follow_leader(id) {
                self.creatures[id.0].follow_target = Some(leader);
                self.change_state(kwd, id, def, AiState::Follow, time, rng);
                return true;
            }
        }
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
        // `findWork`: любимые работы пробуются все без назначения
        // (`isTaskAvailable`), из доступных взвешенно выбирается одна
        // (`chooseOnWeight`), работа последней удачной выборки
        // (`JobPicked`, здесь `research_job_picked_at`) закрывает весь
        // список на 5 секунд и глушит гнев без работы. Проба исследования
        // и мастера — выбор места как `isTaskAvailable` в Java (случайная
        // точка, затем назначение выбирает заново); пыток и молитвы —
        // дешёвые проверки комнаты/места здесь же, потому что их
        // `try_assign_*` назначают сразу (`torture.rs`/`pray.rs`).
        if !picked_lately {
            let mut available: Vec<(u32, i32)> = Vec::new();
            for job in def.happy_jobs.iter() {
                let job_available = match job.job_type {
                    job_type::RESEARCH => self.research_available(kwd, id, rng),
                    job_type::MANUFACTURE => self.manufacture_available(kwd, id, rng),
                    job_type::TORTURE => self.torture_available(kwd, id),
                    job_type::PRAY => self.pray_available(kwd, id),
                    job_type::GUARD => self.guard_available(kwd, id, rng),
                    _ => false,
                };
                if job_available {
                    available.push((job.job_type, i32::from(job.chance)));
                }
            }
            if !available.is_empty() {
                let chances: Vec<i32> = available.iter().map(|&(_, chance)| chance).collect();
                if let Some(chosen) = self.choose_job_on_weight(&chances) {
                    let chosen_job = available[chosen].0;
                    let assigned = match chosen_job {
                        job_type::RESEARCH => self.assign_picked_research(kwd, id, def, time, rng),
                        job_type::MANUFACTURE => self.try_assign_manufacture(kwd, id, def, time, rng),
                        job_type::TORTURE => self.try_assign_torture(kwd, id, def, time, rng),
                        job_type::PRAY => self.try_assign_pray(kwd, id, def, time, rng),
                        job_type::GUARD => self.try_assign_guard(kwd, id, def, time, rng),
                        _ => false,
                    };
                    if assigned {
                        self.creatures[id.0].research_job_picked_at = Some(time);
                        self.change_state(kwd, id, def, AiState::Work, time, rng);
                        return true;
                    }
                }
            }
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
            || self.creatures[id.0].guard_work.is_some()
            || self.creatures[id.0].gamble_work.is_some())
            && ((self.is_hungry(kwd, id, time) && self.go_to_eat(kwd, id, time))
                || (self.has_lair(id) && self.is_need_for_sleep(def, id) && self.go_to_sleep(kwd, id, time))
                || self.go_to_collect_pay(kwd, id, time, rng))
        {
            // `setAssignedTask` снимает прежнюю задачу; назначения еды,
            // сна и жалованья молитву сами не снимают.
            self.creatures[id.0].pray_work = None;
            self.creatures[id.0].guard_work = None;
            self.navigate_to_assigned_task(kwd, id, time, rng);
            return;
        }
        // `WORK.update`: страж без логова заодно смотрит себе дом при
        // пересмотре (служба не кончается сама).
        if self.creatures[id.0].guard_work.is_some() {
            if self.needs_lair(def, id)
                && !self.has_lair(id)
                && self.creatures[id.0].motionless >= self.idle_recheck_interval(id)
            {
                self.creatures[id.0].motionless = 0.0;
                if self.find_lair(kwd, id, rng) {
                    self.navigate_to_assigned_task(kwd, id, time, rng);
                    return;
                }
            }
            self.guard_work_update(kwd, id, def, time, rng);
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

    /// Проба `isTaskAvailable(RESEARCHER)`: ближайшая библиотека с
    /// местом исследователя и валидной комнатой (`Research.isValid`).
    /// Проба выбирает случайную мебель, как `assignClosestRoomTask` с
    /// `assign=false`; комнат нет — просьба, как там же.
    fn research_available(&mut self, kwd: &KwdFile, id: WorldCreatureId, rng: &mut JavaRandom) -> bool {
        let creature = &self.creatures[id.0];
        let Some((room, _)) = self.closest_research_spot(kwd, id, rng) else {
            if self.room_type_count(creature.owner_id, 6) == 0 {
                let owner = creature.owner_id;
                self.publish_room_wanted(owner, super::keeper_ai::WANTED_RESEARCHER);
            }
            return false;
        };
        // Пробная задача бросает число раундов (`Research` в конструкторе
        // задачи), назначение бросает ещё раз ниже.
        rng.next_int(7);
        self.valid_research_room(room, creature.owner_id)
    }

    /// Назначение выбранной взвешенным выбором работы исследования:
    /// новый выбор места и новый бросок раундов, как `assignTask`
    /// после `isTaskAvailable` + `chooseOnWeight` в `findWork`
    /// (сам бросок веса теперь — в `find_stuff_to_do`).
    fn assign_picked_research(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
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
        self.creatures[id.0].guard_work = None;
        self.creatures[id.0].lair_work = None;
        self.creatures[id.0].pay_work = None;
        self.creatures[id.0].mood_work = None;
        self.creatures[id.0].research_job_picked_at = Some(time);
        true
    }

    /// Дешёвая проба `isTaskAvailable(TORTURE)`: своя Пыточная с
    /// устройством, до которого есть путь. Назначает по-прежнему
    /// `try_assign_torture` (`torture.rs` — чужой файл).
    fn torture_available(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        if creature.worker || i16::from(creature.owner_id) < KEEPER1_ID {
            return false;
        }
        let Some(start) = position_tile(creature.pose.position) else {
            return false;
        };
        let owner = creature.owner_id;
        let has_room = self
            .rooms
            .iter()
            .any(|room| room.owner_id == owner && Self::is_torture_room(kwd, room));
        if !has_room {
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_TORTUREE);
            return false;
        }
        let pathfinder =
            PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0]));
        self.rooms.iter().enumerate().any(|(room_index, room)| {
            room.owner_id == owner
                && !room.destroyed
                && Self::is_torture_room(kwd, room)
                && room.coordinates.iter().any(|&tile| {
                    self.furniture_at(kwd, room_index as u32, tile).is_some()
                        && pathfinder.is_reachable(start, tile)
                })
        })
    }

    /// Дешёвая проба `isTaskAvailable(PRAY)`: свой Храм с полом (не
    /// бассейн), до которого есть путь. Назначает `try_assign_pray`.
    fn pray_available(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        // Храм (id 13, `pray.rs`).
        const TEMPLE_ROOM_ID: u8 = 13;
        let creature = &self.creatures[id.0];
        if creature.worker || i16::from(creature.owner_id) < KEEPER1_ID {
            return false;
        }
        if self.room_type_count(creature.owner_id, TEMPLE_ROOM_ID) == 0 {
            let owner = creature.owner_id;
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_WORSHIPPER);
            return false;
        }
        let Some(start) = position_tile(creature.pose.position) else {
            return false;
        };
        let owner = creature.owner_id;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        self.rooms.iter().enumerate().any(|(room_index, room)| {
            room.room_id == TEMPLE_ROOM_ID
                && room.owner_id == owner
                && !room.destroyed
                && {
                    let inside = room.inside_coordinates();
                    room.coordinates.iter().any(|&tile| {
                        !inside.contains(&tile)
                            && room_accessible(self, kwd, None, tile, room_index as u32)
                            && pathfinder.is_reachable(start, tile)
                    })
                }
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::creatures::{CreatureAttributes, JobPreference};
    use ok_assets::kwd::terrain::terrain_flag;
    use ok_assets::kwd::things::{
        objective, thing_creature_flag, CreatureThing, GoodCreature, KeeperCreature, Thing,
    };
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const WIDTH: u16 = 8;
    const HEIGHT: u16 = 6;

    fn base_kwd(things: Vec<Thing>) -> KwdFile {
        KwdFile {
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
                [(1, ok_assets::kwd::terrain::Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    ..ok_assets::kwd::terrain::Terrain::default()
                })]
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
                            time_sleep: 10,
                            distance_can_see: 5.0,
                            distance_can_hear: 5.0,
                            ..CreatureAttributes::default()
                        },
                        happy_jobs: [JobPreference::default(); 3],
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(things),
            ..KwdFile::default()
        }
    }

    fn keeper_fixture(starts: &[(u8, u16, u16)]) -> (KwdFile, World) {
        let kwd = base_kwd(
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
        );
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    fn hero_party_fixture() -> (KwdFile, World) {
        let members: Vec<GoodCreature> = [(1u16, 1u16), (2, 1), (5, 1)]
            .iter()
            .map(|&(x, z)| GoodCreature {
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: i32::from(x),
                    pos_y: i32::from(z),
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                objective: objective::NONE,
                ..GoodCreature::default()
            })
            .collect();
        let kwd = base_kwd(members.into_iter().map(Thing::GoodCreature).collect());
        let mut world = World::new(&kwd, &[OWNER]).expect("world");
        for index in 0..world.creatures.len() {
            world.creatures[index].hero_party_id = 7;
            world.creatures[index].party_id = Some(1);
            // Как у заспавненной партии: член 0 — лидер, остальные —
            // ведомые с флагом вещи FOLLOWER (см. spawn_hero_party_at).
            world.creatures[index].hero_party_member_index = index as u8;
            world.creatures[index].hero_follower = index > 0;
        }
        world.creatures[0].is_leader = true;
        (kwd, world)
    }

    /// `IDLE.enter`/`IDLE.update` бойца Ямы сворачивают в `COMBAT_PIT`,
    /// с соперником — в `FIGHT`.
    #[test]
    fn combat_pit_idle_redirects_and_opponent_starts_fight() {
        let (kwd, mut world) = keeper_fixture(&[(OWNER, 2, 2), (OWNER, 3, 2)]);
        let us = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        let mut rng = JavaRandom::new(0);

        // Один боец: IDLE перенаправляет в COMBAT_PIT и ждёт.
        world.creatures[us.0].combat_pit_fighter = true;
        world.tick_researcher(&kwd, us, 0.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[us.0].ai_state, Some(AiState::CombatPit));

        // Второй боец той же Ямы: COMBAT_PIT берёт соперника в FIGHT.
        world.creatures[enemy.0].combat_pit_fighter = true;
        world.tick_researcher(&kwd, us, 0.1, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[us.0].ai_state, Some(AiState::Fight));
        assert_eq!(world.creatures[us.0].attack_target, Some(enemy));
    }

    /// `FOLLOW`: ведомый идёт за лидером; выбывший лидер передаёт
    /// задачу первому стоящему ведомому (преемник в `IDLE`).
    #[test]
    fn follower_follows_and_succeeds_incapacitated_leader() {
        let (kwd, mut world) = hero_party_fixture();
        let leader = WorldCreatureId(0);
        let follower = WorldCreatureId(1);
        let far = WorldCreatureId(2);
        world.creatures[leader.0].hero_objective_kind = objective::SEND_TO_ACTION_POINT;
        world.creatures[leader.0].hero_objective_target = 5;
        let mut rng = JavaRandom::new(0);

        world.tick_researcher(&kwd, follower, 0.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[follower.0].ai_state, Some(AiState::Follow));
        assert_eq!(world.creatures[follower.0].follow_target, Some(leader));

        // Далеко от лидера (третий член в (5,1)): FOLLOW прокладывает
        // путь к случайной точке в радиусе 1 от лидера.
        world.tick_researcher(&kwd, far, 0.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[far.0].ai_state, Some(AiState::Follow));
        world.tick_researcher(&kwd, far, 0.1, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[far.0].navigation().is_some());

        // Лидер выбыл: первый ведомый — новый лидер с его задачей.
        world.creatures[leader.0].condition = CreatureCondition::Unconscious;
        world.tick_researcher(&kwd, follower, 0.2, 1.0 / 30.0, &mut rng);
        let promoted = &world.creatures[follower.0];
        assert!(promoted.is_party_leader());
        assert_eq!(promoted.hero_objective_kind(), objective::SEND_TO_ACTION_POINT);
        assert_eq!(promoted.hero_objective_target(), 5);
        assert_eq!(promoted.ai_state(), Some(AiState::Idle));
        assert!(!world.creatures[leader.0].is_party_leader());
    }

    /// Преемник — только член партии с флагом вещи `FOLLOWER`
    /// (`PartyController.java:163`): член без флага не наследует,
    /// даже если стоит в партии раньше (аудит п.2).
    #[test]
    fn succession_skips_member_without_follower_flag() {
        let (kwd, mut world) = hero_party_fixture();
        let leader = WorldCreatureId(0);
        let no_flag = WorldCreatureId(1);
        let follower = WorldCreatureId(2);
        // Второй член — без FOLLOWER, но по порядку раньше третьего.
        world.creatures[no_flag.0].hero_follower = false;
        world.creatures[leader.0].hero_objective_kind = objective::SEND_TO_ACTION_POINT;
        world.creatures[leader.0].hero_objective_target = 5;
        let mut rng = JavaRandom::new(0);

        world.creatures[leader.0].condition = CreatureCondition::Unconscious;
        world.tick_researcher(&kwd, no_flag, 0.2, 1.0 / 30.0, &mut rng);

        assert!(!world.creatures[no_flag.0].is_party_leader());
        // Задача лидера ушла фолловеру, а не члену без флага.
        assert_ne!(
            world.creatures[no_flag.0].hero_objective_kind(),
            objective::SEND_TO_ACTION_POINT
        );
        assert!(world.creatures[follower.0].is_party_leader());
        assert_eq!(
            world.creatures[follower.0].hero_objective_kind(),
            objective::SEND_TO_ACTION_POINT
        );
    }

    #[derive(Clone, Copy)]
    enum FollowTrap {
        Absent,
        AdjacentOutsideSight,
        OnObserver,
    }

    enum ElectionOrder {
        Local,
        EarlierObjective,
    }

    struct FollowKoFixture {
        kwd: KwdFile,
        world: World,
        leader: WorldCreatureId,
        successor: WorldCreatureId,
        observer: WorldCreatureId,
        rng: JavaRandom,
        triggers: crate::TriggerSystem,
    }

    const OLD_FOLLOW_DESTINATION: Point = (6, 2);

    impl FollowKoFixture {
        fn new(election: ElectionOrder, far: bool, trap: FollowTrap, worker_observer: bool) -> Self {
            use ok_assets::kwd::catalog2::Trap;
            use ok_assets::kwd::creatures::creature_flag;
            use ok_assets::kwd::things::{HeroParty, TrapThing};
            use ok_assets::kwd::variables::{MiscType, MiscVariable};

            let member = |x, y, creature_id, flags, objective| GoodCreature {
                base: CreatureThing {
                    creature_id,
                    pos_x: x,
                    pos_y: y,
                    level: 1,
                    initial_health: 100,
                    flags,
                    ..CreatureThing::default()
                },
                objective,
                ..GoodCreature::default()
            };
            let mut things = Vec::new();
            if matches!(election, ElectionOrder::EarlierObjective) {
                // This ordinary hero ticks before the spawned party. Its
                // WAIT objective runs the level's bulk succession check.
                things.push(Thing::GoodCreature(member(2, 4, 1, 0, objective::WAIT)));
            }
            let party = HeroParty {
                id: 7,
                hero_party_members: vec![
                    member(6, 1, 1, thing_creature_flag::LEADER, objective::WAIT),
                    member(if far { 1 } else { 4 }, 1, 1, thing_creature_flag::FOLLOWER, objective::NONE),
                    member(
                        5,
                        1,
                        2,
                        thing_creature_flag::FOLLOWER | thing_creature_flag::WILL_FIGHT,
                        objective::NONE,
                    ),
                ],
                ..HeroParty::default()
            };
            things.push(Thing::HeroParty(party.clone()));
            if !matches!(trap, FollowTrap::Absent) {
                things.push(Thing::Trap(TrapThing {
                    trap_id: 1,
                    pos_x: 5,
                    pos_y: if matches!(trap, FollowTrap::OnObserver) { 1 } else { 2 },
                    player_id: OWNER,
                    number_of_shots: 1,
                    ..TrapThing::default()
                }));
            }
            let mut kwd = base_kwd(things);
            let definitions = kwd.creatures.as_mut().unwrap();
            let mut fighter = definitions[&1].clone();
            definitions.get_mut(&1).unwrap().flags |= creature_flag::GENERATE_DEAD_BODY;
            fighter.creature_id = 2;
            fighter.flags = creature_flag::IS_FEARLESS
                | if worker_observer { creature_flag::IS_WORKER } else { 0 };
            fighter.fight_style = 1;
            fighter.melee_range = 1.0;
            fighter.melee_damage = 10;
            fighter.attributes.distance_can_see =
                if matches!(trap, FollowTrap::AdjacentOutsideSight) { 0.875 } else { 3.0 };
            definitions.insert(2, fighter);
            let dying = MiscType::CreatureDyingStateDurationSeconds.value();
            kwd.vars.variables.insert(
                dying,
                MiscVariable {
                    variable_id: dying,
                    value: 10.0,
                    ..MiscVariable::default()
                },
            );
            if !matches!(trap, FollowTrap::Absent) {
                kwd.traps = Some([(1, Trap { trap_id: 1, health: 100, ..Trap::default() })].into());
            }

            let good = GOOD_PLAYER_ID as u8;
            let mut world = World::new(&kwd, &[OWNER, good]).unwrap();
            let [leader, successor, observer]: [WorldCreatureId; 3] =
                world.spawn_hero_party(&kwd, &party).try_into().unwrap();
            assert!(world.creatures[leader.0].is_party_leader());
            assert!(!world.creatures[leader.0].dies_instantly);
            assert_eq!(world.creatures[observer.0].worker, worker_observer);
            assert!(world.creatures[observer.0].fighter);
            assert!(!world.creatures[observer.0].peaceful);
            assert_eq!(world.traps.len(), usize::from(!matches!(trap, FollowTrap::Absent)));
            if let Some(trap) = world.traps.first_mut() {
                // Trap must not intercept the initial entry into FOLLOW.
                trap.hidden = true;
            }
            let mut fixture = Self {
                kwd,
                world,
                leader,
                successor,
                observer,
                rng: JavaRandom::new(21),
                triggers: crate::TriggerSystem::new(),
            };
            fixture.tick(1);
            for id in [successor, observer] {
                let creature = &fixture.world.creatures[id.0];
                assert_eq!(creature.ai_state(), Some(AiState::Follow));
                assert_eq!(creature.follow_target, Some(leader));
            }
            // Keep positions fixed across the critical logic tick, and
            // insert a real path whose destination distinguishes it from B.
            let _ = fixture.world.navigate_creature(
                &fixture.kwd,
                observer,
                RouteRequest {
                    target: OLD_FOLLOW_DESTINATION,
                    face: None,
                    work_position: None,
                },
                1.0 / 30.0,
            );
            assert_eq!(fixture.route(), Some(OLD_FOLLOW_DESTINATION));
            if let Some(trap) = fixture.world.traps.first_mut() {
                assert!(trap.health > 0, "a real live trap, not a blueprint");
                trap.hidden = false;
            }
            fixture
        }

        fn tick(&mut self, tick: u32) {
            self.world.begin_navigation_tick();
            self.world.tick_level_logic(
                &self.kwd,
                f64::from(tick) / 30.0,
                1.0 / 30.0,
                &mut self.rng,
                &mut self.triggers,
            );
        }

        fn route(&self) -> Option<Point> {
            self.world.creatures[self.observer.0].navigation().map(|route| route.target)
        }

        fn knock_out_leader(&mut self) {
            self.world.set_damage(self.leader, 100);
            self.tick(2);
            let old = &self.world.creatures[self.leader.0];
            assert!(!old.removed);
            assert_eq!(old.condition, CreatureCondition::Unconscious);
            assert_eq!(old.health.expect("unconscious, not dead").current, 0);
            assert!(!old.is_party_leader());
            let new = &self.world.creatures[self.successor.0];
            assert!(new.is_party_leader());
            assert_eq!(new.hero_objective_kind(), objective::WAIT);
            assert_eq!(new.ai_state(), Some(AiState::Idle));
        }

        fn expect_reacquired_leader_without_route(&self) {
            let observer = &self.world.creatures[self.observer.0];
            assert_eq!(observer.ai_state(), Some(AiState::Follow));
            assert_eq!(observer.follow_target, Some(self.successor));
            assert!(self.route().is_none(), "invalid FOLLOW must clear the old route before reacquiring");
        }

        fn expect_trap_selected(&self) {
            let observer = &self.world.creatures[self.observer.0];
            assert_eq!(observer.ai_state(), Some(AiState::MeleeAttack));
            assert_eq!(observer.follow_target, None);
            assert!(self.route().is_none());
        }
    }

    #[test]
    fn nonworker_follow_ko_bulk_election_still_exits_stored_follow_before_trap() {
        // Bulk succession does not eagerly rewrite the stored FollowTarget.
        // Re-querying current leadership would still skip IDLE.enter.
        let mut f = FollowKoFixture::new(ElectionOrder::EarlierObjective, false, FollowTrap::OnObserver, false);
        f.knock_out_leader();
        f.expect_trap_selected();
    }

    #[test]
    fn nonworker_follow_ko_local_election_does_not_overwrite_other_stored_targets() {
        // Local succession must not make the old FOLLOW look valid by
        // writing the replacement target before the other follower ticks.
        let mut f = FollowKoFixture::new(ElectionOrder::Local, false, FollowTrap::OnObserver, false);
        f.knock_out_leader();
        f.expect_trap_selected();
    }

    #[test]
    fn nonworker_follow_ko_clears_old_route_before_following_near_or_far_successor() {
        for (far, trap) in [
            (false, FollowTrap::Absent),
            (false, FollowTrap::AdjacentOutsideSight),
            (true, FollowTrap::Absent),
        ] {
            let mut f = FollowKoFixture::new(ElectionOrder::Local, far, trap, false);
            f.knock_out_leader();
            f.expect_reacquired_leader_without_route();
            if far {
                // FOLLOW.enter does not route; its next healthy update can.
                f.tick(3);
                assert!(f.route().is_some());
            }
        }
    }

    #[test]
    fn nonworker_follow_steady_valid_target_does_not_run_idle_trap_scan() {
        let mut f = FollowKoFixture::new(ElectionOrder::Local, false, FollowTrap::OnObserver, false);
        f.tick(2);
        let observer = &f.world.creatures[f.observer.0];
        assert_eq!(observer.ai_state(), Some(AiState::Follow));
        assert_eq!(observer.follow_target, Some(f.leader));
        assert_eq!(f.route(), Some(OLD_FOLLOW_DESTINATION));
        assert_eq!(f.world.traps[0].health, 100);
    }

    #[test]
    fn worker_follow_ko_local_election_keeps_existing_retarget_behavior() {
        // Compatibility guard for the separate worker dispatcher, not a
        // Java parity claim. Worker invalidation/re-entry is out of scope.
        let mut f = FollowKoFixture::new(ElectionOrder::Local, false, FollowTrap::OnObserver, true);
        f.knock_out_leader();
        let observer = &f.world.creatures[f.observer.0];
        assert!(observer.worker);
        assert_eq!(observer.ai_state(), Some(AiState::Follow));
        assert_eq!(observer.follow_target, Some(f.successor));
        assert_eq!(f.route(), Some(OLD_FOLLOW_DESTINATION));
        assert_eq!(f.world.traps[0].health, 100);
    }

    /// Сознательный пленник: такт ИИ пропущен целиком (Java
    /// `IMPRISONED.update` пуст), работы нет.
    #[test]
    fn conscious_prisoner_does_not_work() {
        let (kwd, mut world) = keeper_fixture(&[(OWNER, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[id.0].imprisoned = true;
        let mut rng = JavaRandom::new(0);

        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        let creature = &world.creatures[id.0];
        assert_eq!(creature.ai_state(), None);
        assert!(creature.research_work().is_none());
        assert!(creature.mood_work().is_none());
    }
}
