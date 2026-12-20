//! Порт `TrapsController` и `TrapSystem` (OpenKeeper, GPL-3.0-or-later).
//!
//! Ловушки уровня создаются из `Thing.Trap` с владельцем и компонентом
//! `Mana(-trap.getManaUsage())`, если они не blueprint (`number_of_shots != 0`)
//! и `manaUsage > 0` (`TrapsController.loadTrap` -> `setArmed`). Взведённая
//! ловушка платит эту ману каждый час, пока стоит, и получает
//! `Health`/`HealthGain` из каталога.
//!
//! `TrapSystem.processTick`: не-blueprint ловушки лечатся раз в секунду
//! (`HealthGain`), ждут перезарядки, ищут жертву (ближайший враг по линии
//! видимости для `LINE_OF_SIGHT`, существо на своём тайле для
//! `PRESSURE`/`TRIGGER`), заряжаются `chargeTime` и стреляют, списывая
//! `manaCostToFire` (`REQUIRE_MANA`). После выстрела ловушка перезаряжается
//! `rechargeTime`, а `REVEAL_WHEN_FIRED` раскрывает её другим игрокам.
//! Скрытые ловушки раскрывают существа с `REVEALS_ADJACENT_TRAPS` в 3×3.
//! После обычных ловушек обрабатываются двери и волны активации.

use ok_assets::kwd::catalog2::{trap_flag, Trap, TrapTriggerType};
use ok_assets::kwd::creatures::creature_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use super::{World, WorldCreatureId, FLOOR_HEIGHT, NEUTRAL_PLAYER_ID};
use crate::movement::position_tile;
use crate::navigation::Point;

#[derive(Debug)]
pub(super) struct TriggerWave {
    source: usize,
    owner: u8,
    origin: Point,
    victim: WorldCreatureId,
    started: f64,
    reached: Vec<usize>,
}


/// Порт `TrapSystem.TRAP_REVEAL_RANGE`: своя клетка и восемь вокруг.
const TRAP_REVEAL_RANGE: i32 = 1;

/// Порт загруженной `Thing.Trap` (`TrapsController.loadTrap` + `TrapFiring`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTrap {
    pub trap_id: u8,
    pub owner_id: u8,
    /// `numberOfShots != 0`: blueprint не получает `Mana`.
    pub armed: bool,
    /// `Mana(-trap.getManaUsage())`; 0 — компонента `Mana` нет.
    pub mana_generation: i32,
    /// Порт `Position`: центр тайла на полу (`WorldUtils.pointToVector3f`).
    /// `None` — координаты вещи не помещаются в тайл (вне карты).
    pub point: Option<Point>,
    /// `TrapViewState.blueprint`: `number_of_shots == 0`.
    pub blueprint: bool,
    /// `TrapViewState.hidden`: `Trap.TrapFlag.INVISIBLE`.
    pub hidden: bool,
    /// `Health(trap.getHealth(), trap.getHealth())`; 0 у blueprint.
    pub health: i32,
    pub max_health: i32,
    /// `HealthGain.healthGain`; 0 — компонента нет.
    pub health_gain: i32,
    /// `HealthGain.nextGainTime`; `None` — прибавка ещё не запланирована.
    pub health_gain_time: Option<f64>,
    /// Logic timestamp at construction; the view animation starts here.
    pub built_at: f64,
    /// `TrapFiring.rechargedTime`: до этого времени ловушка не стреляет.
    pub recharged_time: f64,
    /// `TrapFiring.chargeStartTime`; `None` — `NOT_CHARGING`.
    pub charge_start_time: Option<f64>,
    /// Компонент `Threat(threat)` ловушки (`TrapSystem.fire`); 0 — компонента
    /// нет. Java ставит его при `threat > 0 && threatDuration > 0`.
    pub threat: i32,
    /// `TrapFiring.threatEndTime`: до этого времени `Threat` висит, затем
    /// `processTrap` его снимает. 0 — таймер не запущен.
    pub threat_end_time: f64,
    /// Ловушка уничтожена (`Health <= 0`): `HealthSystem` в Java удаляет
    /// сущность вместе с эффектом смерти. Слот остаётся, чтобы индексы
    /// `Sensed::Trap`/задач не съезжали; удалённая ловушка нигде не видна.
    pub removed: bool,
}

impl WorldTrap {
    /// Visibility shared by the world renderer, picking and the minimap.
    /// Fog is checked separately because the minimap remembers explored tiles.
    pub fn is_shown_to(&self, player_id: u8) -> bool {
        !self.removed && (self.owner_id == player_id || !(self.blueprint || self.hidden))
    }
}

impl World {
    /// Java targets identify individual trap entities, not the tile after a replacement.
    pub(super) fn trap_position_tile(&self, index: usize) -> Option<Point> {
        self.traps.get(index).filter(|trap| !trap.removed)?.point
    }

    pub(super) fn damage_positioned_trap(&mut self, index: usize, damage: i32) {
        if self.trap_position_tile(index).is_some() {
            let trap = &mut self.traps[index];
            trap.health = trap.health.saturating_sub(damage).max(0);
        }
    }

