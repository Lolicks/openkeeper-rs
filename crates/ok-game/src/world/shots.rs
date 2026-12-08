//! Порт `ShotSystem` и `ShotsController` (OpenKeeper, GPL-3.0-or-later).
//!
//! Летящий выстрел — сущность с `Position` и `ShotFlight` (id, владелец,
//! стрелок, цель, скорость, начало, дальность, запас хода в тактах).
//! Каждый такт логики (`ShotSystem.processTick`) выстрел делает один ход:
//! проверяет дальность, перемещается шагами не больше четверти тайла, ищет
//! существо на пути, наносит урон по `DamageType`, оставляет дочерние
//! выстрелы (`shot_data`) при попадании в существо/стену, смерти или
//! истечении и исчезает по флагам `DIE_WHEN_HIT_*`/`DIE_OVER_TIME`. Урон
//! копится в `Damage` и применяется ближайшим `HealthSystem`, как в Java.
//!
//! Эффекты (`GameEventService.emitEffect`) не перенесены: шины событий
//! `GameEventType` в порте ещё нет (U34). Дочерние выстрелы поддерживаются,
//! если id есть в каталоге `Shots.kwd`. Вода/лава: Java `ShotSystem` их не
//! обрабатывает, здесь попадание включается флагами `HIT_WATER`/`HIT_LAVA`
//! и оставляет `hit_water_shot_id`/`hit_lava_shot_id`.

use ok_assets::kwd::catalog::object_flag;
use ok_assets::kwd::catalog2::{
    shot_flag, shot_process_flag, Shot, ShotAttackCategory, ShotCollideType,
    ShotDamageType, ShotProcessType,
};
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

use super::{
    GameEvent, GameEventEntity, GameEventType, ThingFlag, World, WorldCreatureId, WorldDoorId,
    WorldObjectId, NEUTRAL_PLAYER_ID,
};
use crate::movement::position_tile;

/// `ShotFlightRules.MAX_STEP`: шаг не больше четверти тайла.
const MAX_STEP: f32 = 0.25;
/// `ShotFlightRules.MAX_STEPS`.
const MAX_STEPS: i32 = 16;

/// Порт `ShotFlight.shooter`: выстрел выпущен существом или ловушкой.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotSource {
    Creature(WorldCreatureId),
    Trap(usize),
}

/// Порт `Position` + `ShotFlight` летящего выстрела.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldShot {
    pub shot_id: u8,
    pub owner_id: u8,
    /// `ShotFlight.shooter`; `None` — выстрел без стрелка (заклинание).
    pub shooter: Option<ShotSource>,
    /// `ShotFlight.target`: существо, в которое целились.
    pub target: Option<WorldCreatureId>,
    pub shot_data1: i32,
    pub shot_data2: i32,
    /// `ShotFlight.velocity`: тайлов за ход.
    pub velocity: [f32; 3],
    /// `ShotFlight.start`.
    pub start: [f32; 3],
    /// `ShotFlight.maxRange`: 0 — без ограничения.
    pub max_range: f32,
    /// `ShotFlight.health`: сколько ходов осталось.
    pub health: i32,
    /// `Position.position`.
    pub position: [f32; 3],
    /// `Position.rotation` (`FastMath.atan2(velocity.x, velocity.z)`).
    pub rotation: f32,
}

/// Точка попадания площадного урона (`EntityId` в Java).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AreaTarget {
    Creature(WorldCreatureId),
    Object(WorldObjectId),
    Door(WorldDoorId),
    Trap(usize),
}

impl World {
    /// Порт `ShotSystem.processTick`: один ход каждого выстрела. Новые
    /// дочерние выстрелы вступают в игру со следующего такта, как
    /// `EntitySet.applyChanges()` в Java.
    pub fn tick_shots(&mut self, kwd: &KwdFile, _tpf: f32) {
        let shots = std::mem::take(&mut self.shots);
        for shot in shots {
            if let Some(shot) = self.process_shot(kwd, shot) {
                self.shots.push(shot);
            }
        }
    }

