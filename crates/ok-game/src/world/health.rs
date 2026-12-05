//! Здоровье существ: компоненты `Damage`, `Regeneration`,
//! `CreatureRecuperating`, `EntityController.setDamage`/`scaleDamage` и
//! `HealthSystem` (OpenKeeper, GPL-3.0-or-later).
//!
//! Урон и лечение копятся в `Damage` и применяются в `HealthSystem` того же
//! или следующего такта: урон от недосыпа (`CreatureSleepSystem`) — в том же,
//! курица (`sate` в `CreatureAiSystem`) — в следующем. Существо на своей
//! земле восстанавливает `ownLandHealthIncrease / ticksPerSec` каждый такт,
//! герой на Логове героев — урон его местности со знаком минус. Спящий в
//! логове (`CreatureRecuperating`) раз в секунду игрового времени получает
//! `MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND`; отсчёт идёт от целой
//! секунды, в которую существо легло.
//!
//! Здоровье, упавшее до нуля, кладёт существо без сознания
//! (`processUnconscious`), а с флагом `diesInstantly` убивает
//! (`processDeath`). Без сознания существо теряет `Damage` каждый такт и
//! через `CREATURE_DYING_STATE_DURATION_SECONDS` по часам системы умирает.
//! Не перенесены: исчезновение существа без `GENERATE_DEAD_BODY` (в Rust нет
//! удаления существ, оно умирает, как `processDeath`), вынос раненого
//! (`HauledBy` останавливает отсчёт), выпадение золота (`dropLoot`) при
//! потере сознания, яд, тюрьма и пытки, `HealthGain` ловушек, задержка атак
//! заклинаний тяжело раненного, событие `CREATURE_HURT` и продление оглушения
//! (`extendStun`), неуязвимость (`Invulnerable`) и множители урона
//! вселения, брони, заморозки и оглушения (их состояний в Rust нет).

use ok_assets::kwd::creatures::creature_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::research_work::AiState;
use super::{CreatureCondition, World, WorldCreature, WorldCreatureId, WorldObjectId};
use crate::keeper::GOOD_PLAYER_ID;
use crate::movement::position_tile;

/// `HealthSystem.HERO_LAIR_TERRAIN_ID`.
const HERO_LAIR_TERRAIN_ID: u8 = 35;

/// Порт компонента `CreatureRecuperating`: существо спит в логове.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreatureRecuperating {
    pub start_time: f64,
    /// Последняя целая секунда, за которую начислено лечение.
    pub health_check_time: f64,
    /// То же для гнева (`CreatureMoodSystem`).
    pub mood_check_time: f64,
}

impl WorldCreature {
    /// Накопленный за такт урон (`Damage`), отрицательный — лечение.
    pub fn damage(&self) -> Option<i32> {
        self.damage
    }

    /// `CreatureRecuperating`, пока существо спит в логове.
    pub fn recuperating(&self) -> Option<&CreatureRecuperating> {
        self.recuperating.as_ref()
    }

    /// Статический `EntityController.setDamage`: урон прибавляется к уже
    /// накопленному, сумма переполняется, как `int`.
    pub(super) fn add_damage(&mut self, amount: i32) {
        let total = self.damage.unwrap_or(0);
        self.damage = Some(total.wrapping_add(self.scale_damage(amount)));
    }

    /// `EntityController.scaleDamage`: лечение не масштабируется, урон — в
    /// 128-х долях. Вселения, брони, заморозки, оглушения и падения в Rust
    /// нет, поэтому множитель всегда 128.
    fn scale_damage(&self, amount: i32) -> i32 {
        if amount <= 0 {
            return amount;
        }
        let multiplier: i64 = 128;
        (i64::from(amount) * multiplier / 128).min(i64::from(i32::MAX)) as i32
    }

    /// `HealthSystem.delayAttacksWhenBadlyHurt`: у не-рабочего со здоровьем
    /// ниже 20 % начало последнего удара каждый такт сдвигается на полтакта.
    /// Как в оригинале, копия `CreatureMeleeAttack` с новым временем теряет
    /// `swipe` (конструктор его не переносит), и идущий замах дальше
    /// считается по анимации `MELEE_ATTACK`. Заклинаний в Rust нет.
    fn delay_attacks_when_badly_hurt(&mut self, health: crate::movement::Health, tpf: f32) {
        if self.worker || health.current >= health.maximum.wrapping_mul(20) / 100 {
            return;
        }
        if let Some(started_at) = self.melee.started_at {
            self.melee.started_at = Some(started_at + f64::from(tpf) / 2.0);
            self.melee.swipe = false;
        }
    }