    /// `HealthSystem.processHealthDepleted` для ловушек: уничтоженная
    /// ловушка удаляется из мира (`entityPositionLookup.getEntityController
    /// (entityId).remove()`), а `triggerDestroyedEffect` играет эффект
    /// смерти её типа. Слот помечается удалённым, чтобы индексы не съезжали.
    pub(super) fn tick_trap_health(&mut self, kwd: &KwdFile) {
        let mut removed = Vec::new();
        for (index, trap) in self.traps.iter_mut().enumerate() {
            // У чертежа нет `Health` в Java (`setArmed` не вызывается), его
            // нулевое здоровье не смерть.
            if trap.removed || trap.blueprint || trap.health > 0 {
                continue;
            }
            trap.removed = true;
            trap.mana_generation = 0;
            trap.threat = 0;
            removed.push(index);
        }
        for index in removed {
            let trap_id = self.traps[index].trap_id;
            let point = self.traps[index].point;
            let effect = kwd
                .traps
                .as_ref()
                .and_then(|traps| traps.get(&trap_id))
                .map(|definition| definition.death_effect_id)
                .unwrap_or(0);
            if let (Some(point), true) = (point, effect != 0) {
                self.emit_generated_effect(
                    effect,
                    [f32::from(point.0), FLOOR_HEIGHT, f32::from(point.1)],
                    0.0,
                );
            }
        }
    }

    /// Порт `GuardPostCounter.getAsInt`: число взведённых (и чертёжных)
    /// ловушек-постов охраны игрока. Java считает все ловушки с флагом
    /// `TrapFlag.GUARD_POST` у владельца.
    pub fn guard_post_count(&self, player_id: u8) -> i32 {
        self.traps
            .iter()
            .filter(|trap| !trap.removed && trap.owner_id == player_id)
            .filter(|trap| {
                self.hand_catalog
                    .trap_flags
                    .get(&trap.trap_id)
                    .is_some_and(|flags| flags & trap_flag::GUARD_POST != 0)
            })
            .count() as i32
    }

    /// Порт `TrapsController.loadTraps`/`loadTrap`/`setArmed` в части маны.
    pub(super) fn load_traps(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        let Some(definitions) = &kwd.traps else {
            return;
        };
        for thing in things {
            let Thing::Trap(trap) = thing else {
                continue;
            };
            // `levelInfo.getPlayer(trap.getPlayerId()) == null`
            if !self.players.contains(&trap.player_id) {
                continue;
            }
            let Some(definition) = definitions.get(&trap.trap_id) else {
                continue;
            };
            // `TrapsController.loadTrap`: blueprint = `numberOfShots == 0`,
            // hidden = `TrapFlag.INVISIBLE` (ловушка видна только владельцу,
            // пока не раскрыта).
            let blueprint = trap.number_of_shots == 0;
            let armed = !blueprint;
            let point = match (u16::try_from(trap.pos_x), u16::try_from(trap.pos_y)) {
                (Ok(x), Ok(y)) => Some((x, y)),
                _ => None,
            };
            let mana_generation = if armed && definition.mana_usage > 0 {
                -i32::from(definition.mana_usage)
            } else {
                0
            };
            // `setArmed`: `Health` и `HealthGain` только у взведённой ловушки.
            let health = if armed { i32::from(definition.health) } else { 0 };
            let health_gain = if armed { i32::from(definition.health_gain) } else { 0 };
            if blueprint {
                self.blueprints.push(super::manufacture::Blueprint::Trap(self.traps.len()));
            }
            self.traps.push(WorldTrap {
                trap_id: trap.trap_id,
                owner_id: trap.player_id,
                armed,
                mana_generation,
                point,
                blueprint,
                hidden: definition.flags & trap_flag::INVISIBLE != 0,
                health,
                max_health: health,
                health_gain,
                health_gain_time: None,
                built_at: 0.0,
                recharged_time: 0.0,
                charge_start_time: None,
                threat: 0,
                threat_end_time: 0.0,
                removed: false,
            });
        }
    }

    /// `TrapsController.setArmed`/`armTrap`: взведённая ловушка получает
    /// `Health`/`HealthGain` и `Mana(-manaUsage)`; blueprint снимает флаг.
    pub fn set_trap_armed(&mut self, kwd: &KwdFile, index: usize, armed: bool) -> bool {
        let Some(trap) = self.traps.get(index) else {
            return false;
        };
        let Some(definition) = kwd
            .traps
            .as_ref()
            .and_then(|traps| traps.get(&trap.trap_id))
        else {
            return false;
        };
        let mana_generation = if armed && definition.mana_usage > 0 {
            -i32::from(definition.mana_usage)
        } else {
            0
        };
        let health = if armed { i32::from(definition.health) } else { 0 };
        let health_gain = if armed { i32::from(definition.health_gain) } else { 0 };
        let now = self.logic_time();
        let trap = &mut self.traps[index];
        if armed && trap.blueprint {
            trap.built_at = now;
        }
        trap.armed = armed;
        trap.mana_generation = mana_generation;
        trap.health = health;
        trap.max_health = health;
        trap.health_gain = health_gain;
        trap.health_gain_time = None;
        // `armTrap` снимает `TrapViewState.blueprint`.
        if armed {
            trap.blueprint = false;
        }
        true
    }

    /// `TrapSystem.payForShot`: списывает `manaCostToFire` перед выстрелом.
    /// Возвращает `false`, если у владельца не хватает маны — тогда ловушка
    /// не стреляет и повторяет попытку. Добрый игрок не платит (DK II даёт
    /// ему бесконечную ману).
    pub fn trap_pay_for_shot(&mut self, kwd: &KwdFile, index: usize) -> bool {
        let Some(trap) = self.traps.get(index) else {
            return false;
        };
        let Some(definition) = kwd
            .traps
            .as_ref()
            .and_then(|traps| traps.get(&trap.trap_id))
        else {
            return false;
        };
        self.pay_trap_cost(definition, trap.owner_id)
    }

    fn pay_trap_cost(&mut self, definition: &Trap, owner_id: u8) -> bool {
        if definition.flags & trap_flag::REQUIRE_MANA == 0
            || i16::from(owner_id) == crate::keeper::GOOD_PLAYER_ID
        {
            return true;
        }
        let Some(keeper) = self.keeper(owner_id) else {
            return true;
        };
        let mana_cost = definition.mana_cost_to_fire as i32;
        if keeper.mana() < mana_cost {
            return false;
        }
        self.add_keeper_mana(owner_id, -mana_cost);
        true
    }

