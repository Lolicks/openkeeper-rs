//! Начальное состояние расставленных существ и управление движением.

use ok_assets::kwd::creatures::creature_flag;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::{thing_creature_flag, thing_creature_flag2, CreatureThing, Thing};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{DigWork, ResearchWork, World, WorldDoorId, FLOOR_HEIGHT, NEUTRAL_PLAYER_ID};
use crate::keeper::GOOD_PLAYER_ID;
use crate::movement::{
    distance_squared, max_speed, position_tile, Ground, Health, PathRetry, PlanePoint, Pose, Route,
    RoutePlan, RouteRequest, Steering,
};
use crate::navigation::{Navigable, NavigationAgent, PathFinder, Point};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldCreatureId(pub(super) usize);

/// Только состояние при загрузке; не FSM `CreatureAi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatureCondition {
    Mobile,
    Unconscious,
    Dead,
}

#[derive(Debug)]
pub struct WorldCreature {
    pub creature_id: u8,
    pub owner_id: u8,
    pub level: u8,
    pub trigger_id: Option<u16>,
    pub condition: CreatureCondition,
    pub health: Option<Health>,
    pub gold: i32,
    pub max_gold: i32,
    pub efficiency: i32,
    pub worker: bool,
    pub peaceful: bool,
    pub research_per_tick: i32,
    pub pose: Pose,
    base_speed: f32,
    movement: Navigable,
    pub(super) fighter: bool,
    pub(super) navigation: Option<Route>,
    pub(super) retry: Option<PathRetry>,
    steering: Option<Steering>,
    pub(super) research_work: Option<ResearchWork>,
    pub(super) research_job_picked_at: Option<f64>,
    /// Состояние автомата; `None` до `initState`.
    pub(super) ai_state: Option<super::research_work::AiState>,
    /// `CreatureAi`: состояние на конец прошлого такта и время входа в него.
    pub(super) recorded_state: Option<super::research_work::AiState>,
    pub(super) state_started_at: f64,
    /// `CreatureHunger`; есть только у существ с `hungerFill` > 0.
    pub(super) hunger: Option<super::CreatureHunger>,
    /// `CreatureComponent.hungerFill`, с поправкой на уровень.
    pub(super) hunger_fill: i32,
    pub(super) eat_work: Option<super::EatWork>,
    /// `CreatureSleep`; есть только у существ с `timeSleep` > 0.
    pub(super) sleep: Option<super::CreatureSleep>,
    /// Задача `ClaimLair` или `GoToSleep`.
    pub(super) lair_work: Option<super::LairWork>,
    /// `CreatureComponent.pay`: жалованье с поправкой на уровень.
    pub(super) pay: i32,
    /// `CreaturePay`: долг, есть только после дня выплаты.
    pub(super) creature_pay: Option<super::CreaturePay>,
    /// Задача `CollectPay`.
    pub(super) pay_work: Option<super::PayWork>,
    /// `CreatureController.motionless`: сколько секунд существо стоит.
    pub(super) motionless: f32,
    pub(super) dig_work: Option<DigWork>,
    pub(super) worker_motionless: Option<f32>,
    /// `WORK` сохраняется на один такт, если задача сама себя сняла.
    pub(super) worker_lost_task: bool,
    /// `Damage`: урон (или лечение), который применит `HealthSystem`.
    pub(super) damage: Option<i32>,
    /// `CreatureRecuperating`: спит в логове.
    pub(super) recuperating: Option<super::CreatureRecuperating>,
    /// `Regeneration.ownLandHealthIncrease` с поправкой на уровень; компонента нет при 0.
    pub(super) own_land_health_increase: i32,
    /// `CreatureComponent.diesInstantly`.
    pub(super) dies_instantly: bool,
    /// `CreatureMood`: гнев по причинам; у трупа его нет.
    pub(super) mood: Option<super::CreatureMood>,
    /// Задача работы настроения: `Sulk`, `Leave`, `Rebel` или `Explore`.
    pub(super) mood_work: Option<super::MoodWork>,
    /// `CreatureMoodJob`: когда список недовольства и ярости последний раз дал работу.
    pub(super) mood_job: (f64, f64),
    /// `CreatureFall(PORTAL_DROP)`: существо уходит через портал.
    pub(super) falling: bool,
    /// `Objective(KILL_PLAYER, игрок)` взбунтовавшегося существа.
    pub(super) kill_player: Option<u8>,
    /// `Senses`; только у существ, созданных со здоровьем.
    pub(super) senses: Option<super::combat::Senses>,
    /// `Threat.threat` с поправкой на уровень.
    pub(super) threat: i32,
    /// `CreatureComponent.fear` с поправкой на уровень.
    pub(super) fear: i32,
    /// `Fearless`: флаг `IS_FEARLESS`.
    pub(super) fearless: bool,
    /// `CreatureComponent.runSpeed`, без поправки.
    pub(super) run_speed: f32,
    pub(super) melee: super::combat::MeleeAttack,
    /// `MeleeHit`: удар, который ещё не достиг цели.
    pub(super) melee_hit: Option<super::combat::MeleeHit>,
    /// `Unconscious.startTime`: начало отсчёта до смерти по часам `HealthSystem`.
    pub(super) unconscious_since: Option<f64>,
    /// `AttackTarget`.
    pub(super) attack_target: Option<WorldCreatureId>,
    /// `BackOff`.
    pub(super) back_off: Option<super::combat::BackOff>,
}