    /// `exit` текущего состояния автомата (`StateMachine.changeState`).
    pub(super) fn exit_state(&mut self) {
        match self.ai_state {
            // WORK.exit: unassingCurrentTask
            Some(AiState::Work) => self.clear_tasks(),
            // SLEEPING.exit: stopRecuperating (и показ кровати)
            Some(AiState::Sleeping) => self.recuperating = None,
            // MELEE_ATTACK.exit: cancelMeleeHit
            Some(AiState::MeleeAttack) => self.melee_hit = None,
            // CALL_TO_ARMS.exit: resetFollowTarget
            Some(AiState::CallToArms) => self.call_to_arms = None,
            _ => {}
        }
    }

    /// `CreatureController.isIncapacitated`: без здоровья, без сознания, спит
    /// в логове или падает (`CreatureFall`). Рука в Rust не моделируется.
    pub(super) fn is_incapacitated(&self) -> bool {
        self.health.is_none()
            || self.condition != CreatureCondition::Mobile
            || self.recuperating.is_some()
            || self.falling
    }
}

impl World {
    /// Экземплярный `EntityController.setDamage`: неуязвимость (`Invulnerable`)
    /// не перенесена, урон проходит всегда.
    pub(super) fn set_damage(&mut self, id: WorldCreatureId, amount: i32) {
        self.creatures[id.0].add_damage(amount);
    }