    /// Порт `TrapSystem.processTick`: лечение, раскрытие и обработка ловушек.
    /// Вызывать после `tick_health` и до `tick_shots` (как `GameLoopManager`:
    /// `HealthSystem` … `TrapSystem` → `ShotSystem`).
    pub fn tick_traps(&mut self, kwd: &KwdFile, time: f64) {
        self.reveal_hidden_traps(kwd);
        for index in 0..self.traps.len() {
            if self.traps[index].blueprint || self.traps[index].removed {
                continue;
            }
            self.tick_trap_health_gain(index, time);
            self.process_trap(kwd, index, time);
        }
        self.tick_door_traps(kwd, time);
        let speed = super::pay::misc_value(kwd,
            ok_assets::kwd::variables::MiscType::TriggerTrapTriggerSpeedTilesPerSecond);
        self.spread_trigger_waves(kwd, time, speed);
    }

    fn tick_door_traps(&mut self, kwd: &KwdFile, time: f64) {
        let (Some(doors), Some(traps)) = (&kwd.doors, &kwd.traps) else { return };
        let ready: Vec<_> = self.door_entries().filter_map(|(id, door)| {
            if door.blueprint || door.open || door.health.is_none() || time < door.trap_recharged {
                return None;
            }
            let trap_id = doors.get(&door.door_id)?.trap_type_id;
            if trap_id == 0 { return None; }
            Some((id, door.point, door.owner_id, traps.get(&trap_id)?))
        }).collect();
        for (id, (x, y), owner, trap) in ready {
            let origin = [f32::from(x), f32::from(y)];
            // Java scans the 5x5 square in row order and takes the first visible victim.
            let target = (y.saturating_sub(2)..=y.saturating_add(2)).find_map(|ty| {
                (x.saturating_sub(2)..=x.saturating_add(2)).find_map(|tx| {
                    let victim = self.trap_target_on_tile(kwd, owner, (tx, ty), false)?;
                    self.trap_has_line_of_sight(kwd, origin, [f32::from(tx), f32::from(ty)])
                        .then_some(victim)
                })
            });
            let Some(target) = target else { continue };
            if !self.pay_trap_cost(trap, owner) {
                if trap.powerless_effect_id != 0 {
                    self.emit_generated_effect(trap.powerless_effect_id,
                        [origin[0], FLOOR_HEIGHT, origin[1]], 0.0);
                }
                continue;
            }
            self.fire_shot(kwd, trap.shot_type_id, trap.shot_data1 as i32, trap.shot_data2 as i32,
                owner, [origin[0], FLOOR_HEIGHT + 0.5, origin[1]], Some(target),
                Some(super::shots::ShotSource::Door(id)), 0.0);
            if let Some(door) = self.door_mut(id) {
                door.trap_recharged = time + f64::from(trap.recharge_time);
            }
        }
    }

    fn spread_trigger_waves(&mut self, kwd: &KwdFile, time: f64, speed: f64) {
        // A new wave created while firing a neighbour starts on the following tick.
        for mut wave in std::mem::take(&mut self.trigger_waves) {
            let radius = ((time - wave.started) * speed).min(1.0) as f32;
            for index in 0..self.traps.len() {
                let trap = self.traps[index];
                if index == wave.source || trap.removed || trap.blueprint || trap.owner_id != wave.owner {
                    continue;
                }
                let Some((x, y)) = trap.point else { continue };
                let dx = f32::from(x) - f32::from(wave.origin.0);
                let dy = f32::from(y) - f32::from(wave.origin.1);
                if dx * dx + dy * dy > radius * radius || wave.reached.contains(&index) {
                    continue;
                }
                wave.reached.push(index);
                if time < trap.recharged_time { continue; }
                let Some(def) = kwd.traps.as_ref().and_then(|t| t.get(&trap.trap_id)) else { continue };
                if def.shot_type_id == 0 { continue; }
                let target = self.creature(wave.victim).filter(|c| !c.removed && c.health.is_some() && !c.hand_carried()).and_then(|c| {
                    let p = c.position();
                    (def.parsed_trigger_type() == Some(TrapTriggerType::Trigger)
                        || self.trap_has_line_of_sight(kwd, [f32::from(x), f32::from(y)], [p[0], p[2]]))
                        .then_some(wave.victim)
                });
                self.trap_fire(kwd, index, target, time);
            }
            if radius < 1.0 {
                self.trigger_waves.push(wave);
            }
        }
    }

    /// `HealthGain`: раз в секунду по фиксированному такту. В Java прибавка
    /// идёт в `HealthSystem` «где бы ловушка ни стояла»; здесь так же.
    fn tick_trap_health_gain(&mut self, index: usize, time: f64) {
        let trap = &mut self.traps[index];
        if trap.health_gain <= 0 || trap.max_health <= 0 {
            return;
        }
        match trap.health_gain_time {
            None => trap.health_gain_time = Some(time + 1.0),
            Some(next) if time >= next => {
                trap.health_gain_time = Some(next + 1.0);
                if trap.health != trap.max_health {
                    trap.health = (trap.health + trap.health_gain).min(trap.max_health);
                }
            }
            Some(_) => {}
        }
    }