impl WorldCreature {
    pub fn position(&self) -> [f32; 3] {
        [self.pose.position[0], FLOOR_HEIGHT, self.pose.position[1]]
    }

    pub fn navigation(&self) -> Option<&Route> {
        self.navigation.as_ref()
    }

    pub fn base_speed(&self) -> f32 {
        self.base_speed
    }

    pub fn research_work(&self) -> Option<&ResearchWork> {
        self.research_work.as_ref()
    }

    pub fn eat_work(&self) -> Option<&super::EatWork> {
        self.eat_work.as_ref()
    }

    pub fn hunger(&self) -> Option<&super::CreatureHunger> {
        self.hunger.as_ref()
    }

    pub fn sleep(&self) -> Option<&super::CreatureSleep> {
        self.sleep.as_ref()
    }

    pub fn lair_work(&self) -> Option<&super::LairWork> {
        self.lair_work.as_ref()
    }

    /// Задача работы настроения (`Sulk`, `Leave`, `Rebel`, `Explore`).
    pub fn mood_work(&self) -> Option<&super::MoodWork> {
        self.mood_work.as_ref()
    }

    /// `CreatureFall(PORTAL_DROP)`: существо уходит через портал и стоит.
    pub fn is_falling(&self) -> bool {
        self.falling
    }

    /// Игрок, которого взбунтовавшееся существо идёт убить (`KILL_PLAYER`).
    pub fn kill_player(&self) -> Option<u8> {
        self.kill_player
    }

    /// `unassingCurrentTask`/`setAssignedTask`: снять задачу существа, какая бы ни была.
    pub(super) fn clear_tasks(&mut self) {
        self.research_work = None;
        self.eat_work = None;
        self.lair_work = None;
        self.pay_work = None;
        self.mood_work = None;
    }

    /// `CreatureComponent.pay`: жалованье за день выплаты.
    pub fn pay(&self) -> i32 {
        self.pay
    }

    /// Задача `CollectPay`, если существо идёт за жалованьем.
    pub fn pay_work(&self) -> Option<&super::PayWork> {
        self.pay_work.as_ref()
    }

    /// `CreaturePay`: долг существа, `None`, если ему ничего не должны.
    pub fn creature_pay(&self) -> Option<&super::CreaturePay> {
        self.creature_pay.as_ref()
    }

    /// Текущее состояние автомата `CreatureState`, если он уже запущен.
    pub fn ai_state(&self) -> Option<super::AiState> {
        self.ai_state
    }

    pub fn dig_work(&self) -> Option<&DigWork> {
        self.dig_work.as_ref()
    }

    pub(super) fn stopped_or_at_walk_end(&self) -> bool {
        self.navigation.as_ref().is_none_or(|nav| {
            nav.waypoints
                .last()
                .is_some_and(|&end| distance_squared(self.pose.position, end) < 0.1 * 0.1)
        })
    }

    /// `isAtAssignedTaskTarget`: неподвижность или конец пути проверяются раньше расстояния.
    pub(super) fn is_at_work_target(&self, center: PlanePoint, exact: PlanePoint) -> bool {
        self.stopped_or_at_walk_end()
            && (distance_squared(self.pose.position, center) < 0.5
                || distance_squared(self.pose.position, exact) < 0.25 * 0.25)
    }