    /// Порт `ShotsController.addShot`.
    pub fn add_shot(&mut self, shot: WorldShot) {
        self.shots.push(shot);
    }

    /// Порт `ShotsController.fireShot`: летящий выстрел к цели. `false`, если
    /// выстрел не летает (`MOVE_TOWARDS_TARGET` и скорость > 0) или у цели
    /// нет позиции — тогда вызывающий делает мгновенный выстрел.
    pub fn fire_shot(
        &mut self,
        kwd: &KwdFile,
        shot_id: u8,
        shot_data1: i32,
        shot_data2: i32,
        owner_id: u8,
        position: [f32; 3],
        target: Option<WorldCreatureId>,
        shooter: Option<ShotSource>,
        max_range: f32,
    ) -> bool {
        let Some(definition) = kwd.shots.as_ref().and_then(|shots| shots.get(&shot_id)) else {
            return false;
        };
        let target_position = self.shot_aim_point(target);
        let flying = definition.flags & shot_flag::MOVE_TOWARDS_TARGET != 0
            && definition.speed > 0.0;
        if !flying || target_position.is_none() {
            return false;
        }
        let velocity = shot_aim(position, target_position.unwrap(), definition.speed);
        self.shots.push(WorldShot {
            shot_id,
            owner_id,
            shooter,
            target,
            shot_data1,
            shot_data2,
            velocity,
            start: position,
            max_range,
            health: i32::from(definition.health),
            position,
            rotation: velocity[0].atan2(velocity[2]),
        });
        true
    }

    /// Порт `ShotsController.createShot`: мгновенный выстрел (`Pressure`/
    /// `Trigger` ловушки) — урон сразу, без летящей сущности. `process`
    /// (заклинания/эффекты) не перенесён.
    pub fn create_shot(
        &mut self,
        kwd: &KwdFile,
        shot_id: u8,
        shot_data1: i32,
        shot_data2: i32,
        owner_id: u8,
        position: [f32; 3],
        target: Option<WorldCreatureId>,
        shooter: Option<ShotSource>,
    ) -> bool {
        let Some(definition) = kwd.shots.as_ref().and_then(|shots| shots.get(&shot_id)) else {
            return false;
        };
        // Выстрел существа по цели не обрабатывается здесь: ближний бой
        // наносит урон сам, иначе он был бы двойным.
        if matches!(shooter, Some(ShotSource::Creature(_)))
            && definition.collide_type != ShotCollideType::OwnCreatures.value()
        {
            return false;
        }
        let shot = WorldShot {
            shot_id,
            owner_id,
            shooter,
            target,
            shot_data1,
            shot_data2,
            velocity: [0.0; 3],
            start: position,
            max_range: 0.0,
            health: i32::from(definition.health),
            position,
            rotation: 0.0,
        };
        // `ShotsController.createShot`: `notifyShotHit` до урона.
        if let Some(target) = target {
            self.notify_shot_hit(kwd, shot_id, target);
        }
        self.shot_hit_thing_damage(definition, &shot, target);
        self.shot_damage_area(kwd, definition, &shot);
        true
    }