    fn process_trap(&mut self, kwd: &KwdFile, index: usize, time: f64) {
        let trap = self.traps[index];
        // `processTrap`: истёкший `Threat` снимается ещё до проверки
        // перезарядки (`gameTime >= firing.threatEndTime`).
        if trap.threat != 0 && time >= trap.threat_end_time {
            self.traps[index].threat = 0;
        }
        let Some(definition) = kwd
            .traps
            .as_ref()
            .and_then(|traps| traps.get(&trap.trap_id))
        else {
            return;
        };
        if time < trap.recharged_time {
            return;
        }
        // `trap.getShotTypeId() == 0`: стрелять нечем (Guard Post).
        if definition.shot_type_id == 0 {
            return;
        }
        // `isTriggeredByTriggerTrap`: не-TRIGGER ловушка рядом с чужой
        // взведённой TRIGGER-ловушкой своего владельца не ищет цель сама,
        // её взводит волна триггера.
        let target = if self.is_triggered_by_trigger_trap(kwd, &trap, definition) {
            None
        } else {
            self.trap_find_target(kwd, &trap, definition)
        };
        let Some(target) = target else {
            // Потеря жертвы начинает заряд заново.
            if self.traps[index].charge_start_time.is_some() {
                self.traps[index].charge_start_time = None;
            }
            return;
        };
        let charge_start = trap.charge_start_time.unwrap_or(time);
        if (time - charge_start < f64::from(definition.charge_time)
            || !self.trap_fire(kwd, index, Some(target), time))
            && self.traps[index].charge_start_time != Some(charge_start) {
                self.traps[index].charge_start_time = Some(charge_start);
            }
    }

    /// `TrapSystem.fire`: оплата, выстрел (летящий или мгновенный), раскрытие
    /// и перезарядка. `false` — владелец не заплатил, попытка повторится.
    fn trap_fire(
        &mut self,
        kwd: &KwdFile,
        index: usize,
        target: Option<WorldCreatureId>,
        time: f64,
    ) -> bool {
        let trap = self.traps[index];
        let Some(point) = trap.point else {
            return false;
        };
        let Some(definition) = kwd
            .traps
            .as_ref()
            .and_then(|traps| traps.get(&trap.trap_id))
        else {
            return false;
        };
        let target_position = target.and_then(|id| self.creature(id)).map(|creature| {
            let position = creature.position();
            [position[0], position[1] + creature.height / 2.0, position[2]]
        });
        if !self.trap_pay_for_shot(kwd, index) {
            return false;
        }
        let trap_position = [f32::from(point.0), super::FLOOR_HEIGHT, f32::from(point.1)];
        let fired = definition.parsed_trigger_type() == Some(TrapTriggerType::LineOfSight)
            && target_position.is_some_and(|position| self.fire_shot(
                kwd,
                definition.shot_type_id,
                definition.shot_data1 as i32,
                definition.shot_data2 as i32,
                trap.owner_id,
                trap_shot_start(trap_position, position, definition.shot_offset),
                target,
                Some(super::shots::ShotSource::Trap(index)),
                0.0,
            ));
        if !fired {
            self.create_shot(
                kwd,
                definition.shot_type_id,
                definition.shot_data1 as i32,
                definition.shot_data2 as i32,
                trap.owner_id,
                trap_position,
                target,
                None,
            );
        }
        if definition.flags & trap_flag::REVEAL_WHEN_FIRED != 0 {
            self.traps[index].hidden = false;
        }
        // «Каждый выстрел заново угрожает врагам»: `Threat` только при
        // положительных threat/threatDuration, иначе прежний таймер живёт.
        let mut threat_end_time = trap.threat_end_time;
        if definition.threat > 0 && definition.threat_duration > 0.0 {
            self.traps[index].threat = i32::from(definition.threat);
            threat_end_time = time + f64::from(definition.threat_duration);
        }
        self.traps[index].threat_end_time = threat_end_time;
        self.traps[index].recharged_time = time + f64::from(definition.recharge_time);
        self.traps[index].charge_start_time = None;
        if let (Some(TrapTriggerType::Trigger), Some(victim)) = (definition.parsed_trigger_type(), target) {
            self.trigger_waves.push(TriggerWave {
                source: index, owner: trap.owner_id, origin: point,
                victim, started: time, reached: Vec::new(),
            });
        }
        true
    }