    /// `HealthSystem.processTick` для существ, по возрастанию `EntityId`.
    pub(super) fn tick_health(&mut self, kwd: &KwdFile, time: f64, tpf: f32) {
        let tps = i32::from(self.logic_ticks_per_second());
        let in_lair = misc_value(kwd, MiscType::ModifyHealthOfCreatureInLairPerSecond) as i32;
        let time_to_death = f64::from(misc_value(kwd, MiscType::CreatureDyingStateDurationSeconds) as i32);
        // GameTimeCounter.timeElapsed: свой счётчик системы, сумма `tpf`
        self.health_time += f64::from(tpf);
        let elapsed = self.health_time;
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            let creature = &mut self.creatures[index];
            let Some(health) = creature.health else { continue };
            if let Some(since) = creature.unconscious_since {
                // Без сознания ничто не ранит и не лечит, и идёт отсчёт до
                // смерти. Вынос раненого (`HauledBy`) его не останавливает:
                // переноски в Rust нет
                creature.damage = None;
                if elapsed - since >= time_to_death {
                    self.process_death(kwd, id);
                } else if health.current > 0 {
                    // START_AS_DYING: здоровье — оставшиеся такты умирания
                    let remaining = time_to_death - (elapsed - since);
                    let remaining_health = (remaining * f64::from(tps) - 1e-6).ceil() as i32;
                    if remaining_health < health.current {
                        creature.health = Some(crate::movement::Health { current: remaining_health.max(0), ..health });
                    }
                }
                continue;
            }
            creature.delay_attacks_when_badly_hurt(health, tpf);
            let change = self.health_change(kwd, id, time, tps, in_lair);
            if change == 0 {
                continue;
            }
            if health.current + change <= 0 {
                self.health_depleted(kwd, id);
            } else if let Some(health) = self.creatures[index].health.as_mut() {
                health.current = (health.current + change).min(health.maximum);
            }
        }
        // HealthSystem обрабатывает и двери: урон из `Damage` и `Regeneration`.
        self.tick_door_health(elapsed);
        // ...и объекты карты (`ObjectComponent` + `Health`).
        self.tick_object_health(kwd, elapsed);
    }

    /// `EntityController.setDamage` для объекта карты: урон копится в
    /// `Damage` и применяется в ближайшем `tick_object_health`.
    pub fn damage_object(&mut self, id: WorldObjectId, amount: i32) -> bool {
        let Some(object) = self
            .objects
            .get_mut(id.0)
            .and_then(Option::as_mut)
        else {
            return false;
        };
        object.damage = object.damage.wrapping_add(amount);
        true
    }

    /// `HealthSystem` для объектов карты: урон из `Damage` и `Regeneration`
    /// (у Сердца Подземелья — раз в секунду на своей земле). `HealthSystem
    /// .processHealthDepleted` для не-существа: объект удаляется сразу, без
    /// `DeathSystem`.
    fn tick_object_health(&mut self, kwd: &KwdFile, elapsed: f64) {
        let mut destroyed: Vec<WorldObjectId> = Vec::new();
        for index in 0..self.objects.len() {
            let Some(object) = self.objects[index].as_ref() else { continue };
            let Some(health) = object.health else { continue };
            let (current, maximum) = (health.current, health.maximum);
            let (damage, regeneration, regeneration_time) =
                (object.damage, object.regeneration, object.regeneration_time);
            let position = object.position;
            let owner_id = object.owner_id;

            let own_land = position_tile([position[0], position[2]])
                .and_then(|(x, y)| self.tile(x, y))
                .is_some_and(|tile| tile.owner_id == owner_id);
            let mut delta = damage.wrapping_neg();
            let mut new_regeneration_time = regeneration_time;
            if current != maximum {
                if own_land && regeneration > 0 {
                    match regeneration_time {
                        None => new_regeneration_time = Some(elapsed),
                        Some(last) if elapsed - last >= 1.0 => {
                            new_regeneration_time = Some(elapsed);
                            delta = delta.wrapping_add(regeneration);
                        }
                        _ => {}
                    }
                } else if !own_land {
                    new_regeneration_time = None;
                }
            }
            if damage == 0 && delta == 0 && new_regeneration_time == regeneration_time {
                continue;
            }

            let Some(object) = self.objects[index].as_mut() else { continue };
            object.damage = 0;
            object.regeneration_time = new_regeneration_time;
            let Some(health) = object.health.as_mut() else { continue };
            let total = i64::from(health.current) + i64::from(delta);
            if total <= 0 {
                health.current = 0;
                destroyed.push(WorldObjectId(index));
            } else {
                health.current = total.min(i64::from(health.maximum)) as i32;
            }
        }
        for id in destroyed {
            self.remove_object(kwd, id);
        }
    }

    /// Удаление объекта после `processHealthDepleted`: чистит индекс золота,
    /// метит тайл dirty и сбрасывает достижимость. Если удалено Сердце
    /// Подземелья — хранитель побеждён (`KeeperDefeatSystem.heartDestroyed`,
    /// Java KeeperDefeatSystem.java:176-193): ставится `Keeper.isDestroyed`
    /// и земля уходит нейтралу.
    fn remove_object(&mut self, kwd: &KwdFile, id: WorldObjectId) {
        let Some(object) = self.objects.get_mut(id.0).and_then(Option::take) else {
            return;
        };
        if let Some(point) = position_tile([object.position[0], object.position[2]]) {
            if object.loose_gold.is_some() {
                if let Some(piles) = self.loose_gold.get_mut(&point) {
                    piles.retain(|candidate| *candidate != id);
                    if piles.is_empty() {
                        self.loose_gold.remove(&point);
                    }
                }
            }
            self.mark_dirty(kwd, point.0, point.1);
        }
        if object.object_id == super::OBJECT_HEART_ID {
            self.set_player_destroyed(object.owner_id, true);
            // TODO(KeeperDefeatSystem): Java KeeperDefeatSystem.java:183-193 —
            // `getKiller` (204-213), компонент `KeeperDefeated` (184),
            // `ruinHeartRoom` (215-235), `endGame` (188), `checkPortalGem`
            // (340-354) и уход существ побеждённого (141-154, 276-329).
            self.abandon_land(kwd, object.owner_id);
        }
        self.invalidate_reachability();
    }

    /// `HealthSystem.calculateHealthChange` без тюрьмы, пыток и `HealthGain`.
    fn health_change(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, tps: i32, in_lair: i32) -> i32 {
        let horny = self.creature_def(kwd, id).is_some_and(|def| def.has_flag(creature_flag::IS_HORNY));
        let hero_lair = self.hero_lair_healing(kwd, id);
        let own_land = self.on_own_land(id);
        let creature = &mut self.creatures[id.0];
        let Some(health) = creature.health else { return 0 };
        let mut delta = 0;
        if let Some(damage) = creature.damage.take() {
            // Рогатого жнеца можно только лечить
            if damage < 0 || !horny {
                delta -= damage;
            }
        }
        let hero_lair = if health.current != health.maximum { hero_lair } else { 0 };
        delta += hero_lair;
        // Регенерация на своей земле: у существа — каждый такт, с округлением вниз
        if health.current != health.maximum && hero_lair == 0 && creature.own_land_health_increase > 0 && own_land {
            delta += creature.own_land_health_increase / tps;
        }
        if let Some(recuperating) = creature.recuperating.as_mut() {
            if time - recuperating.health_check_time >= 1.0 {
                recuperating.health_check_time += 1.0;
                delta += in_lair;
            }
        }
        delta
    }

    /// `getHeroLairHealing`: герой на Логове героев.
    fn hero_lair_healing(&self, kwd: &KwdFile, id: WorldCreatureId) -> i32 {
        let creature = &self.creatures[id.0];
        if i16::from(creature.owner_id) != GOOD_PLAYER_ID {
            return 0;
        }
        let on_hero_lair = position_tile(creature.pose.position)
            .and_then(|(x, z)| self.tile(x, z))
            .is_some_and(|tile| tile.terrain_id == HERO_LAIR_TERRAIN_ID);
        if !on_hero_lair {
            return 0;
        }
        kwd.terrain_tiles
            .as_ref()
            .and_then(|terrains| terrains.get(&HERO_LAIR_TERRAIN_ID))
            .map_or(0, |terrain| -i32::from(terrain.damage as i16))
    }

    /// Тайл под существом принадлежит его владельцу.
    fn on_own_land(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        position_tile(creature.pose.position)
            .and_then(|(x, z)| self.tile(x, z))
            .is_some_and(|tile| tile.owner_id == creature.owner_id)
    }

    /// `processHealthDepleted`: без трупа существо исчезает (в Rust — умирает),
    /// с `diesInstantly` умирает, иначе теряет сознание.
    fn health_depleted(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let leaves_body =
            self.creature_def(kwd, id).is_some_and(|def| def.has_flag(creature_flag::GENERATE_DEAD_BODY));
        if !leaves_body || self.creatures[id.0].dies_instantly {
            self.process_death(kwd, id);
        } else {
            self.process_unconscious(id);
        }
    }

    /// `processDeath`: остаётся труп без здоровья, настроения, автомата и
    /// пути. Цель атаки (`AttackTarget`), как в оригинале, остаётся. Снятие
    /// `CreatureAi` в `CreatureAiSystem` того же такта снимает задачу и
    /// вызывает `exit` текущего состояния.
    fn process_death(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        // Порт `EntityController.dropLoot`: золото выпадает при смерти.
        self.drop_loot(kwd, id);
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.exit_state();
        creature.unconscious_since = None;
        creature.condition = CreatureCondition::Dead;
        // `HealthSystem.processDeath` удаляет `Mana` вместе с существом,
        // даже если труп ещё лежит до `DeathSystem`.
        creature.dead_body_since = Some(self.health_time);
        creature.health = None;
        creature.mood = None;
        creature.mana_generation = 0;
        creature.ai_state = None;
        creature.stop_navigation();
    }

    /// Порт `DeathSystem.processTick`: сущность с `Death` исчезает через
    /// `DEAD_BODY_DIES_AFTER_SECONDS` после смерти. `HauledBy` пока не
    /// перенесён, поэтому перенос трупа таймер не продлевает.
    pub(super) fn tick_death(&mut self, kwd: &KwdFile) {
        let decay = f64::from(misc_value(kwd, MiscType::DeadBodyDiesAfterSeconds) as i32);
        let now = self.health_time;
        for creature in &mut self.creatures {
            if creature.removed || creature.condition != CreatureCondition::Dead {
                continue;
            }
            if creature
                .dead_body_since
                .is_some_and(|start| now - start >= decay)
            {
                creature.removed = true;
            }
        }
    }

    /// `processUnconscious`: цель атаки снимается, здоровье 0, начало отсчёта
    /// до смерти, `UNCONSCIOUS` (`exit` прежнего состояния: выход из
    /// `SLEEPING` снимает `CreatureRecuperating`, из `MELEE_ATTACK` — идущий
    /// удар; вход останавливает существо и снимает задачу), путь убирается.
    fn process_unconscious(&mut self, id: WorldCreatureId) {
        let elapsed = self.health_time;
        let creature = &mut self.creatures[id.0];
        creature.attack_target = None;
        creature.exit_state();
        if let Some(health) = creature.health.as_mut() {
            health.current = 0;
        }
        creature.unconscious_since = Some(elapsed);
        creature.condition = CreatureCondition::Unconscious;
        creature.clear_tasks();
        creature.ai_state = None;
        creature.stop_navigation();
    }

    fn creature_def<'a>(&self, kwd: &'a KwdFile, id: WorldCreatureId) -> Option<&'a ok_assets::kwd::creatures::Creature> {
        kwd.creatures.as_ref()?.get(&self.creatures[id.0].creature_id)
    }
}