    /// `ShotsController.notifyShotHit`: `SHOT_HIT` о типе выстрела и типе
    /// цели; в Java `emitAt` кладёт в `targetKind`/`targetId` вид цели
    /// (здесь — существо и его `creatureId`), позиция — цель.
    fn notify_shot_hit(&mut self, kwd: &KwdFile, shot_id: u8, target: WorldCreatureId) {
        let Some(target_type_id) = self.creature_type_id(target) else {
            return;
        };
        let Some(position) = self.creature(target).map(|creature| creature.position()) else {
            return;
        };
        let material = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&target_type_id))
            .map(|definition| definition.material);
        let mut event = GameEvent::new(GameEventType::ShotHit);
        event.subject_kind = Some(ThingFlag::Shot);
        event.subject_id = i32::from(shot_id);
        event.target_kind = Some(ThingFlag::Creature);
        event.target_id = i32::from(target_type_id);
        event.target_material = material;
        event.entity = Some(GameEventEntity::Creature(target));
        event = event.at_position(position);
        self.emit_game_event(event);
    }

    /// `ShotsController.getAimPoint`: середина существа по высоте.
    fn shot_aim_point(&self, target: Option<WorldCreatureId>) -> Option<[f32; 3]> {
        let target = target?;
        let creature = self.creature(target)?;
        let position = creature.position();
        Some([
            position[0],
            position[1] + creature.height / 2.0,
            position[2],
        ])
    }

    fn process_shot(&mut self, kwd: &KwdFile, mut shot: WorldShot) -> Option<WorldShot> {
        let Some(definition) = kwd.shots.as_ref().and_then(|shots| shots.get(&shot.shot_id))
        else {
            return None;
        };
        let mut health = shot.health;
        if shot_is_out_of_range(shot.start, shot.position, shot.max_range) {
            health = 0;
        }
        // `ShotProcessFlag.CONSTANT` вызывает `process` каждый ход
        // (заклинания/газ); процессоры `ShotProcessType` в порте ещё не
        // перенесены (U34/U28), поэтому здесь только урон и полёт.

        let mut thing = None;
        if definition.parsed_process_type() == Some(ShotProcessType::InstantaneousHit) {
            if let Some(target) = shot.target {
                if let Some(creature) = self.creature(target).filter(|creature| !creature.removed)
                {
                    shot.position = creature.position();
                    thing = Some(target);
                } else {
                    health = 0;
                }
            } else {
                health = 0;
            }
        }
        if thing.is_none() {
            thing = self.find_thing_hit(kwd, definition, &shot, shot.position);
        }
        if let Some(target) = thing {
            self.create_child_shot(kwd, &shot, definition.hit_thing_shot_id, shot.position);
            self.shot_hit_thing_damage(definition, &shot, Some(target));
            if definition.flags & shot_flag::DIE_WHEN_HIT_THING != 0 {
                health = 0;
            }
        }
        self.shot_damage_area(kwd, definition, &shot);

        let mut velocity = shot.velocity;
        if thing.is_none() {
            let halfway = [
                shot.position[0] + velocity[0] * 0.5,
                shot.position[1] + velocity[1] * 0.5,
                shot.position[2] + velocity[2] * 0.5,
            ];
            if self.find_thing_hit(kwd, definition, &shot, halfway).is_some() {
                velocity = [velocity[0] * 0.5, velocity[1] * 0.5, velocity[2] * 0.5];
            }
        }
        let (move_position, hit_wall) = self.shot_move(kwd, shot.position, velocity);
        if hit_wall {
            self.create_child_shot(kwd, &shot, definition.hit_solid_shot_id, move_position);
            if definition.flags & shot_flag::DIE_WHEN_HIT_SOLID != 0 {
                return None;
            }
        } else if let Some(child_id) =
            self.shot_terrain_hit(kwd, definition, &shot, move_position)
        {
            self.create_child_shot(kwd, &shot, child_id, move_position);
            return None;
        }

        if definition.flags & shot_flag::DIE_OVER_TIME != 0 {
            health -= 1;
        }
        if health < 1 {
            self.create_child_shot(kwd, &shot, definition.death_shot_id, move_position);
            return None;
        }
        shot.health = health;
        if !hit_wall {
            shot.position = move_position;
        }
        Some(shot)
    }

    /// `ShotsController.createChildShot`: новый выстрел сохраняет данные,
    /// стрелка и цель старого, летит с нулевой скоростью.
    fn create_child_shot(&mut self, kwd: &KwdFile, shot: &WorldShot, child_id: u8, position: [f32; 3]) {
        if child_id == 0 {
            return;
        }
        let Some(child) = kwd.shots.as_ref().and_then(|shots| shots.get(&child_id)) else {
            return;
        };
        self.shots.push(WorldShot {
            shot_id: child_id,
            owner_id: shot.owner_id,
            shooter: shot.shooter,
            target: shot.target,
            shot_data1: shot.shot_data1,
            shot_data2: shot.shot_data2,
            velocity: [0.0; 3],
            start: position,
            max_range: 0.0,
            health: i32::from(child.health),
            position,
            rotation: 0.0,
        });
    }

    /// `ShotSystem.findThingHit`: первое существо, которого касается выстрел.
    fn find_thing_hit(
        &self,
        kwd: &KwdFile,
        shot: &Shot,
        flight: &WorldShot,
        position: [f32; 3],
    ) -> Option<WorldCreatureId> {
        let Some(collide) = shot.parsed_collide_type() else {
            return None;
        };
        if collide == ShotCollideType::None {
            return None;
        }
        // Выстрел не ранит своего стрелка; выстрел в самого стрелка ранит
        // только его (лечение самого себя).
        let cast_on_shooter = matches!(
            (flight.shooter, flight.target),
            (Some(ShotSource::Creature(shooter)), Some(target)) if shooter == target
        );
        for (id, creature) in self.creatures() {
            let is_shooter = flight.shooter == Some(ShotSource::Creature(id));
            if is_shooter != cast_on_shooter {
                continue;
            }
            if self.shot_is_hit(kwd, shot, flight, position, creature) {
                return Some(id);
            }
        }
        None
    }

    fn shot_is_hit(
        &self,
        kwd: &KwdFile,
        shot: &Shot,
        flight: &WorldShot,
        position: [f32; 3],
        creature: &super::WorldCreature,
    ) -> bool {
        if !self.shot_collides_with(shot, flight.owner_id, creature) {
            return false;
        }
        let thing = creature.position();
        let width = kwd
            .creatures
            .as_ref()
            .and_then(|creatures| creatures.get(&creature.creature_id))
            .map_or(0.0, |definition| definition.attributes.width);
        shot_touches(position, shot.radius, thing, width, creature.height)
    }

    /// `ShotSystem.collidesWith` по `CollideType`.
    fn shot_collides_with(
        &self,
        shot: &Shot,
        shot_owner: u8,
        creature: &super::WorldCreature,
    ) -> bool {
        let Some(collide) = shot.parsed_collide_type() else {
            return false;
        };
        if collide == ShotCollideType::DeadBodies {
            return creature.condition == super::CreatureCondition::Dead;
        }
        if creature.health.is_none_or(|health| health.current <= 0) || creature.removed {
            return false;
        }
        match collide {
            ShotCollideType::OwnCreatures => creature.owner_id == shot_owner,
            ShotCollideType::EnemyCreatures => {
                self.shot_is_enemy(shot_owner, creature.owner_id)
            }
            ShotCollideType::AllCreatures => {
                creature.owner_id == shot_owner
                    || self.shot_is_enemy(shot_owner, creature.owner_id)
            }
            _ => false,
        }
    }

    /// `isEnemy` выстрела через хранителя владельца.
    fn shot_is_enemy(&self, owner_id: u8, other_id: u8) -> bool {
        self.keeper(owner_id)
            .map_or(other_id != owner_id && other_id != NEUTRAL_PLAYER_ID, |keeper| {
                keeper.is_enemy(i16::from(other_id))
            })
    }

    /// `ShotSystem.move`: шаги не больше четверти тайла; стена — шаг назад.
    fn shot_move(
        &self,
        kwd: &KwdFile,
        position: [f32; 3],
        velocity: [f32; 3],
    ) -> ([f32; 3], bool) {
        let steps = shot_get_steps(velocity);
        let step = [
            velocity[0] / steps as f32,
            velocity[1] / steps as f32,
            velocity[2] / steps as f32,
        ];
        let mut result = position;
        for _ in 0..steps {
            result = [
                result[0] + step[0],
                result[1] + step[1],
                result[2] + step[2],
            ];
            if self.shot_is_solid(kwd, result) {
                return (
                    [result[0] - step[0], result[1] - step[1], result[2] - step[2]],
                    true,
                );
            }
        }
        (result, false)
    }

    /// `ShotSystem.isSolid`: вне карты или `TerrainFlag.SOLID`.
    fn shot_is_solid(&self, kwd: &KwdFile, position: [f32; 3]) -> bool {
        let Some(point) = position_tile([position[0], position[2]]) else {
            return true;
        };
        self.tile(point.0, point.1).is_none_or(|tile| {
            self.terrain(kwd, tile).is_some_and(|terrain| {
                terrain.has_flag(terrain_flag::SOLID)
            })
        })
    }

    /// Попадание в воду/лаву по флагам `HIT_WATER`/`HIT_LAVA`; возвращает id
    /// дочернего выстрела (0 — без него), если выстрел вошёл в такой тайл.
    fn shot_terrain_hit(
        &self,
        kwd: &KwdFile,
        shot: &Shot,
        flight: &WorldShot,
        position: [f32; 3],
    ) -> Option<u8> {
        let from = position_tile([flight.position[0], flight.position[2]]);
        let to = position_tile([position[0], position[2]]);
        if from == to {
            return None;
        }
        let point = to?;
        let tile = self.tile(point.0, point.1)?;
        let flags = self.terrain(kwd, tile).map_or(0, |terrain| terrain.flags);
        if flags & terrain_flag::WATER != 0
            && shot.shot_process_flags & shot_process_flag::HIT_WATER != 0
        {
            return Some(shot.hit_water_shot_id);
        }
        if flags & terrain_flag::LAVA != 0
            && shot.shot_process_flags & shot_process_flag::HIT_LAVA != 0
        {
            return Some(shot.hit_lava_shot_id);
        }
        None
    }

    /// `ShotsController.hit`: `HIT_THING` — урон `shot_data1` цели.
    fn shot_hit_thing_damage(
        &mut self,
        shot: &Shot,
        flight: &WorldShot,
        target: Option<WorldCreatureId>,
    ) {
        if shot.parsed_damage_type() != Some(ShotDamageType::HitThing)
            || flight.shot_data1 <= 0
        {
            return;
        }
        if let Some(target) = target {
            self.set_damage(target, flight.shot_data1);
        }
    }

    /// `ShotsController.damageArea` по `DamageType`.
    fn shot_damage_area(&mut self, kwd: &KwdFile, shot: &Shot, flight: &WorldShot) {
        match shot.parsed_damage_type() {
            Some(ShotDamageType::Constant) => {
                self.shot_damage_creatures(flight);
            }
            Some(ShotDamageType::RangeFromOrigin) if flight.shot_data2 > 0 => {
                self.shot_damage_from_origin(kwd, shot, flight);
            }
            _ => {}
        }
    }

    /// `damageCreatures`: полный урон всем чужим существам в квадрате
    /// `x-r .. x+r-1`, `y-r .. y+r-1`.
    fn shot_damage_creatures(&mut self, flight: &WorldShot) {
        let Some(tile) = position_tile([flight.position[0], flight.position[2]]) else {
            return;
        };
        let radius = flight.shot_data2;
        if radius < 0 {
            return;
        }
        let (x0, x1) = (i32::from(tile.0) - radius, i32::from(tile.0) + radius);
        let (y0, y1) = (i32::from(tile.1) - radius, i32::from(tile.1) + radius);
        let mut hits = Vec::new();
        for (id, creature) in self.creatures() {
            let Some(creature_tile) = position_tile(creature.pose.position) else {
                continue;
            };
            if (x0..x1).contains(&i32::from(creature_tile.0))
                && (y0..y1).contains(&i32::from(creature_tile.1))
                && creature.owner_id != flight.owner_id
                && creature.health.is_some_and(|health| health.current > 0)
            {
                hits.push(id);
            }
        }
        for id in hits {
            self.set_damage(id, flight.shot_data1);
        }
    }

    /// `damageFromOrigin`: урон убывает по мере расстояния от выстрела,
    /// обходя тайлы построчно; объекты/двери/ловушки тоже, кроме газов.
    fn shot_damage_from_origin(&mut self, kwd: &KwdFile, shot: &Shot, flight: &WorldShot) {
        let Some(tile) = position_tile([flight.position[0], flight.position[2]]) else {
            return;
        };
        let radius = flight.shot_data2;
        let gas = shot.parsed_attack_category() == Some(ShotAttackCategory::Gas);
        let mut hits = Vec::new();
        for y in (i32::from(tile.1) - radius)..=(i32::from(tile.1) + radius) {
            for x in (i32::from(tile.0) - radius)..=(i32::from(tile.0) + radius) {
                let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                    continue;
                };
                hits.extend(self.shot_area_targets_at(kwd, (x, y), flight.owner_id, gas));
            }
        }
        let mut damage = flight.shot_data1;
        for (target, position) in hits {
            let dx = position[0] - flight.position[0];
            let dz = position[2] - flight.position[2];
            let distance = (dx * dx + dz * dz).sqrt();
            if distance >= radius as f32 {
                continue;
            }
            damage = (damage as f32 * (radius as f32 - distance) / radius as f32) as i32;
            if damage == 0 {
                return;
            }
            match target {
                AreaTarget::Creature(id) => self.set_damage(id, damage),
                AreaTarget::Object(id) => {
                    self.damage_object(id, damage);
                }
                AreaTarget::Door(id) => {
                    self.damage_door(id, damage);
                }
                AreaTarget::Trap(index) => {
                    let trap = &mut self.traps[index];
                    trap.health = (trap.health - damage).max(0);
                }
            }
        }
    }

    /// Всё, что стоит на тайле и может получить урон от источника.
    fn shot_area_targets_at(
        &self,
        kwd: &KwdFile,
        point: (u16, u16),
        owner_id: u8,
        gas: bool,
    ) -> Vec<(AreaTarget, [f32; 3])> {
        let mut targets = Vec::new();
        for (id, creature) in self.creatures() {
            if position_tile(creature.pose.position) == Some(point)
                && creature.owner_id != owner_id
                && creature.health.is_some_and(|health| health.current > 0)
            {
                targets.push((AreaTarget::Creature(id), creature.position()));
            }
        }
        for (id, object) in self.objects() {
            if object.owner_id == owner_id || object.health.is_none() {
                continue;
            }
            let damageable = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object.object_id))
                .is_some_and(|definition| definition.flags & object_flag::DAMAGEABLE != 0);
            if damageable
                && position_tile([object.position[0], object.position[2]]) == Some(point)
            {
                targets.push((AreaTarget::Object(id), object.position));
            }
        }
        if !gas {
            for (id, door) in self.doors_at(point) {
                if door.owner_id != owner_id
                    && door.health.is_some_and(|health| health.current > 0)
                {
                    targets.push((
                        AreaTarget::Door(id),
                        [f32::from(point.0), super::FLOOR_HEIGHT, f32::from(point.1)],
                    ));
                }
            }
            for (index, trap) in self.traps.iter().enumerate() {
                if trap.point == Some(point) && trap.owner_id != owner_id && trap.health > 0 {
                    targets.push((
                        AreaTarget::Trap(index),
                        [f32::from(point.0), super::FLOOR_HEIGHT, f32::from(point.1)],
                    ));
                }
            }
        }
        targets
    }
}