    /// `isTriggeredByTriggerTrap`: соседний тайл (4 стороны) занят
    /// взведённой ловушкой типа TRIGGER того же владельца.
    fn is_triggered_by_trigger_trap(&self, kwd: &KwdFile, trap: &WorldTrap, definition: &Trap) -> bool {
        if definition.parsed_trigger_type() == Some(TrapTriggerType::Trigger) {
            return false;
        }
        let Some(point) = trap.point else { return false };
        [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)].into_iter().any(|(dx, dy)| {
            let (Ok(x), Ok(y)) = (
                u16::try_from(i32::from(point.0) + dx),
                u16::try_from(i32::from(point.1) + dy),
            ) else {
                return false;
            };
            self.traps.iter().any(|other| {
                !other.removed
                    && other.point == Some((x, y))
                    && other.owner_id == trap.owner_id
                    && !other.blueprint
                    && kwd.traps.as_ref().and_then(|traps| traps.get(&other.trap_id)).is_some_and(|def| def.parsed_trigger_type() == Some(TrapTriggerType::Trigger))
            })
        })
    }

    fn trap_find_target(
        &self,
        kwd: &KwdFile,
        trap: &WorldTrap,
        definition: &Trap,
    ) -> Option<WorldCreatureId> {
        let trigger = definition.parsed_trigger_type()?;
        let point = trap.point?;
        match trigger {
            TrapTriggerType::LineOfSight => self.trap_target_in_sight(
                kwd,
                trap,
                point,
                definition.trigger_data as i32,
            ),
            TrapTriggerType::Pressure => {
                self.trap_target_on_tile(kwd, trap.owner_id, point, true)
            }
            TrapTriggerType::Trigger => {
                self.trap_target_on_tile(kwd, trap.owner_id, point, false)
            }
            TrapTriggerType::None => None,
        }
    }

    /// `findTargetInSight`: ближайший враг в радиусе `range` тайлов, которого
    /// видно по `PositionSystem.hasLineOfSight`.
    fn trap_target_in_sight(
        &self,
        kwd: &KwdFile,
        trap: &WorldTrap,
        point: Point,
        range: i32,
    ) -> Option<WorldCreatureId> {
        if range < 0 {
            return None;
        }
        let trap_position = [f32::from(point.0), f32::from(point.1)];
        let mut closest = (range * range) as f32;
        let mut target = None;
        let mut target_tile = None;
        for (id, creature) in self.creatures() {
            if !self.is_enemy_of(trap.owner_id, creature.owner_id)
                || !self.can_set_off_traps(kwd, creature, true)
            {
                continue;
            }
            let position = creature.position();
            let dx = position[0] - trap_position[0];
            let dz = position[2] - trap_position[1];
            let distance_squared = dx * dx + dz * dz;
            let Some(tile) = position_tile(creature.pose.position) else {
                continue;
            };
            // Java scans x first, then y, and only replaces with a closer
            // target. Keep that tie order without a second map traversal.
            let earlier_tie = distance_squared == closest
                && target_tile.is_some_and(|previous| tile < previous);
            if (distance_squared < closest || earlier_tie)
                && self.trap_has_line_of_sight(
                    kwd,
                    trap_position,
                    [position[0], position[2]],
                )
            {
                closest = distance_squared;
                target = Some(id);
                target_tile = Some(tile);
            }
        }
        target
    }

    /// `findTargetOnTile`: существо на тайле ловушки; чужое и не нейтральное.
    fn trap_target_on_tile(
        &self,
        kwd: &KwdFile,
        owner_id: u8,
        point: Point,
        check_creature_type: bool,
    ) -> Option<WorldCreatureId> {
        for (id, creature) in self.creatures() {
            if position_tile(creature.pose.position) != Some(point) {
                continue;
            }
            let creature_owner = creature.owner_id;
            if creature_owner != owner_id
                && creature_owner != NEUTRAL_PLAYER_ID
                && self.can_set_off_traps(kwd, creature, check_creature_type)
            {
                return Some(id);
            }
        }
        None
    }

    /// `isEnemy` через хранителя владельца; без контроллера — как в Java.
    fn is_enemy_of(&self, owner_id: u8, other_id: u8) -> bool {
        self.keeper(owner_id)
            .map_or(other_id != owner_id && other_id != NEUTRAL_PLAYER_ID, |keeper| {
                keeper.is_enemy(i16::from(other_id))
            })
    }

    /// `canSetOffTraps`: жив, в сознании, не в руке/тюрьме; тип не `IS_HORNY`.
    fn can_set_off_traps(
        &self,
        kwd: &KwdFile,
        creature: &super::WorldCreature,
        check_creature_type: bool,
    ) -> bool {
        if creature.health.is_none_or(|health| health.current <= 0)
            || creature.condition != super::CreatureCondition::Mobile
            || creature.hand_carried()
            || creature.imprisoned
            || creature.is_tortured()
            || creature.tortured_info.is_some()
            || creature.removed
        {
            return false;
        }
        if check_creature_type {
            return kwd
                .creatures
                .as_ref()
                .and_then(|creatures| creatures.get(&creature.creature_id))
                .is_none_or(|definition| definition.flags & creature_flag::IS_HORNY == 0);
        }
        true
    }

    /// `TrapSystem.revealHiddenTraps`/`isRevealed`: враг с
    /// `REVEALS_ADJACENT_TRAPS` в 3×3 раскрывает скрытую ловушку.
    fn reveal_hidden_traps(&mut self, kwd: &KwdFile) {
        for index in 0..self.traps.len() {
            let trap = self.traps[index];
            if !trap.hidden || trap.blueprint || trap.removed {
                continue;
            }
            let Some(point) = trap.point else {
                continue;
            };
            let revealed = self.creatures().any(|(_, creature)| {
                let Some(creature_tile) = position_tile(creature.pose.position) else {
                    return false;
                };
                let dx = i32::from(creature_tile.0) - i32::from(point.0);
                let dy = i32::from(creature_tile.1) - i32::from(point.1);
                dx.abs() <= TRAP_REVEAL_RANGE
                    && dy.abs() <= TRAP_REVEAL_RANGE
                    && self.is_enemy_of(creature.owner_id, trap.owner_id)
                    && self.can_set_off_traps(kwd, creature, false)
                    && kwd
                        .creatures
                        .as_ref()
                        .and_then(|creatures| creatures.get(&creature.creature_id))
                        .is_some_and(|definition| {
                            definition.flags & creature_flag::REVEALS_ADJACENT_TRAPS != 0
                        })
            });
            if revealed {
                self.traps[index].hidden = false;
            }
        }
    }

    /// `PositionSystem.blocksSenses`: выход за карту и `SOLID` закрывают линию.
    fn trap_blocks_senses(&self, kwd: &KwdFile, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return true;
        };
        self.tile(x, y).is_none_or(|tile| {
            self.terrain(kwd, tile).is_some_and(|terrain| {
                terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID)
            })
        })
    }

    /// `PositionSystem.hasLineOfSight` (как `world::combat`): от тайла к тайлу,
    /// через угол линию закрывает любой из двух тайлов возле него.
    fn trap_has_line_of_sight(&self, kwd: &KwdFile, from: [f32; 2], to: [f32; 2]) -> bool {
        let Some(start) = position_tile(from) else {
            return false;
        };
        let (mut x, mut y) = (i32::from(start.0), i32::from(start.1));
        let dx = to[0] - from[0];
        let dz = to[1] - from[1];
        let step_x = if dx > 0.0 { 1 } else { -1 };
        let step_y = if dz > 0.0 { 1 } else { -1 };
        let mut edge_x = if dx == 0.0 {
            f32::MAX
        } else {
            ((x as f32 + step_x as f32 * 0.5) - from[0]) / dx
        };
        let mut edge_y = if dz == 0.0 {
            f32::MAX
        } else {
            ((y as f32 + step_y as f32 * 0.5) - from[1]) / dz
        };
        while edge_x < 1.0 || edge_y < 1.0 {
            let crosses_x = edge_x <= edge_y;
            let crosses_y = edge_y <= edge_x;
            if crosses_x
                && crosses_y
                && (self.trap_blocks_senses(kwd, x + step_x, y)
                    || self.trap_blocks_senses(kwd, x, y + step_y))
            {
                return false;
            }
            if crosses_x {
                x += step_x;
                edge_x += 1.0 / dx.abs();
            }
            if crosses_y {
                y += step_y;
                edge_y += 1.0 / dz.abs();
            }
            if self.trap_blocks_senses(kwd, x, y) {
                return false;
            }
        }
        true
    }
}