    pub(super) fn stop_navigation(&mut self) {
        self.navigation = None;
        self.steering = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatureOrder {
    Moving,
    AttackDoor(WorldDoorId),
    Unreachable,
    WaitingForRetry,
    AtWorkPosition,
    Unavailable,
}

pub(super) struct CreatureAgent {
    movement: Navigable,
    enemy_owners: Vec<u8>,
}

impl NavigationAgent for CreatureAgent {
    fn movement(&self) -> Navigable {
        self.movement
    }

    fn can_break_door(&self, world: &World, id: WorldDoorId) -> bool {
        world
            .door(id)
            .is_some_and(|door| self.enemy_owners.contains(&door.owner_id) && door.is_breakable())
    }
}

struct Placed {
    base: CreatureThing,
    owner: u8,
    corpse: bool,
    dies_instantly: bool,
}

impl World {
    pub(super) fn load_creatures(&mut self, kwd: &KwdFile) {
        let (Some(things), Some(definitions)) = (&kwd.things, &kwd.creatures) else {
            return;
        };
        // CreaturesController перебирает Things отдельно по типам в этом порядке.
        let mut groups: [Vec<Placed>; 4] = Default::default();
        for thing in things {
            let (group, base, owner, corpse, dies_instantly) = match thing {
                Thing::GoodCreature(t) => (
                    0,
                    t.base,
                    GOOD_PLAYER_ID as u8,
                    false,
                    t.flags2 & thing_creature_flag2::DIES_INSTANTLY != 0,
                ),
                Thing::NeutralCreature(t) => (1, *t, NEUTRAL_PLAYER_ID, false, false),
                Thing::KeeperCreature(t) if self.players.contains(&t.player_id) => {
                    (2, t.base, t.player_id, false, false)
                }
                Thing::DeadBody(t) if self.players.contains(&t.player_id) => (
                    3,
                    CreatureThing {
                        pos_x: t.pos_x,
                        pos_y: t.pos_y,
                        gold_held: t.gold_held,
                        creature_id: t.creature_id,
                        level: 1,
                        ..Default::default()
                    },
                    t.player_id,
                    true,
                    false,
                ),
                _ => continue,
            };
            groups[group].push(Placed {
                base,
                owner,
                corpse,
                dies_instantly,
            });
        }
        for Placed {
            base,
            owner,
            corpse,
            dies_instantly,
        } in groups.into_iter().flatten()
        {
            let Some(def) = definitions.get(&base.creature_id) else {
                continue;
            };
            let stats = kwd.vars.creature_statistics.get(&i32::from(base.level));
            let percent = |stat| stats.and_then(|s| s.get(&stat)).map_or(100, |s| s.value);
            let scale = |value: i32, stat| value * percent(stat) / 100;
            // `scaleByLevel(float, int)`
            let scale_float = |value: f32, stat| value * percent(stat) as f32 / 100.0;
            let maximum = scale(i32::from(def.attributes.hp), 1); // StatType.HEALTH
            let mut current = maximum * base.initial_health / 100;
            let condition = if corpse {
                CreatureCondition::Dead
            } else if base.flags & thing_creature_flag::START_AS_DYING != 0 {
                current = current.min(maximum / 6);
                if dies_instantly || matches!(base.creature_id, 21 | 28 | 29) || current <= 0 {
                    CreatureCondition::Dead
                } else {
                    CreatureCondition::Unconscious
                }
            } else {
                CreatureCondition::Mobile
            };
            let max_gold = scale(i32::from(def.attributes.max_gold_held), 6); // MAX_GOLD_HELD
            // OWN_LAND_HEALTH_INCREASE_PER_SECOND; у трупа регенерации нет
            let own_land_health_increase = if condition == CreatureCondition::Dead {
                0
            } else {
                scale(i32::from(def.attributes.own_land_health_increase), 28).max(0)
            };
            let pay = scale(i32::from(def.attributes.pay), 5); // PAY
            let hunger_fill = scale(i32::from(def.attributes.hunger_fill), 9); // HUNGER_FILL_CHICKENS
            let research_per_sec = i32::from(def.attributes.research_per_second);
            let research_per_tick = if research_per_sec > 0 {
                scale(
                    (research_per_sec / i32::from(self.ticks_per_sec.max(1))).max(1),
                    17,
                )
            } else {
                0
            };
            self.creatures.push(WorldCreature {
                creature_id: base.creature_id,
                owner_id: owner,
                level: base.level,
                trigger_id: (base.trigger_id != 0).then_some(base.trigger_id),
                condition,
                health: (condition != CreatureCondition::Dead)
                    .then_some(Health { current, maximum }),
                gold: (f64::from(base.gold_held) * 0.01 * f64::from(max_gold)) as i32,
                max_gold,
                efficiency: 80, // CreaturesController устанавливает CreatureEfficiency при создании.
                worker: def.has_flag(creature_flag::IS_WORKER),
                peaceful: !corpse && base.flags & thing_creature_flag::WILL_FIGHT == 0,
                research_per_tick,
                pose: Pose {
                    position: [base.pos_x as f32, base.pos_y as f32],
                    rotation: 0.0,
                },
                base_speed: def.attributes.speed,
                movement: Navigable {
                    owner_id: owner,
                    can_move_diagonally: true,
                    can_fly: def.has_flag(creature_flag::CAN_FLY),
                    can_walk_on_water: def.has_flag(creature_flag::CAN_WALK_ON_WATER),
                    can_walk_on_lava: def.has_flag(creature_flag::CAN_WALK_ON_LAVA),
                    can_break_doors: false,
                },
                fighter: def.fight_style != 0,
                navigation: None,
                retry: None,
                steering: None,
                research_work: None,
                research_job_picked_at: None,
                ai_state: None,
                recorded_state: None,
                state_started_at: 0.0,
                // CreaturesController: голод только при hungerFill > 0, отсчёт с момента появления
                hunger: (def.attributes.hunger_fill > 0).then(|| super::CreatureHunger::new(0.0, 0)),
                hunger_fill,
                eat_work: None,
                // CreaturesController: сон только при timeSleep > 0, без кровати
                sleep: (def.attributes.time_sleep > 0).then(|| super::CreatureSleep::new(0.0)),
                lair_work: None,
                pay,
                creature_pay: None,
                pay_work: None,
                motionless: 0.0,
                dig_work: None,
                worker_motionless: None,
                worker_lost_task: false,
                damage: None,
                recuperating: None,
                own_land_health_increase,
                dies_instantly: dies_instantly || matches!(base.creature_id, 21 | 28 | 29),
                // CreaturesController: настроение у каждого существа, гнева нет
                mood: (condition != CreatureCondition::Dead).then(super::CreatureMood::default),
                mood_work: None,
                mood_job: (f64::NEG_INFINITY, f64::NEG_INFINITY),
                falling: false,
                kill_player: None,
                senses: (condition != CreatureCondition::Dead).then(|| super::combat::Senses {
                    hear: scale_float(def.attributes.distance_can_hear, 30), // DISTANCE_CAN_HEAR_TILES
                    see: def.attributes.distance_can_see,
                }),
                threat: scale(i32::from(def.attributes.threat), 3), // THREAT
                fear: scale(i32::from(def.attributes.fear), 2),     // FEAR
                fearless: def.has_flag(creature_flag::IS_FEARLESS),
                run_speed: def.attributes.run_speed,
                melee: super::combat::MeleeAttack {
                    damage: scale(i32::from(def.melee_damage), 4), // MELEE_DAMAGE
                    recharge: scale_float(def.melee_recharge, 31),  // MELEE_RECHARGE_TIME_SECONDS
                    range: def.melee_range,
                    started_at: None,
                    swipe: false,
                },
                melee_hit: None,
                // startDying: здоровье — оставшиеся такты умирания, отсчёт с
                // нулевого игрового времени загрузки
                unconscious_since: (condition == CreatureCondition::Unconscious).then(|| {
                    let tps = f64::from(kwd.level.as_ref().map_or(30, |level| level.ticks_per_sec).max(1));
                    let duration = super::pay::misc_value(kwd, MiscType::CreatureDyingStateDurationSeconds);
                    f64::from(current) / tps - duration
                }),
                attack_target: None,
                back_off: None,
            });
        }
    }

    pub fn creatures(&self) -> impl Iterator<Item = (WorldCreatureId, &WorldCreature)> {
        self.creatures
            .iter()
            .enumerate()
            .map(|(id, creature)| (WorldCreatureId(id), creature))
    }

    pub fn creature(&self, id: WorldCreatureId) -> Option<&WorldCreature> {
        self.creatures.get(id.0)
    }

    /// `navigateToAssignedTask`: центр цели (loc) либо более точная рабочая позиция.
    /// Назначение самой задачи и переход к её выполнению делает вызывающий код.
    pub fn navigate_creature_to_work(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        loc: PlanePoint,
        work_position: Option<PlanePoint>,
        face: Option<Point>,
        game_time: f64,
    ) -> CreatureOrder {
        let Some(creature) = self
            .creature(id)
            .filter(|c| c.condition == CreatureCondition::Mobile)
        else {
            return CreatureOrder::Unavailable;
        };
        let Some(target) = position_tile(loc) else {
            return CreatureOrder::Unreachable;
        };
        if creature
            .retry
            .is_some_and(|retry| retry.is_waiting(target, game_time))
        {
            return CreatureOrder::WaitingForRetry;
        }
        let work_position = work_position.filter(|p| *p != loc);
        let (point, tolerance2) = work_position.map_or((loc, 0.5), |p| (p, 0.25 * 0.25));
        if distance_squared(creature.pose.position, point) < tolerance2 {
            return CreatureOrder::AtWorkPosition;
        }
        self.navigate_creature(
            kwd,
            id,
            RouteRequest {
                target,
                face,
                work_position,
            },
            game_time,
        )
    }

    /// `createNavigation`: создать путь или отдать контроллеру ближайшую дверь.
    pub fn navigate_creature(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        request: RouteRequest,
        game_time: f64,
    ) -> CreatureOrder {
        let Some(creature) = self
            .creature(id)
            .filter(|c| c.condition == CreatureCondition::Mobile)
        else {
            return CreatureOrder::Unavailable;
        };
        let position = creature.pose.position;
        let plan = PathFinder::new(self, kwd, self.creature_agent(kwd, creature))
            .plan_movement(position, request);
        let creature = &mut self.creatures[id.0];
        match plan {
            RoutePlan::Unreachable => {
                creature.retry = Some(PathRetry {
                    goal: request.target,
                    failed_at: game_time,
                });
                CreatureOrder::Unreachable
            }
            RoutePlan::AttackDoor(door) => {
                creature.navigation = None;
                CreatureOrder::AttackDoor(door)
            }
            RoutePlan::Navigate(route) => {
                creature.navigation = Some(route);
                CreatureOrder::Moving
            }
        }
    }

    pub(super) fn creature_agent(&self, kwd: &KwdFile, creature: &WorldCreature) -> CreatureAgent {
        let position = creature.pose.position;
        let mut movement = creature.movement;
        // Существо, сброшенное в жидкость, должно суметь выбраться из неё.
        let tile = position_tile(position).and_then(|(x, z)| self.tile(x, z));
        if let Some(tile) = tile {
            movement.can_walk_on_water |= Self::has_flag(kwd, tile.terrain_id, terrain_flag::WATER);
            movement.can_walk_on_lava |= Self::has_flag(kwd, tile.terrain_id, terrain_flag::LAVA);
        }
        let mut enemy_owners = Vec::new();
        if creature.fighter
            && creature.owner_id != NEUTRAL_PLAYER_ID
            && self.players.contains(&creature.owner_id)
        {
            let owner = i32::from(creature.owner_id);
            enemy_owners.extend(self.players.iter().copied().filter(|&other| {
                let enemy = i32::from(other);
                other != creature.owner_id
                    && other != NEUTRAL_PLAYER_ID
                    && !kwd.vars.player_alliances.iter().any(|a| {
                        let pair = (a.player_id_one, a.player_id_two);
                        pair == (owner, enemy) || pair == (enemy, owner)
                    })
            }));
        }
        CreatureAgent {
            movement,
            enemy_owners,
        }
    }

    /// Цикл руления: отдельный от логики/ИИ и от частоты кадров рендера.
    pub fn tick_creature_steering(&mut self, kwd: &KwdFile, tpf: f32) {
        for creature in &mut self.creatures {
            let Some(route) = creature.navigation.as_ref() else {
                creature.steering = None;
                continue;
            };
            // MovementSystem пересоздаёт руление только при смене тайла цели.
            if creature
                .steering
                .as_ref()
                .is_none_or(|s| s.target() != route.target)
            {
                creature.steering = Steering::new(route, creature.base_speed);
            }
            // Скорость Java считает по позиции агента, а не по `Position`.
            let agent_position = creature
                .steering
                .as_ref()
                .and_then(Steering::agent_position)
                .unwrap_or(creature.pose.position);
            let ground = position_tile(agent_position)
                .filter(|&(x, z)| x < self.width && z < self.height)
                .and_then(|(x, z)| {
                    self.tiles
                        .get(usize::from(z) * usize::from(self.width) + usize::from(x))
                })
                .map_or(Ground::Land, |tile| {
                    if Self::has_flag(kwd, tile.terrain_id, terrain_flag::WATER) {
                        Ground::Water
                    } else if Self::has_flag(kwd, tile.terrain_id, terrain_flag::LAVA) {
                        Ground::Lava
                    } else {
                        Ground::Land
                    }
                });
            let speed = max_speed(
                creature.base_speed,
                creature.health,
                creature.worker,
                creature.movement.can_fly,
                ground,
            );
            if !creature
                .steering
                .as_mut()
                .is_some_and(|s| s.step(&mut creature.pose, speed, tpf))
            {
                creature.navigation = None;
                creature.steering = None;
            }
        }
    }
}