/// `ShotFlightRules.getSteps`: `min(16, (int)(length / 0.25) + 1)`, минимум 1.
fn shot_get_steps(velocity: [f32; 3]) -> i32 {
    let length = (velocity[0] * velocity[0]
        + velocity[1] * velocity[1]
        + velocity[2] * velocity[2])
        .sqrt();
    (((length / MAX_STEP) as i32) + 1).clamp(1, MAX_STEPS)
}

/// `ShotFlightRules.aim`: единичное направление, умноженное на скорость.
fn shot_aim(from: [f32; 3], to: [f32; 3], speed: f32) -> [f32; 3] {
    let direction = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let length_squared =
        direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2];
    if length_squared == 0.0 {
        return direction;
    }
    let length = length_squared.sqrt();
    [
        direction[0] / length * speed,
        direction[1] / length * speed,
        direction[2] / length * speed,
    ]
}

/// `ShotFlightRules.touches`: выстрел и вещь — коробки.
fn shot_touches(
    shot_position: [f32; 3],
    shot_radius: f32,
    thing_position: [f32; 3],
    thing_width: f32,
    thing_height: f32,
) -> bool {
    let shot_size = shot_radius * 2.0;
    let reach = (shot_size + thing_width) / 2.0;
    (shot_position[0] - thing_position[0]).abs() < reach
        && (shot_position[2] - thing_position[2]).abs() < reach
        && (shot_position[1] - thing_position[1]).abs() < shot_size + thing_height
}