/// `TrapSystem.getShotStart`: выстрел начинается перед ловушкой, повёрнутой
/// к жертве, и выше пола на `shotOffset.z`.
fn trap_shot_start(trap_position: [f32; 3], target_position: [f32; 3], offset: [f32; 3]) -> [f32; 3] {
    let mut result = trap_position;
    let forward = [
        target_position[0] - trap_position[0],
        0.0,
        target_position[2] - trap_position[2],
    ];
    let length_squared = forward[0] * forward[0] + forward[2] * forward[2];
    if length_squared > 0.0 {
        let length = length_squared.sqrt();
        result[0] -= forward[0] / length * offset[1];
        result[2] -= forward[2] / length * offset[1];
    }
    result[1] += offset[2];
    result
}


#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog2::{
        shot_flag, trap_flag, Shot, ShotCollideType, ShotDamageType, Trap, TrapTriggerType,
    };
    use ok_assets::kwd::creatures::{
        creature_flag, Creature, CreatureAttributes,
    };
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{Thing, TrapThing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;

    const PLAYER: u8 = 3;
    const ENEMY: u8 = 4;
    const GOOD: u8 = 1;

    fn fixture(player_id: u8, number_of_shots: u8, flags: u32) -> KwdFile {
        KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 1,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(BTreeMap::from([(
                1,
                Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    ..Default::default()
                },
            )])),
            things: Some(vec![Thing::Trap(TrapThing {
                trap_id: 1,
                player_id,
                number_of_shots,
                ..Default::default()
            })]),
            traps: Some(BTreeMap::from([(
                1,
                Trap {
                    mana_usage: 5,
                    mana_cost_to_fire: 40,
                    flags,
                    ..Default::default()
                },
            )])),
            ..Default::default()
        }
    }

    #[test]
    fn trap_visibility_disallows_removed_or_other_keepers_hidden_traps() {
        let kwd = fixture(PLAYER, 0, 0);
        let mut world = World::new(&kwd, &[PLAYER, ENEMY]).unwrap();
        let trap = &mut world.traps[0];
        assert!(trap.is_shown_to(PLAYER));
        assert!(!trap.is_shown_to(ENEMY)); // blueprint
        trap.blueprint = false;
        trap.hidden = true;
        assert!(trap.is_shown_to(PLAYER));
        assert!(!trap.is_shown_to(ENEMY));
        trap.hidden = false;
        assert!(trap.is_shown_to(ENEMY));
        trap.removed = true;
        assert!(!trap.is_shown_to(PLAYER));
        assert!(!trap.is_shown_to(ENEMY));
    }

    /// E12: `setArmed` даёт ловушке `Mana(-manaUsage)`; blueprint её не имеет.
    #[test]
    fn arming_trap_sets_and_clears_mana_usage() {
        let kwd = fixture(PLAYER, 0, 0);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        assert_eq!(world.traps()[0].mana_generation, 0);
        assert!(world.set_trap_armed(&kwd, 0, true));
        assert!(world.traps()[0].armed);
        assert_eq!(world.traps()[0].mana_generation, -5);
        assert!(world.set_trap_armed(&kwd, 0, false));
        assert_eq!(world.traps()[0].mana_generation, 0);
        assert!(!world.set_trap_armed(&kwd, 9, true));
    }

    /// E12: `TrapSystem.payForShot` списывает `manaCostToFire`; без маны
    /// выстрела нет, добрый игрок не платит.
    #[test]
    fn firing_trap_pays_mana_to_fire() {
        let kwd = fixture(PLAYER, 1, trap_flag::REQUIRE_MANA);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);

        assert!(world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 60);

        // 60 < 40? Нет, хватает; повторно тратим и проверяем нехватку.
        assert!(world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 20);
        assert!(!world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 20);
    }

    #[test]
    fn trap_without_require_mana_or_owned_by_good_does_not_pay() {
        let kwd = fixture(PLAYER, 1, 0);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);
        assert!(world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 100);

        let good = fixture(GOOD, 1, trap_flag::REQUIRE_MANA);
        let mut world = World::new(&good, &[GOOD]).unwrap();
        world
            .research
            .keeper_mut(GOOD)
            .expect("хранитель")
            .set_mana(0);
        assert!(world.trap_pay_for_shot(&good, 0));
        assert_eq!(world.keeper(GOOD).unwrap().mana(), 0);
    }

    /// Мир 3×3: ловушка на (1, 1), необязательный враг на (2, 1),
    /// каталоги ловушки и летящего выстрела.
    fn trapping_fixture(
        trap_flags: u32,
        creature_flags: u32,
        trigger_type: u8,
        with_creature: bool,
        threat: u16,
        threat_duration: f32,
    ) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles: [1u8; 9]
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: PLAYER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(BTreeMap::from([(
                1,
                Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    ..Default::default()
                },
            )])),
            things: Some(vec![Thing::Trap(TrapThing {
                pos_x: 1,
                pos_y: 1,
                trap_id: 1,
                player_id: PLAYER,
                number_of_shots: 1,
                ..Default::default()
            })]),
            traps: Some(BTreeMap::from([(
                1,
                Trap {
                    shot_type_id: 1,
                    charge_time: 0.0,
                    recharge_time: 10.0,
                    trigger_type,
                    trigger_data: 5,
                    mana_usage: 5,
                    mana_cost_to_fire: 40,
                    health: 50,
                    health_gain: 10,
                    flags: trap_flags,
                    threat,
                    threat_duration,
                    ..Default::default()
                },
            )])),
            shots: Some(BTreeMap::from([(
                1,
                Shot {
                    shot_id: 1,
                    speed: 1.0,
                    flags: shot_flag::MOVE_TOWARDS_TARGET,
                    health: 5,
                    radius: 0.5,
                    collide_type: ShotCollideType::EnemyCreatures.value(),
                    damage_type: ShotDamageType::HitThing.value(),
                    ..Default::default()
                },
            )])),
            creatures: Some(BTreeMap::from([(
                1,
                Creature {
                    creature_id: 1,
                    flags: creature_flags,
                    attributes: CreatureAttributes {
                        width: 1.0,
                        height: 1.0,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        if with_creature {
            world.push_test_creature([2.0, 1.0], ENEMY, false, false);
        }
        (kwd, world)
    }

    #[test]
    fn traps_skip_torture_victims_in_sight_and_on_the_same_tile() {
        let (kwd, mut world) =
            trapping_fixture(0, 0, TrapTriggerType::LineOfSight.value(), false, 0, 0.0);
        let victim = world.push_test_creature([1.0, 1.0], ENEMY, false, false);
        let trap = world.traps[0];
        assert_eq!(world.trap_target_in_sight(&kwd, &trap, (1, 1), 5), Some(victim));
        assert_eq!(world.trap_target_on_tile(&kwd, PLAYER, (1, 1), true), Some(victim));
        world.creatures[victim.0].tortured = true;
        assert_eq!(world.trap_target_in_sight(&kwd, &trap, (1, 1), 5), None);
        assert_eq!(world.trap_target_on_tile(&kwd, PLAYER, (1, 1), true), None);
    }

    #[test]
    fn sight_trap_breaks_distance_ties_by_tile_x_then_y() {
        let (kwd, mut world) =
            trapping_fixture(0, 0, TrapTriggerType::LineOfSight.value(), false, 0, 0.0);
        world.push_test_creature([2.0, 1.0], ENEMY, false, false);
        world.push_test_creature([1.0, 2.0], ENEMY, false, false);
        let earlier_y = world.push_test_creature([1.0, 0.0], ENEMY, false, false);
        let earlier_x = world.push_test_creature([0.0, 1.0], ENEMY, false, false);
        let trap = world.traps[0];
        assert_eq!(world.trap_target_in_sight(&kwd, &trap, (1, 1), 5), Some(earlier_x));
        world.creatures[earlier_x.0].removed = true;
        assert_eq!(world.trap_target_in_sight(&kwd, &trap, (1, 1), 5), Some(earlier_y));
        assert_eq!(world.trap_target_in_sight(&kwd, &trap, (1, 1), 1), None);
    }

    #[test]
    fn trigger_wave_waits_one_tile_and_skips_diagonals() {
        let (mut kwd, mut world) = trapping_fixture(0, 0, TrapTriggerType::LineOfSight.value(), true, 0, 0.0);
        kwd.traps.as_mut().unwrap().insert(2, Trap {
            trap_id: 2, trigger_type: TrapTriggerType::Trigger.value(),
            shot_type_id: 1, recharge_time: 10.0, ..Default::default()
        });
        let trap = world.traps[0];
        world.traps.push(WorldTrap { point: Some((2, 1)), trap_id: 2, ..trap });
        world.traps.push(WorldTrap { point: Some((1, 2)), recharged_time: 0.1, ..trap });
        world.traps.push(WorldTrap { point: Some((2, 0)), owner_id: ENEMY, ..trap });
        world.tick_traps(&kwd, 0.0);
        assert_eq!(world.trigger_waves.len(), 1);
        assert_eq!(world.traps[0].recharged_time, 0.0);
        world.spread_trigger_waves(&kwd, 0.49, 2.0);
        assert_eq!(world.traps[0].recharged_time, 0.0);
        world.spread_trigger_waves(&kwd, 0.5, 2.0);
        assert_eq!(world.traps[0].recharged_time, 10.5);
        assert_eq!(world.traps[2].recharged_time, 0.1);
        assert_eq!(world.traps[3].recharged_time, 0.0);
        assert!(world.trigger_waves.is_empty());
    }

    #[test]
    fn closed_door_requires_mana_and_obeys_cooldown() {
        use ok_assets::kwd::catalog2::Door;
        let (mut kwd, mut world) = trapping_fixture(trap_flag::REQUIRE_MANA, 0,
            TrapTriggerType::LineOfSight.value(), true, 0, 0.0);
        world.traps[0].removed = true;
        kwd.doors = Some([(1, Door { door_id: 1, health: 100, flags: 0x0040,
            trap_type_id: 1, ..Door::default() })].into());
        let door = world.add_door_blueprint(&kwd, (1, 1), 1, PLAYER).unwrap();
        world.build_door(door);
        world.research.keeper_mut(PLAYER).unwrap().set_mana(0);
        world.tick_traps(&kwd, 0.0);
        assert!(world.shots().is_empty());
        world.research.keeper_mut(PLAYER).unwrap().set_mana(100);
        world.door_mut(door).unwrap().open = true;
        world.tick_traps(&kwd, 0.1);
        assert!(world.shots().is_empty());
        world.door_mut(door).unwrap().open = false;
        world.tick_traps(&kwd, 0.2);
        world.tick_traps(&kwd, 0.3);
        assert_eq!(world.shots().len(), 1);
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 60);
        assert_eq!(world.shots()[0].shooter, Some(super::super::ShotSource::Door(door)));
    }

    /// U29: взведённая ловушка выбирает врага по LOS, заряжается и стреляет,
    /// списывая `manaCostToFire`; перезарядка не даёт стрелять каждый такт.
    #[test]
    fn trap_fires_at_enemy_and_pays_mana() {
        let (kwd, mut world) =
            trapping_fixture(trap_flag::REQUIRE_MANA, 0, TrapTriggerType::LineOfSight.value(), true, 0, 0.0);
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);
        world.tick_traps(&kwd, 0.0);

        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 60);
        assert_eq!(world.shots().len(), 1);
        let shot = &world.shots()[0];
        assert_eq!(shot.shot_id, 1);
        assert_eq!(shot.owner_id, PLAYER);
        assert_eq!(shot.target, Some(WorldCreatureId(0)));
        assert_eq!(world.traps()[0].recharged_time, 10.0);
        assert_eq!(world.traps()[0].charge_start_time, None);

        // Перезарядка: на 0.5 с ловушка молчит.
        world.tick_traps(&kwd, 0.5);
        assert_eq!(world.shots().len(), 1);
    }

    /// `TrapSystem.fire`: при `threat > 0` и `threatDuration > 0` ловушка
    /// получает `Threat`, `processTrap` снимает его по `threatEndTime`.
    #[test]
    fn trap_fire_sets_threat_and_clears_it_after_duration() {
        let (kwd, mut world) = trapping_fixture(
            trap_flag::REQUIRE_MANA,
            0,
            TrapTriggerType::LineOfSight.value(),
            true,
            10,
            0.5,
        );
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);
        world.tick_traps(&kwd, 0.0);
        assert_eq!(world.traps()[0].threat, 10);
        assert_eq!(world.traps()[0].threat_end_time, 0.5);

        // До истечения `Threat` живёт, хотя ловушка на перезарядке.
        world.tick_traps(&kwd, 0.4);
        assert_eq!(world.traps()[0].threat, 10);
        // По `threatEndTime` компонент снимается.
        world.tick_traps(&kwd, 0.5);
        assert_eq!(world.traps()[0].threat, 0);
    }

    /// `TrapSystem.fire`: без положительных `threat`/`threatDuration`
    /// компонент `Threat` не создаётся.
    #[test]
    fn trap_fire_without_threat_fields_creates_no_threat() {
        let (kwd, mut world) =
            trapping_fixture(trap_flag::REQUIRE_MANA, 0, TrapTriggerType::LineOfSight.value(), true, 0, 1.0);
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);
        world.tick_traps(&kwd, 0.0);
        assert_eq!(world.traps()[0].threat, 0);

        let (kwd, mut world) =
            trapping_fixture(trap_flag::REQUIRE_MANA, 0, TrapTriggerType::LineOfSight.value(), true, 10, 0.0);
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);
        world.tick_traps(&kwd, 0.0);
        assert_eq!(world.traps()[0].threat, 0);
    }

    /// U29: без маны выстрела нет, заряд сохраняется и попытка повторяется.
    #[test]
    fn trap_without_mana_keeps_charging() {
        let (kwd, mut world) =
            trapping_fixture(trap_flag::REQUIRE_MANA, 0, TrapTriggerType::LineOfSight.value(), true, 0, 0.0);
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(20);
        world.tick_traps(&kwd, 0.0);
        assert!(world.shots().is_empty());
        assert_eq!(world.traps()[0].charge_start_time, Some(0.0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 20);

        world.tick_traps(&kwd, 1.0);
        assert!(world.shots().is_empty());
        assert_eq!(world.traps()[0].charge_start_time, Some(0.0));
    }

    /// U29: `HealthGain` — раз в секунду по фиксированному такту.
    #[test]
    fn trap_regenerates_health_once_per_second() {
        let (kwd, mut world) =
            trapping_fixture(0, 0, TrapTriggerType::None.value(), false, 0, 0.0);
        world.traps[0].health = 20;

        world.tick_traps(&kwd, 0.0);
        assert_eq!(world.traps()[0].health, 20);
        assert_eq!(world.traps()[0].health_gain_time, Some(1.0));
        world.tick_traps(&kwd, 0.5);
        assert_eq!(world.traps()[0].health, 20);
        world.tick_traps(&kwd, 1.0);
        assert_eq!(world.traps()[0].health, 30);
        world.tick_traps(&kwd, 2.0);
        assert_eq!(world.traps()[0].health, 40);
    }

    /// U29: враг с `REVEALS_ADJACENT_TRAPS` раскрывает скрытую ловушку.
    #[test]
    fn hidden_trap_is_revealed_by_adjacent_enemy() {
        let (kwd, mut world) = trapping_fixture(
            trap_flag::INVISIBLE,
            creature_flag::REVEALS_ADJACENT_TRAPS,
            TrapTriggerType::None.value(),
            true,
            0,
            0.0,
        );
        assert!(world.traps()[0].hidden);
        world.tick_traps(&kwd, 0.0);
        assert!(!world.traps()[0].hidden);

        let (kwd, mut world) =
            trapping_fixture(trap_flag::INVISIBLE, 0, TrapTriggerType::None.value(), true, 0, 0.0);
        world.tick_traps(&kwd, 0.0);
        assert!(world.traps()[0].hidden);
    }
}