/// `ShotFlightRules.isOutOfRange`: только расстояние по полу.
fn shot_is_out_of_range(start: [f32; 3], position: [f32; 3], max_range: f32) -> bool {
    if max_range <= 0.0 {
        return false;
    }
    let dx = position[0] - start[0];
    let dz = position[2] - start[2];
    dx * dx + dz * dz > max_range * max_range
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog2::{
        shot_flag, shot_process_flag, Shot, ShotCollideType, ShotDamageType,
    };
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::world::World;

    const PLAYER: u8 = 3;
    const ENEMY: u8 = 4;

    fn terrain(id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id: id,
            flags,
            ..Default::default()
        }
    }

    fn shot_definition(
        shot_id: u8,
        flags: u32,
        process_flags: u32,
        health: u16,
        damage_type: ShotDamageType,
        collide_type: ShotCollideType,
    ) -> Shot {
        Shot {
            shot_id,
            flags,
            shot_process_flags: process_flags,
            health,
            radius: 0.5,
            damage_type: damage_type.value(),
            collide_type: collide_type.value(),
            speed: 1.0,
            ..Default::default()
        }
    }

    fn world_with(width: u16, tile_terrains: Vec<u8>, shots: Vec<Shot>) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: u32::from(width),
                height: 1,
                tiles: tile_terrains
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: PLAYER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(BTreeMap::from([
                (1, terrain(1, terrain_flag::OWNABLE)),
                (2, terrain(2, terrain_flag::SOLID)),
                (3, terrain(3, terrain_flag::WATER)),
                (4, terrain(4, terrain_flag::LAVA)),
            ])),
            shots: Some(
                shots
                    .into_iter()
                    .map(|shot| (shot.shot_id, shot))
                    .collect(),
            ),
            creatures: Some(BTreeMap::from([(
                1,
                Creature {
                    creature_id: 1,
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
        let world = World::new(&kwd, &[PLAYER]).unwrap();
        (kwd, world)
    }

    fn shot_at(position: [f32; 3], velocity: [f32; 3], health: i32) -> WorldShot {
        WorldShot {
            shot_id: 1,
            owner_id: PLAYER,
            shooter: None,
            target: None,
            shot_data1: 10,
            shot_data2: 0,
            velocity,
            start: position,
            max_range: 0.0,
            health,
            position,
            rotation: 0.0,
        }
    }

    /// U28: полёт, попадание в существо и урон через `Damage`/`Health`.
    #[test]
    fn shot_flies_and_damages_enemy_creature() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![shot_definition(
                1,
                shot_flag::DIE_WHEN_HIT_THING,
                0,
                5,
                ShotDamageType::HitThing,
                ShotCollideType::EnemyCreatures,
            )],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.add_shot(shot_at([0.0, 1.0, 0.0], [0.5, 0.0, 0.0], 5));
        for _ in 0..12 {
            world.tick_shots(&kwd, 1.0 / 30.0);
        }

        assert_eq!(world.creature(enemy).unwrap().damage(), Some(10));
        assert!(world.shots().is_empty());
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creature(enemy).unwrap().health.unwrap().current, 90);
    }

    /// `ShotsController.notifyShotHit`: мгновенный выстрел публикует
    /// `SHOT_HIT` с типом цели (creatureId), а не номером экземпляра.
    #[test]
    fn instant_shot_publishes_shot_hit_event() {
        use crate::world::{GameEventEntity, GameEventType, ThingFlag};

        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![shot_definition(
                1,
                0,
                0,
                5,
                ShotDamageType::HitThing,
                ShotCollideType::EnemyCreatures,
            )],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.creatures[enemy.0].creature_id = 7;
        world.take_game_events();

        assert!(world.create_shot(
            &kwd,
            1,
            10,
            0,
            ENEMY,
            [0.0, 1.0, 0.0],
            Some(enemy),
            None,
        ));

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.event_type, GameEventType::ShotHit);
        assert_eq!(event.subject_kind, Some(ThingFlag::Shot));
        assert_eq!(event.subject_id, 1);
        assert_eq!(event.target_kind, Some(ThingFlag::Creature));
        assert_eq!(event.target_id, 7);
        assert_eq!(event.entity, Some(GameEventEntity::Creature(enemy)));
        assert_eq!(event.tile, Some((2, 0)));
    }

    /// U28: стена останавливает выстрел; `DIE_WHEN_HIT_SOLID` удаляет его.
    #[test]
    fn shot_dies_on_solid_wall() {
        let (kwd, mut world) = world_with(
            4,
            vec![1, 1, 2, 1],
            vec![shot_definition(
                1,
                shot_flag::DIE_WHEN_HIT_SOLID,
                0,
                5,
                ShotDamageType::None,
                ShotCollideType::None,
            )],
        );
        world.add_shot(shot_at([0.5, 1.0, 0.0], [2.0, 0.0, 0.0], 5));
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert!(world.shots().is_empty());
    }

    /// U28: вода и лава по флагам `HIT_WATER`/`HIT_LAVA` оставляют дочерний
    /// выстрел и снимают летящий.
    #[test]
    fn shot_hits_water_and_lava_by_flags() {
        let mut water = shot_definition(
            1,
            0,
            shot_process_flag::HIT_WATER,
            5,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        water.hit_water_shot_id = 3;
        let (kwd, mut world) = world_with(
            3,
            vec![1, 3, 1],
            vec![
                water,
                shot_definition(
                    3,
                    0,
                    0,
                    2,
                    ShotDamageType::None,
                    ShotCollideType::None,
                ),
            ],
        );
        world.add_shot(shot_at([0.1, 1.0, 0.0], [1.0, 0.0, 0.0], 5));
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        assert_eq!(world.shots()[0].shot_id, 3);

        let mut lava = shot_definition(
            1,
            0,
            shot_process_flag::HIT_LAVA,
            5,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        lava.hit_lava_shot_id = 4;
        let (kwd, mut world) = world_with(
            3,
            vec![1, 4, 1],
            vec![
                lava,
                shot_definition(
                    4,
                    0,
                    0,
                    2,
                    ShotDamageType::None,
                    ShotCollideType::None,
                ),
            ],
        );
        world.add_shot(shot_at([0.1, 1.0, 0.0], [1.0, 0.0, 0.0], 5));
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        assert_eq!(world.shots()[0].shot_id, 4);
    }

    /// U28: `DIE_OVER_TIME` — истечение по тактам; на смерти остаётся
    /// дочерний `death_shot_id` с данными и целью родителя.
    #[test]
    fn shot_expires_and_leaves_child_shot() {
        let mut parent = shot_definition(
            1,
            shot_flag::DIE_OVER_TIME,
            0,
            2,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        parent.death_shot_id = 2;
        let child = shot_definition(
            2,
            0,
            0,
            3,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        let (kwd, mut world) = world_with(3, vec![1; 3], vec![parent, child]);
        world.add_shot(shot_at([1.0, 1.0, 0.0], [0.0; 3], 2));

        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        assert_eq!(world.shots()[0].health, 1);

        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        let child = &world.shots()[0];
        assert_eq!(child.shot_id, 2);
        assert_eq!(child.health, 3);
        assert_eq!(child.owner_id, PLAYER);
        assert_eq!(child.velocity, [0.0; 3]);
    }
}
