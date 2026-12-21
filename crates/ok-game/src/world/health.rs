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
//! Как в Java `CreatureState.UNCONSCIOUS.enter`, потеря сознания сразу роняет
//! золото (`dropLoot`), а смерть освобождает логово (`removeLair`). Существо
//! без `GENERATE_DEAD_BODY` исчезает сразу (`EntityController.remove`: без
//! трупа и без `DeathSystem`), но с выпадением золота и освобождением логова.
//! Пытаемое существо умирает сразу, без бессознательного ожидания; пленник
//! при достаточной вместимости тюрем хозяина тюрьмы поднимается Скелетом
//! (`PRISON_SKELETON_RISEN` ему), иначе умирает (`processHealthDepleted`).
//! Замороженное существо при смерти раскалывается и не оставляет трупа
//! (`processDeath` → `shatter` → `remove`).
//! Не перенесены: вынос раненого останавливает отсчёт (`HauledBy`); множители
//! урона вселения, брони, заморозки и оглушения. Яд, `HealthGain` ловушек,
//! неуязвимость (`Invulnerable`), продление оглушения ударом (`extendStun`,
//! для лежащего существа) и событие `CREATURE_HURT` перенесены (яд и
//! `Invulnerable` видны ниже, `HealthGain` ловушек — в `traps.rs`).

use ok_assets::kwd::creatures::{animation_type, creature_flag};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::research_work::AiState;
use super::{
    CreatureCondition, GameEvent, GameEventType, World, WorldCreature, WorldCreatureId,
    WorldObjectId,
};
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
    /// 128-х долях: вселённое или бронированное существо берёт половину,
    /// замороженное — на четверть больше, лежащее оглушённым/встающее —
    /// вдвое. `FALLEN`/`GETTING_UP` в Rust — `fall_recovery`.
    fn scale_damage(&self, amount: i32) -> i32 {
        if amount <= 0 {
            return amount;
        }
        let mut multiplier: i64 = 128;
        if self.possessed_movement.is_some() || self.armour.is_some() {
            multiplier -= 64;
        }
        let frozen = self.frozen.is_some();
        if frozen {
            multiplier += 32;
        }
        if (self.ai_state == Some(super::AiState::Stunned) && !frozen) || self.fall_recovery.is_some() {
            multiplier += 128;
        }
        (i64::from(amount) * multiplier / 128).min(i64::from(i32::MAX)) as i32
    }

    /// `HealthSystem.delayAttacksWhenBadlyHurt`: у не-рабочего со здоровьем
    /// ниже 20 % начало последнего удара и каждого заклинания каждый такт
    /// сдвигается на полтакта (в DK II — на такт через такт). Как в
    /// оригинале, копия `CreatureMeleeAttack` с новым временем теряет
    /// `swipe` (конструктор его не переносит), и идущий замах дальше
    /// считается по анимации `MELEE_ATTACK`. В Rust момент готовности
    /// заклинания предвычислен (`recharge_until = start + recharge / 0.8`),
    /// поэтому сдвиг старта на полтакта — тот же сдвиг `recharge_until`;
    /// свежее заклинание (`-inf`, в Java `null` start) не трогается.
    fn delay_attacks_when_badly_hurt(&mut self, health: crate::movement::Health, tpf: f32) {
        if self.worker || health.current >= health.maximum.wrapping_mul(20) / 100 {
            return;
        }
        let delay = f64::from(tpf) / 2.0;
        if let Some(started_at) = self.melee.started_at {
            self.melee.started_at = Some(started_at + delay);
            self.melee.swipe = false;
        }
        for slot in &mut self.spellbook {
            if slot.recharge_until.is_finite() {
                slot.recharge_until += delay;
            }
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
    /// в логове, падает (`CreatureFall`), удерживается рукой (`InHand`) или
    /// уже удалён из мира (`EntityController.isRemoved`).
    pub fn is_incapacitated(&self) -> bool {
        self.removed
            || self.hand_carried
            || self.health.is_none()
            || self.condition != CreatureCondition::Mobile
            || self.recuperating.is_some()
            || self.falling
    }
}

impl World {
    /// Экземплярный `EntityController.setDamage`: неуязвимое существо
    /// урон не берёт (лечение с отрицательным знаком проходит).
    pub(super) fn set_damage(&mut self, id: WorldCreatureId, amount: i32) {
        if amount > 0 && self.creatures[id.0].invulnerable.is_some() {
            return;
        }
        self.creatures[id.0].add_damage(amount);
    }

    /// OnFire decays independently of the creature AI. Poison waits while
    /// Frozen and spends ticks without damage in the hand or unconscious.
    fn tick_effect_expiry_and_poison(&mut self, time: f64) {
        for creature in &mut self.creatures {
            if creature.on_fire.is_some_and(|end| end <= time) {
                creature.on_fire = None;
            }
            if let Some(poisoned) = creature.poisoned {
                if creature.frozen.is_some() {
                    continue;
                }
                if creature.health.is_some()
                    && !creature.hand_carried
                    && creature.condition == CreatureCondition::Mobile
                {
                    creature.add_damage(poisoned.damage);
                }
                creature.poisoned = if poisoned.ticks_left > 1 {
                    Some(super::creatures::Poisoned {
                        ticks_left: poisoned.ticks_left - 1,
                        damage: poisoned.damage,
                    })
                } else {
                    None
                };
            }
        }
    }

    /// Frozen survives a temporarily missing CreatureAi (e.g. possession).
    /// Its duration starts at the hit, not when the AI returns.
    pub(super) fn apply_frozen_to_ai(&mut self, id: WorldCreatureId, time: f64) {
        let creature = &mut self.creatures[id.0];
        if !creature.has_creature_ai()
            || creature.frozen.is_none_or(|state| state.applied_to_ai)
        {
            return;
        }
        self.gold_work.remove(&id);
        let creature = &mut self.creatures[id.0];
        creature.exit_state();
        creature.clear_tasks();
        creature.stop_navigation();
        creature.frozen.as_mut().expect("validated Frozen").applied_to_ai = true;
        creature.ai_state = Some(super::AiState::Stunned);
        creature.state_started_at = time;
    }

    /// `FreezeSystem.processTick`: apply newly eligible freezes, then thaw at
    /// the original deadline. The normal AI phase re-enters Idle later.
    pub(super) fn tick_freeze(&mut self, time: f64) {
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            let Some(frozen) = self.creatures[index].frozen else { continue };
            if !self.creatures[index].has_creature_ai() {
                // It leaves the Java Frozen + CreatureAi entity set and
                // will enter it again with the original deadline.
                if let Some(frozen) = self.creatures[index].frozen.as_mut() {
                    frozen.applied_to_ai = false;
                }
                continue;
            }
            self.apply_frozen_to_ai(id, time);
            if time >= frozen.start_time + frozen.duration {
                let creature = &mut self.creatures[index];
                creature.frozen = None;
                if creature.ai_state == Some(super::AiState::Stunned) {
                    creature.landed_pending_idle = true;
                }
            }
        }
    }

    /// `HealthSystem.processTick` для существ, по возрастанию `EntityId`.
    pub(super) fn tick_health(&mut self, kwd: &KwdFile, time: f64, tpf: f32) {
        let tps = i32::from(self.logic_ticks_per_second());
        let in_lair = misc_value(kwd, MiscType::ModifyHealthOfCreatureInLairPerSecond) as i32;
        let time_to_death = f64::from(misc_value(kwd, MiscType::CreatureDyingStateDurationSeconds) as i32);
        // HealthSystem делит часы с остальными системами такта (`GameTimer`).
        let elapsed = self.game_time;
        self.tick_effect_expiry_and_poison(time);
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            let creature = &mut self.creatures[index];
            let Some(health) = creature.health else { continue };
            // Пленник не идёт в ветку бессознательной смерти: его ведёт
            // тюремная ветка `calculateHealthChange` (HealthSystem:195-218
            // в Java снимает `Unconscious` при `imprison`, а сброшенный
            // рукой пленник остаётся с обоими компонентами — обратный
            // отсчёт до смерти для него не крутится).
            if let Some(since) = creature.unconscious_since.filter(|_| !creature.imprisoned) {
                // Без сознания ничто не ранит и не лечит, и идёт отсчёт до
                // смерти. Пока существо тащат (`HauledBy`), отсчёт стоит
                // (DKII.EXE 0x4599D0).
                creature.damage = None;
                if creature.hauled_by.is_some() {
                    if let Some(since) = creature.unconscious_since.as_mut() {
                        *since += f64::from(tpf);
                    }
                    continue;
                }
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
            // `damageEntities.containsId` в Java: снимок `Damage` на начало
            // такта; здесь — `Damage`, накопленный к моменту расчёта.
            let had_damage = creature.damage.is_some();
            let change = self.health_change(kwd, id, time, tps, in_lair);
            if change == 0 {
                continue;
            }
            if health.current + change <= 0 {
                self.health_depleted(kwd, id, had_damage);
            } else if let Some(health) = self.creatures[index].health.as_mut() {
                health.current = (health.current + change).min(health.maximum);
            }
        }
        // HealthSystem обрабатывает и двери: урон из `Damage` и `Regeneration`.
        self.tick_door_health(kwd, elapsed);
        // ...и объекты карты (`ObjectComponent` + `Health`).
        self.tick_object_health(kwd, elapsed);
        // ...и ловушки: уничтоженная удаляется с эффектом смерти.
        self.tick_trap_health(kwd);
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

    /// `EntityController.setDamage` для объекта с известным атакующим: порт
    /// `AttackTarget` — при уничтожении Сердца его владелец становится
    /// `Keeper.killerId` (`KeeperDefeatSystem.getKiller`).
    pub fn damage_object_by(&mut self, id: WorldObjectId, amount: i32, attacker_id: u8) -> bool {
        let Some(object) = self.objects.get(id.0).and_then(Option::as_ref) else {
            return false;
        };
        // `getKiller` пропускает атакующего-владельца сердца: он не убийца.
        if object.owner_id != attacker_id {
            self.object_attackers.insert(id, attacker_id);
        }
        self.damage_object(id, amount)
    }

    /// `EntityController.setDamage` для объекта без атакующего: Decay
    /// (`DecaySystem.decay`, Java DecaySystem.java:72-81) ранит объект, не
    /// записывая убийцу. Вызывается из `World::tick_decay`.
    pub(super) fn set_object_damage(&mut self, id: WorldObjectId, amount: i32) -> bool {
        self.damage_object(id, amount)
    }

    /// `EntityController.remove` для объекта, у которого нет `Health`
    /// (Java `DecaySystem.decay` вызывает его напрямую, DecaySystem.java:79).
    /// `World::tick_decay` использует тот же путь удаления, что и
    /// `tick_object_health` (метка тайла dirty, индекс золота, достижимость).
    pub(super) fn remove_decayed_object(&mut self, kwd: &KwdFile, id: WorldObjectId) {
        self.remove_object(kwd, id);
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
            // `triggerDestroyedEffect`: эффект смерти объекта из каталога
            // (`getDestroyedEffectId`), до удаления сущности.
            let effect = self
                .object(id)
                .and_then(|object| {
                    Some((
                        object.position,
                        kwd.objects.as_ref()?.get(&object.object_id)?.death_effect_id,
                    ))
                });
            if let Some((position, effect)) = effect {
                if effect != 0 {
                    self.emit_generated_effect(effect, position, 0.0);
                }
            }
            self.remove_object(kwd, id);
        }
    }

    /// Публичное удаление объекта из мира для внешних систем уровня
    /// (`DungeonHeartConstruction` в `ok-render` убирает плаг =
    /// `entityData.removeEntity`, Java DungeonHeartConstruction.java:192).
    /// Та же очистка индексов, что и у `remove_object`.
    pub fn remove_world_object(&mut self, kwd: &KwdFile, id: WorldObjectId) {
        self.remove_object(kwd, id);
    }

    /// Удаление объекта после `processHealthDepleted`: чистит индекс золота,
    /// метит тайл dirty и сбрасывает достижимость. Если удалено Сердце
    /// Подземелья — хранитель побеждён (`KeeperDefeatSystem.heartDestroyed`,
    /// Java KeeperDefeatSystem.java:176-193): ставится `Keeper.isDestroyed`
    /// и земля уходит нейтралу.
    pub(super) fn remove_object(&mut self, kwd: &KwdFile, id: WorldObjectId) {
        let Some(object) = self.objects.get_mut(id.0).and_then(Option::take) else {
            return;
        };
        self.remove_chicken(id);
        self.hidden_objects.remove(&id);
        self.forget_banner_object(id);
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
            // Порт `KeeperDefeatSystem.getKiller`: владелец атакующего, 0 если
            // Сердце никто не атаковал (`damage_object` без источника).
            let killer_id = self.object_attackers.remove(&id).unwrap_or(0);
            self.heart_destroyed(kwd, object.owner_id, killer_id);
        }
        self.invalidate_reachability();
    }

    /// `HealthSystem.calculateHealthChange`.
    fn health_change(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, tps: i32, in_lair: i32) -> i32 {
        let horny = self.creature_def(kwd, id).is_some_and(|def| def.has_flag(creature_flag::IS_HORNY));
        let torture_change = self
            .creature_def(kwd, id)
            .map_or(0, |def| i32::from(def.attributes.torture_hp_change));
        let hero_lair = self.hero_lair_healing(kwd, id);
        let own_land = self.on_own_land(id);
        let Some(health) = self.creatures[id.0].health else { return 0 };
        let mut delta = 0;
        if let Some(damage) = self.creatures[id.0].damage.take() {
            // Рогатого жнеца можно только лечить.
            if damage < 0 || !horny {
                delta -= damage;
                if damage > 0 {
                    let creature = &self.creatures[id.0];
                    let event = GameEvent::new(GameEventType::CreatureHurt)
                        .about_creature(id, creature.creature_id, creature.pose.position);
                    self.emit_game_event(event);
                    self.extend_stun(kwd, id);
                }
            }
        }
        let creature = &mut self.creatures[id.0];
        // Тюрьма: раз в секунду лечение, прочие изменения не идут.
        if creature.imprisoned {
            // imprison() ставит метку по накопленной сумме tpf. Читаем те же
            // часы: tick / hz может отставать от них на границе секунды.
            let check = creature.imprisoned_health_check.get_or_insert(self.game_time);
            if self.game_time - *check >= 1.0 {
                *check += 1.0;
                delta += misc_value(kwd, MiscType::PrisonModifyCreatureHealthPerSecond) as i32;
                return delta;
            }
        }
        // Пытки: раз в `tortureInterval` — `tortureHpChange` жертвы.
        if let Some(info) = creature.tortured_info.as_mut() {
            let interval = super::torture::torture_interval(tps);
            if time - info.health_check_time >= interval {
                info.health_check_time += interval;
                delta += torture_change;
                return delta;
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

    /// `HealthSystem.extendStun`: лежащее (`FALLEN`) существо, которое бьёт
    /// не бес, остаётся лежать дольше: срок продлевается на
    /// `min(остаток оглушения * процент, сколько уже пролежало)`, но не
    /// дольше полного оглушения. В Rust `FALLEN`/`GETTING_UP` считаются
    /// остатком `fall_recovery`, а сколько пролежало, восстанавливается из
    /// полной длительности (как сдвинутый `stateStartTime` в Java: после
    /// продления отсчёт идёт от сдвинутого начала).
    fn extend_stun(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let index = id.0;
        let creature = &self.creatures[index];
        let Some(remaining) = creature.fall_recovery else { return };
        if !creature.falling {
            return;
        }
        let Some(def) = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
        else {
            return;
        };
        let fallback = super::hunger::animation_seconds(def, animation_type::FALLBACK) as f32;
        let get_up = super::hunger::animation_seconds(def, animation_type::GET_UP) as f32;
        let stun = creature.stun_duration;
        let initial = stun.max(fallback) + get_up;
        let time_stunned = f64::from(initial - remaining);
        let stun_left = f64::from(stun) - time_stunned;
        if stun_left <= 0.0 || !self.fought_by_non_imp(kwd, id) {
            return;
        }
        let percent = misc_value(kwd, MiscType::StunTimePercentageIncreaseWhenHit) as i32;
        let extension = (stun_left * f64::from(percent) / 100.0).min(time_stunned);
        if extension > 0.0 {
            self.creatures[index].fall_recovery = Some(remaining + extension as f32);
        }
    }

    /// `HealthSystem.isFoughtByNonImp`: кто-то метит в существо, и это не бес.
    fn fought_by_non_imp(&self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let imp = kwd.imp_id;
        self.creatures
            .iter()
            .any(|attacker| attacker.attack_target == Some(id) && Some(attacker.creature_id) != imp)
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

    /// `processHealthDepleted`: без трупа существо исчезает сразу;
    /// `diesInstantly` и пытаемое умирают сразу, пленник поднимается
    /// Скелетом или умирает, прочие теряют сознание.
    fn health_depleted(&mut self, kwd: &KwdFile, id: WorldCreatureId, had_damage: bool) {
        let leaves_body =
            self.creature_def(kwd, id).is_some_and(|def| def.has_flag(creature_flag::GENERATE_DEAD_BODY));
        if !leaves_body {
            self.shatter_frozen_creature(id);
            // Java: `EntityController.remove` → `removePossession` (золото и
            // логово) → `removeEntity`, без `Death` и без срока распада.
            self.remove_creature(kwd, id);
            return;
        }
        if self.creatures[id.0].dies_instantly {
            // `diesInstantly` пропускает `UNCONSCIOUS`, поэтому золото роняет
            // `DeathSystem.removePossession` — здесь, до создания трупа.
            self.drop_loot(kwd, id);
            self.process_death(kwd, id);
            return;
        }
        // Пытаемые умирают сразу, пропуская бессознательное ожидание.
        if self.creatures[id.0].tortured || self.creatures[id.0].tortured_info.is_some() {
            self.drop_loot(kwd, id);
            self.process_death(kwd, id);
            return;
        }
        if self.creatures[id.0].imprisoned {
            // Java: Скелет — только без `Damage` в такте смерти и при
            // вместимости тюрем контролирующего хранителя; иначе — смерть,
            // а не бессознательное ожидание.
            if !had_damage {
                if let Some(skeleton_id) = self.room_created_creature_id(kwd, id) {
                    if self.can_rise_as_skeleton(kwd, id, skeleton_id)
                        && self.rise_as_skeleton(kwd, id, skeleton_id)
                    {
                        return;
                    }
                }
            }
            self.drop_loot(kwd, id);
            self.process_death(kwd, id);
            return;
        }
        self.process_unconscious(kwd, id);
    }

    /// `getRoomCreatureId`: `createdCreatureId` комнаты под существом
    /// (`0` — комнаты/вида нет).
    fn room_created_creature_id(&self, kwd: &KwdFile, id: WorldCreatureId) -> Option<i16> {
        let tile = position_tile(self.creatures[id.0].pose.position)?;
        let room_index = self.tile(tile.0, tile.1)?.room_id?;
        let room = self.rooms.get(room_index as usize)?;
        let created = kwd
            .rooms_by_terrain_id
            .as_ref()?
            .get(&room.terrain_id)?
            .created_creature_id;
        (created != 0).then_some(created)
    }

    /// `canRiseAsSkeleton` + `MapController.getPlayerSkeletonCapacity`:
    /// сумма `prison_capacity` (внутренние тайлы + 1) по тюрьмам
    /// контролирующего хранителя больше числа Скелетов этого вида у него.
    fn can_rise_as_skeleton(&self, kwd: &KwdFile, id: WorldCreatureId, skeleton_id: i16) -> bool {
        let control_id = self.creatures[id.0].control_id;
        let capacity: i32 = self
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, room)| {
                room.owner_id == control_id && !room.destroyed && Self::is_prison_room(kwd, room)
            })
            .map(|(index, _)| self.prison_capacity(index as u32))
            .sum();
        let count = self
            .creatures
            .iter()
            .filter(|creature| {
                !creature.removed
                    && creature.health.is_some()
                    && creature.owner_id == control_id
                    && creature.creature_id == skeleton_id
            })
            .count() as i32;
        capacity > count
    }

    /// Хранитель тюрьмы (`control_id`) становится владельцем нового Скелета.
    fn rise_as_skeleton(&mut self, kwd: &KwdFile, id: WorldCreatureId, skeleton_id: i16) -> bool {
        let keeper_id = self.creatures[id.0].control_id;
        if self.turn_creature_into_another(kwd, id, keeper_id, skeleton_id).is_none() {
            return false;
        }
        self.emit_game_event(
            GameEvent::new(GameEventType::PrisonSkeletonRisen).to_player(keeper_id),
        );
        true
    }

    /// `processDeath`: остаётся труп без здоровья, настроения, автомата и
    /// пути. Цель атаки (`AttackTarget`), как в оригинале, остаётся. Снятие
    /// `CreatureAi` в `CreatureAiSystem` того же такта снимает задачу и
    /// вызывает `exit` текущего состояния. `removeLair` — из
    /// `DeathSystem.processAddedEntities` → `removePossession`.
    pub(super) fn process_death(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        self.drop_attached_portal_gem(kwd, id);
        // Считаем смерть один раз, без повторного зачёта при удалении трупа.
        if let Some(victim) = self.creatures.get(id.0).filter(|c| !c.removed && c.health.is_some()) {
            *self.battle_losses.entry(victim.owner_id).or_default() += 1;
            if let Some(attacker) = self.creature_attackers.remove(&id) {
                if attacker != victim.owner_id {
                    *self.battle_kills.entry(attacker).or_default() += 1;
                }
            }
        }
        // `HealthSystem.processDeath`: смерть существа (а не удаление трупа)
        // сообщается шиной один раз, пока у него ещё есть `CreatureComponent`.
        if let Some(creature) = self.creatures.get(id.0) {
            let event = GameEvent::new(GameEventType::CreatureDie)
                .about_creature(id, creature.creature_id, creature.pose.position);
            // `PlayerEntityViewState`: при переходе в `DEATH_POSE` эффект
            // смерти типа (0 — по умолчанию лужа крови 129).
            const DEFAULT_DEATH_EFFECT_ID: u16 = 129;
            let [x, z] = creature.pose.position;
            let effect = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
                .map(|definition| definition.death_effect_id)
                .unwrap_or(0);
            let effect = if effect == 0 { DEFAULT_DEATH_EFFECT_ID } else { effect };
            self.emit_game_event(event);
            self.emit_generated_effect(effect, [x, super::FLOOR_HEIGHT, z], 0.0);
        }
        // Место в Тюрьме освобождается сразу при смерти; пытаемое же
        // существо сохраняет `tortured_info` ради разового рассказа
        // о хранителе в такте пыток (там устройство и освобождается).
        self.remove_prisoner_storage(id);
        // Замороженное существо раскалывается (`shatter`): без трупа,
        // `remove` уносит золото/логово и саму сущность.
        if self.shatter_frozen_creature(id) {
            self.remove_creature(kwd, id);
            return;
        }
        self.remove_lair(id);
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.exit_state();
        creature.unconscious_since = None;
        creature.condition = CreatureCondition::Dead;
        // `HealthSystem.processDeath` удаляет `CreatureFall` и `Mana` вместе
        // с существом, даже если труп ещё лежит до `DeathSystem`.
        creature.falling = false;
        creature.fall = None;
        creature.fall_recovery = None;
        // `HealthSystem.processDeath` удаляет `Poisoned` вместе с существом.
        creature.frozen = None;
        creature.poisoned = None;
        creature.on_fire = None;
        creature.chicken_end = None;
        creature.dead_body_since = Some(self.game_time);
        creature.health = None;
        creature.mood = None;
        creature.mana_generation = 0;
        creature.ai_state = None;
        creature.stop_navigation();
    }

    /// HealthSystem.shatter: Frozen disallows a body even if its Position
    /// was removed by pickup; only a positioned creature emits the effect.
    fn shatter_frozen_creature(&mut self, id: WorldCreatureId) -> bool {
        const FROZEN_BODY_EXPLODE_EFFECT_ID: u16 = 260;
        let creature = &self.creatures[id.0];
        if creature.frozen.is_none() {
            return false;
        }
        if creature.has_map_position() {
            let position = creature.position();
            self.emit_generated_effect(FROZEN_BODY_EXPLODE_EFFECT_ID, position, 0.0);
        }
        true
    }

    /// `EntityController.remove` для существа без `GENERATE_DEAD_BODY`:
    /// `removePossession` (золото и логово) и мгновенное исчезновение, без
    /// `Death` и без отсчёта `DEAD_BODY_DIES_AFTER_SECONDS`.
    pub(super) fn remove_creature(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        self.release_creature_possession(id);
        self.drop_loot(kwd, id);
        self.remove_lair(id);
        let position = {
            let creature = &mut self.creatures[id.0];
            creature.clear_tasks();
            creature.exit_state();
            creature.unconscious_since = None;
            creature.condition = CreatureCondition::Dead;
            creature.falling = false;
            creature.fall = None;
            creature.fall_recovery = None;
            creature.frozen = None;
            creature.poisoned = None;
            creature.on_fire = None;
            creature.chicken_end = None;
            creature.dead_body_since = None;
            creature.health = None;
            creature.mood = None;
            creature.mana_generation = 0;
            creature.ai_state = None;
            creature.stop_navigation();
            creature.removed = true;
            position_tile(creature.pose.position)
        };
        // `EntityController.remove`: мир должен перерисовать тайл и заново
        // посчитать достижимость без существа.
        if let Some((x, z)) = position {
            self.mark_dirty(kwd, x, z);
        }
        self.invalidate_reachability();
    }

    /// Порт `DeathSystem.processTick`: сущность с `Death` исчезает через
    /// `DEAD_BODY_DIES_AFTER_SECONDS` после смерти; тело, которое тащат
    /// (`HauledBy`), не истлевает — начало отсчёта сдвигается на `tpf`.
    pub(super) fn tick_death(&mut self, kwd: &KwdFile, tpf: f32) {
        let decay = f64::from(misc_value(kwd, MiscType::DeadBodyDiesAfterSeconds) as i32);
        let now = self.game_time;
        for index in 0..self.creatures.len() {
            let creature = &mut self.creatures[index];
            if creature.removed || creature.condition != CreatureCondition::Dead {
                continue;
            }
            if creature.hauled_by.is_some() {
                if let Some(start) = creature.dead_body_since.as_mut() {
                    *start += f64::from(tpf);
                }
                continue;
            }
            if creature
                .dead_body_since
                .is_some_and(|start| now - start >= decay)
            {
                self.release_creature_possession(WorldCreatureId(index));
                let creature = &mut self.creatures[index];
                creature.removed = true;
                creature.mana_generation = 0;
            }
        }
    }

    /// `CreatureController.wakeUp`: проснуться с оставшимся здоровьем.
    /// В Java остаток считается от часов напрямую с усечением:
    /// `(int)((duration - (now - startTime)) * ticksPerSec)`, а не из
    /// поддерживаемого в `HealthSystem` округлённого вверх счётчика
    /// (у обычного нокаута тот вообще 0). Сигнатура без `kwd` (вызывающие
    /// в `dig_work.rs`): срок умирания берётся из снимка переменных уровня
    /// при создании мира (`level_variable`, каст в `i32` как в
    /// `tick_health`). Без срока/начала остаётся прежний зажим
    /// поддерживаемого здоровья в `[1, max]`.
    pub(super) fn wake_up_creature(&mut self, id: WorldCreatureId) {
        let duration = self.level_variable(MiscType::CreatureDyingStateDurationSeconds.value());
        let tps = f64::from(self.logic_ticks_per_second().max(1));
        let now = self.game_time;
        let creature = &mut self.creatures[id.0];
        if creature.condition != CreatureCondition::Unconscious {
            return;
        }
        let since = creature.unconscious_since;
        if let Some(health) = creature.health.as_mut() {
            let computed = match (duration > 0).then_some(since).flatten() {
                Some(since) => {
                    let time_left = f64::from(duration) - (now - since);
                    (time_left * tps) as i32
                }
                None => health.current,
            };
            health.current = computed.clamp(1, health.maximum.max(1));
        }
        creature.unconscious_since = None;
        creature.condition = CreatureCondition::Mobile;
        creature.ai_state = None;
    }

    /// `processUnconscious` / `CreatureState.UNCONSCIOUS.enter`: цель атаки
    /// снимается, здоровье 0, начало отсчёта до смерти, `UNCONSCIOUS` (`exit`
    /// прежнего состояния: выход из `SLEEPING` снимает `CreatureRecuperating`,
    /// из `MELEE_ATTACK` — идущий удар; вход останавливает существо, снимает
    /// задачу и роняет золото `dropLoot`), путь убирается.
    fn process_unconscious(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let elapsed = self.game_time;
        let creature = &mut self.creatures[id.0];
        creature.attack_target = None;
        creature.heart_attack_target = None;
        // `HealthSystem.processUnconscious`: выбывший боец Ямы выходит из
        // боя, и его контроль возвращается владельцу (`Owner(owner, owner)`)
        // — только в ветки бывшего бойца Ямы.
        if creature.is_combat_pit_fighter() {
            creature.combat_pit_room = None;
            creature.control_id = creature.owner_id;
        }
        creature.exit_state();
        if let Some(health) = creature.health.as_mut() {
            health.current = 0;
        }
        creature.unconscious_since = Some(elapsed);
        creature.condition = CreatureCondition::Unconscious;
        creature.clear_tasks();
        creature.ai_state = None;
        creature.stop_navigation();
        // `UNCONSCIOUS.enter`: золото выпадает сразу, даже если существо
        // потом спасут (DKII.EXE 0x4596D0). Позже смерть его уже не роняет.
        self.drop_loot(kwd, id);
    }

    fn creature_def<'a>(&self, kwd: &'a KwdFile, id: WorldCreatureId) -> Option<&'a ok_assets::kwd::creatures::Creature> {
        kwd.creatures.as_ref()?.get(&self.creatures[id.0].creature_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::terrain_flag;
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const WIDTH: u16 = 8;
    const HEIGHT: u16 = 6;

    fn definition(id: i16, dead_body: bool) -> Creature {
        let flags = if dead_body { creature_flag::GENERATE_DEAD_BODY } else { 0 };
        Creature {
            creature_id: id,
            flags,
            attributes: CreatureAttributes {
                width: 0.75,
                height: 0.75,
                hp: 100,
                speed: 2.0,
                run_speed: 3.0,
                distance_can_see: 8.0,
                distance_can_hear: 8.0,
                time_sleep: 10,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        }
    }

    /// Карта 8×6 из пола; `starts` — (creature_id, x, z). Вид 1 оставляет
    /// труп, вид 2 исчезает без `GENERATE_DEAD_BODY`.
    fn fixture(starts: &[(i16, u16, u16)]) -> (KwdFile, World) {
        let mut kwd = KwdFile {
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
            creatures: Some([(1, definition(1, true)), (2, definition(2, false))].into()),
            things: Some(
                starts
                    .iter()
                    .map(|&(creature_id, x, z)| {
                        Thing::KeeperCreature(KeeperCreature {
                            player_id: OWNER,
                            base: CreatureThing {
                                creature_id,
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
        // Срок умирания 3 секунды: при 30 tps остаток в тактах влезает под
        // максимум здоровья фикстуры (100) в тесте пробуждения.
        let dying = ok_assets::kwd::variables::MiscType::CreatureDyingStateDurationSeconds;
        kwd.vars.variables.insert(
            dying.value(),
            ok_assets::kwd::variables::MiscVariable {
                variable_id: dying.value(),
                value: 3.0,
                ..ok_assets::kwd::variables::MiscVariable::default()
            },
        );
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    fn loose_piles(world: &World) -> Vec<i32> {
        world.objects().filter_map(|(_, object)| object.loose_gold).collect()
    }

    /// C2: `CreatureState.UNCONSCIOUS.enter` роняет золото в том же такте;
    /// последовавшая смерть (`processDeath`) новых куч не создаёт.
    #[test]
    fn knockout_drops_gold_and_death_does_not_drop_again() {
        let (kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[0].gold = 1500;

        world.process_unconscious(&kwd, id);

        assert_eq!(world.creatures[0].gold, 0);
        assert_eq!(world.creatures[0].condition, CreatureCondition::Unconscious);
        // 1500 < 3000 → две кучи по 750.
        let piles = loose_piles(&world);
        assert_eq!(piles.len(), 2);
        assert_eq!(piles.iter().sum::<i32>(), 1500);

        world.process_death(&kwd, id);
        assert_eq!(world.creatures[0].condition, CreatureCondition::Dead);
        assert_eq!(loose_piles(&world), piles);
    }

    /// C5: без `GENERATE_DEAD_BODY` существо исчезает сразу: без трупа и
    /// срока распада, но с золотом и dirty-тайлом.
    #[test]
    fn creature_without_dead_body_is_removed_immediately() {
        let (kwd, mut world) = fixture(&[(2, 3, 3)]);
        let id = WorldCreatureId(0);
        world.creatures[0].gold = 500;
        let tile = position_tile(world.creatures[0].pose.position).expect("tile");
        world.drain_dirty_tiles();

        world.health_depleted(&kwd, id, false);

        let creature = &world.creatures[0];
        assert!(creature.removed);
        assert!(creature.health.is_none());
        assert!(creature.dead_body_since.is_none());
        assert_eq!(creature.gold, 0);
        assert!(world.creatures().all(|(other, _)| other != id));
        assert_eq!(loose_piles(&world), vec![500]);
        assert!(world.drain_dirty_tiles().contains(&tile));
    }

    /// С существом, оставляющим труп, `processHealthDepleted` не удаляет его
    /// сразу — только теряет сознание.
    #[test]
    fn creature_with_dead_body_does_not_vanish() {
        let (kwd, mut world) = fixture(&[(1, 3, 3)]);
        let id = WorldCreatureId(0);

        world.health_depleted(&kwd, id, false);

        let creature = &world.creatures[0];
        assert!(!creature.removed);
        assert_eq!(creature.condition, CreatureCondition::Unconscious);
        assert_eq!(creature.health.map(|health| health.current), Some(0));
    }

    /// C12: существо в руке недееспособно (`InHand` → `isIncapacitated`).
    #[test]
    fn hand_carried_creature_is_incapacitated() {
        let (_kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);
        assert!(!world.creatures[id.0].is_incapacitated());

        world.creatures[id.0].hand_carried = true;
        assert!(world.creatures[id.0].is_incapacitated());
    }

    /// U34: `HealthSystem.calculateHealthChange` публикует `CREATURE_HURT`
    /// при положительном уроне, и событие сразу доходит подписчику.
    #[test]
    fn damage_emits_creature_hurt_and_reaches_listener() {
        use std::sync::{Arc, Mutex};

        use crate::world::{GameEventListener, GameEventListenerRef};

        struct Recorder(Vec<GameEventType>);
        impl GameEventListener for Recorder {
            fn on_game_event(&mut self, event: &GameEvent) {
                self.0.push(event.event_type);
            }
        }

        let (kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);
        let recorder = Arc::new(Mutex::new(Recorder(Vec::new())));
        let listener: GameEventListenerRef = recorder.clone();
        world.add_game_event_listener(listener);
        world.set_damage(id, 10);
        world.take_game_events();

        world.tick_health(&kwd, 0.0, 1.0);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureHurt);
        assert_eq!(events[0].subject_kind, Some(super::super::ThingFlag::Creature));
        assert_eq!(events[0].subject_id, 1);
        assert_eq!(
            events[0].entity,
            Some(super::super::GameEventEntity::Creature(id))
        );
        assert_eq!(events[0].tile, Some((2, 2)));
        assert_eq!(
            recorder.lock().unwrap().0,
            vec![GameEventType::CreatureHurt]
        );
    }

    /// `HealthSystem.processDeath` (Java 607-610): смерть публикует
    /// `CREATURE_DIE` о существе с его позицией.
    #[test]
    fn death_emits_creature_die_event() {
        let (kwd, mut world) = fixture(&[(1, 2, 3)]);
        let id = WorldCreatureId(0);
        world.take_game_events();

        world.process_death(&kwd, id);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureDie);
        assert_eq!(events[0].subject_kind, Some(super::super::ThingFlag::Creature));
        assert_eq!(events[0].subject_id, 1);
        assert_eq!(
            events[0].entity,
            Some(super::super::GameEventEntity::Creature(id))
        );
        assert_eq!(events[0].tile, Some((2, 3)));
        // Эффект смерти: у типа без `deathEffectId` — лужа крови 129.
        let effects = world.take_generated_effects();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].effect_id, 129);
        assert_eq!(effects[0].position, [2.0, super::super::FLOOR_HEIGHT, 3.0]);
    }

    #[test]
    fn prison_hurt_event_is_not_suppressed_by_periodic_health_change() {
        let (kwd, mut world, prisoner) = prison_fixture();
        let attacker = world.push_test_creature([3.0, 2.0], OWNER, false, false);
        world.creatures[attacker.0].attack_target = Some(prisoner);
        world.game_time = 1.0;
        world.set_damage(prisoner, 4);

        world.tick_health(&kwd, 1.0, 1.0 / 30.0);

        assert_eq!(world.creatures[prisoner.0].health.unwrap().current, 96);
        assert_eq!(world.take_game_events().iter()
            .filter(|event| event.event_type == GameEventType::CreatureHurt).count(), 1);
    }

    #[test]
    fn frozen_no_body_species_shatters_before_despawning() {
        let (mut kwd, mut world) = fixture(&[(1, 2, 2)]);
        kwd.creatures.as_mut().unwrap().get_mut(&1).unwrap().flags &= !creature_flag::GENERATE_DEAD_BODY;
        let id = WorldCreatureId(0);
        world.creatures[id.0].frozen = Some(super::super::creatures::Frozen {
            start_time: 0.0, duration: 5.0, applied_to_ai: true,
        });
        world.health_depleted(&kwd, id, true);

        assert!(world.creatures[id.0].removed);
        let effects = world.take_generated_effects();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].effect_id, 260);
        assert_eq!(effects[0].position, [2.0, super::super::FLOOR_HEIGHT, 2.0]);
    }

    #[test]
    fn possessed_creature_keeps_expired_effects_and_frozen_poison_until_ai_returns() {
        let (kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);
        world.set_possessed_movement(id, [0.0, 0.0], 0.0, 0.0);
        world.creatures[id.0].invulnerable = Some(1.0);
        world.creatures[id.0].invisible = Some(1.0);
        world.creatures[id.0].armour = Some(1.0);
        world.creatures[id.0].frozen = Some(super::super::creatures::Frozen {
            start_time: 0.0, duration: 1.0, applied_to_ai: false,
        });
        world.creatures[id.0].poisoned = Some(super::super::creatures::Poisoned {
            ticks_left: 2, damage: 4,
        });

        world.tick_freeze(2.0);
        world.tick_health(&kwd, 2.0, 1.0 / 30.0);
        let mut rng = crate::navigation::JavaRandom::new(0);
        world.tick_researcher(&kwd, id, 2.0, 1.0 / 30.0, &mut rng);
        let creature = &world.creatures[id.0];
        assert!(creature.invulnerable.is_some() && creature.invisible.is_some() && creature.armour.is_some());
        assert!(creature.frozen.is_some());
        assert_eq!(creature.poisoned.unwrap().ticks_left, 2);

        world.end_possession(id);
        world.tick_researcher(&kwd, id, 3.0, 1.0 / 30.0, &mut rng);
        world.tick_freeze(3.0);
        world.tick_health(&kwd, 3.0, 1.0 / 30.0);
        let creature = &world.creatures[id.0];
        assert!(creature.invulnerable.is_none() && creature.invisible.is_none() && creature.armour.is_none());
        assert!(creature.frozen.is_none());
        assert_eq!(creature.poisoned.unwrap().ticks_left, 1);
    }

    const ENEMY: u8 = 4;
    const PRISON_TERRAIN: u8 = 11;
    const SKELETON_ID: i16 = 3;

    /// Тюрьма OWNER 3×3 с `created_creature_id = SKELETON_ID` и пленником
    /// ENEMY на внутреннем тайле (2,2); вместимость — 2.
    fn prison_fixture() -> (KwdFile, World, WorldCreatureId) {
        let mut skeleton = definition(SKELETON_ID, true);
        skeleton.attributes.hp = 80;
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|y| {
                        (0..WIDTH).map(move |x| Tile {
                            terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&y) {
                                PRISON_TERRAIN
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
                    (PRISON_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| {
                    (
                        id,
                        ok_assets::kwd::terrain::Terrain {
                            terrain_id: id,
                            flags,
                            ..ok_assets::kwd::terrain::Terrain::default()
                        },
                    )
                })
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [Room {
                    room_id: 11,
                    terrain_id: PRISON_TERRAIN,
                    name: "Prison".to_string(),
                    flags: room_flag::SPECIAL_TILES,
                    created_creature_id: SKELETON_ID,
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some([(1, definition(1, true)), (SKELETON_ID, skeleton)].into()),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: ENEMY,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 2,
                    pos_y: 2,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        let prisoner = WorldCreatureId(0);
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        world.store_prisoner(&kwd, room_index, prisoner, (2, 2));
        world.take_game_events();
        (kwd, world, prisoner)
    }

    /// Пленник при свободной вместимости поднимается Скелетом хозяина
    /// тюрьмы, с полным здоровьем и событием только ему.
    #[test]
    fn imprisoned_rises_as_skeleton_for_prison_keeper() {
        let (kwd, mut world, id) = prison_fixture();
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 11)
            .expect("prison") as u32;
        assert_eq!(world.prison_prisoner_count(room_index), 1);

        world.health_depleted(&kwd, id, false);

        assert!(world.creatures[id.0].removed, "the prisoner is replaced, not mutated");
        let (id_new, creature) = world.creatures().find(|(_, creature)| creature.creature_id == SKELETON_ID).unwrap();
        assert_ne!(id, id_new);
        assert_eq!(creature.creature_id, SKELETON_ID);
        assert_eq!(creature.owner_id, OWNER);
        assert_eq!(creature.control_id(), OWNER);
        assert!(!creature.is_imprisoned());
        assert_eq!(creature.health.map(|health| (health.current, health.maximum)), Some((80, 80)));
        assert_eq!(creature.condition, CreatureCondition::Mobile);
        assert!(creature.ai_state.is_none());
        assert_eq!(world.prison_prisoner_count(room_index), 0);
        let events = world.take_game_events();
        assert!(
            events.iter().any(|event| {
                event.event_type == GameEventType::PrisonSkeletonRisen && event.player == Some(OWNER)
            }),
            "события: {events:?}"
        );
    }

    /// Вместимость исчерпана двумя Скелетами: пленник умирает, не поднимаясь.
    #[test]
    fn imprisoned_dies_when_skeleton_capacity_exhausted() {
        let (kwd, mut world, id) = prison_fixture();
        for position in [[5.0, 5.0], [6.0, 5.0]] {
            world.spawn_creature(&kwd, SKELETON_ID, OWNER, position, 1, crate::world::SpawnKind::Place).expect("skeleton");
        }
        world.take_game_events();

        world.health_depleted(&kwd, id, false);

        let creature = &world.creatures[id.0];
        assert_eq!(creature.creature_id, 1);
        assert_eq!(creature.condition, CreatureCondition::Dead);
        assert!(creature.health.is_none());
        assert!(creature.dead_body_since.is_some());
        assert!(!creature.removed);
        let events = world.take_game_events();
        assert!(events.iter().all(|event| event.event_type != GameEventType::PrisonSkeletonRisen));
    }

    #[test]
    fn skeleton_corpse_does_not_fill_living_skeleton_capacity() {
        let (kwd, mut world, prisoner) = prison_fixture();
        let living = world.spawn_creature(&kwd, SKELETON_ID, OWNER, [5.0, 5.0], 1, crate::world::SpawnKind::Place).unwrap();
        let corpse = world.spawn_creature(&kwd, SKELETON_ID, OWNER, [6.0, 5.0], 1, crate::world::SpawnKind::Place).unwrap();
        world.process_death(&kwd, corpse);
        assert!(world.creatures[corpse.0].health.is_none());
        assert!(!world.creatures[corpse.0].removed);

        world.health_depleted(&kwd, prisoner, false);

        assert!(world.creatures[prisoner.0].removed);
        assert!(!world.creatures[corpse.0].removed);
        assert!(world.creatures[living.0].health.is_some());
        assert_eq!(world.creatures().filter(|(_, c)| c.creature_id == SKELETON_ID && c.health.is_some()).count(), 2);
    }

    /// Пленник, убитый уроном в такт смерти (`Damage`), не поднимается.
    #[test]
    fn imprisoned_killed_by_damage_does_not_rise() {
        let (kwd, mut world, id) = prison_fixture();

        world.health_depleted(&kwd, id, true);

        let creature = &world.creatures[id.0];
        assert_eq!(creature.creature_id, 1);
        assert_eq!(creature.condition, CreatureCondition::Dead);
    }

    /// Пытаемое существо умирает сразу, без бессознательного ожидания.
    #[test]
    fn tortured_creature_dies_outright() {
        let (kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[0].tortured = true;

        world.health_depleted(&kwd, id, false);

        let creature = &world.creatures[0];
        assert_eq!(creature.condition, CreatureCondition::Dead);
        assert!(creature.health.is_none());
        assert!(creature.dead_body_since.is_some());
        assert!(!creature.removed);
    }

    /// Замороженное умирающее существо раскалывается: событие смерти есть,
    /// трупа нет — Кладбищу брать нечего.
    #[test]
    fn frozen_creature_shatters_without_corpse() {
        let (kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[0].frozen = Some(super::super::creatures::Frozen {
            start_time: 0.0,
            duration: 10.0,
            applied_to_ai: true,
        });
        world.take_game_events();

        world.process_death(&kwd, id);

        let creature = &world.creatures[0];
        assert!(creature.removed);
        assert!(creature.dead_body_since.is_none());
        assert!(world.creatures().all(|(other, _)| other != id));
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureDie);
    }

    /// `delayAttacksWhenBadlyHurt`: ниже 20 % здоровья начало удара и
    /// готовность заклинаний сдвигаются на полтакта за такт; свежее
    /// заклинание (`-inf`) и порог 20 % не трогаются.
    #[test]
    fn badly_hurt_delays_spell_recharge_by_half_tick() {
        use super::super::creatures::CreatureSpellSlot;

        let (_kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);
        world.creatures[id.0].melee.started_at = Some(5.0);
        world.creatures[id.0].melee.swipe = true;
        world.creatures[id.0].spellbook.push(CreatureSpellSlot {
            spell_id: 10,
            recharge_until: 20.0,
        });
        world.creatures[id.0].spellbook.push(CreatureSpellSlot {
            spell_id: 11,
            recharge_until: f64::NEG_INFINITY,
        });

        let health = crate::movement::Health { current: 10, maximum: 100 };
        world.creatures[id.0].delay_attacks_when_badly_hurt(health, 0.5);

        let creature = &world.creatures[id.0];
        assert_eq!(creature.melee.started_at, Some(5.25));
        assert!(!creature.melee.swipe);
        assert_eq!(creature.spellbook[0].recharge_until, 20.25);
        assert!(creature.spellbook[1].recharge_until.is_infinite());

        // Ровно 20 % — уже не «ниже пятой части»: повторного сдвига нет.
        let health = crate::movement::Health { current: 20, maximum: 100 };
        world.creatures[id.0].delay_attacks_when_badly_hurt(health, 0.5);
        assert_eq!(world.creatures[id.0].spellbook[0].recharge_until, 20.25);
    }

    /// `CreatureController.wakeUp`: здоровье при пробуждении — усечённый
    /// остаток срока умирания в тактах: (3 − 0.25) × 30 = 82.5 → 82, не 83.
    #[test]
    fn wake_up_truncates_remaining_dying_ticks() {
        let (kwd, mut world) = fixture(&[(1, 2, 2)]);
        let id = WorldCreatureId(0);

        world.process_unconscious(&kwd, id);
        world.advance_logic_time(0.25);
        world.wake_up_creature(id);

        let creature = &world.creatures[id.0];
        assert_eq!(creature.health.map(|health| health.current), Some(82));
        assert_eq!(creature.condition, CreatureCondition::Mobile);
        assert!(creature.unconscious_since.is_none());
    }

    /// Подъём Скелета перестраивает книгу заклинаний под новый вид:
    /// чужие заклинания пленника и отложенный каст не достаются ему.
    #[test]
    fn skeleton_spellbook_is_rebuilt_without_foreign_spells() {
        use super::super::creatures::CreatureSpellSlot;

        let (kwd, mut world, id) = prison_fixture();
        world.creatures[id.0].spellbook.push(CreatureSpellSlot {
            spell_id: 99,
            recharge_until: 123.0,
        });
        world.creatures[id.0].cast_pending = Some((99, super::super::creatures::CreatureCastTarget::Creature(id)));
        world.creatures[id.0].name = "Former prisoner".into();
        world.creatures[id.0].blood_type = "PoE".into();
        world.creatures[id.0].pose.rotation = 0.75;
        world.creatures[id.0].pose.position = [2.25, 2.0];
        world.creatures[id.0].trigger_id = Some(21);
        world.creatures[id.0].level = 9;
        world.creatures[id.0].experience = 400;
        world.creatures[id.0].base_speed = 42.0;
        world.creatures[id.0].melee.damage = 80;
        world.creatures[id.0].melee.started_at = Some(123.0);
        world.creatures[id.0].hero_objective_kind = 1;
        world.set_utils_random_seed(31);

        world.health_depleted(&kwd, id, false);

        assert!(world.creatures[id.0].removed, "the prisoner is replaced, not mutated");
        let (id_new, creature) = world.creatures().find(|(_, creature)| creature.creature_id == SKELETON_ID).unwrap();
        assert_ne!(id, id_new);
        assert_eq!(creature.creature_id, SKELETON_ID);
        assert!(creature.spellbook().is_empty());
        assert_eq!(creature.cast_pending, None);
        assert_eq!(creature.name(), "Former prisoner");
        assert_eq!(creature.blood_type(), "PoE");
        assert_eq!(creature.pose.rotation, 0.75);
        assert_eq!(creature.pose.position, [2.25, 2.0]);
        assert_eq!(creature.trigger_id, Some(21));
        assert_eq!(creature.level, 1);
        assert_eq!(creature.experience, 0);
        let def = kwd.creatures.as_ref().unwrap().get(&SKELETON_ID).unwrap();
        let attrs = super::super::experience::attributes_at_level(&kwd, def, 1);
        assert_eq!(creature.base_speed, attrs.speed);
        assert_eq!(creature.melee.damage, attrs.melee_damage);
        assert!(creature.melee.started_at.is_none());
        assert_eq!(creature.hero_objective_kind, 0);
        assert_eq!(world.utils_random.next_int(100), crate::navigation::JavaRandom::new(31).next_int(100));
    }

    /// `extendStun`: лежащего бьёт не бес — остаток продлевается на
    /// `min(остаток оглушения * процент, сколько уже пролежал)`; удар беса
    /// ничего не продлевает.
    #[test]
    fn extend_stun_only_from_non_imp_attacker() {
        let (mut kwd, mut world) = fixture(&[(1, 2, 2), (1, 3, 2)]);
        kwd.imp_id = Some(1);
        let percent = MiscType::StunTimePercentageIncreaseWhenHit;
        kwd.vars.variables.insert(
            percent.value(),
            ok_assets::kwd::variables::MiscVariable {
                variable_id: percent.value(),
                value: 50.0,
                ..ok_assets::kwd::variables::MiscVariable::default()
            },
        );
        let victim = WorldCreatureId(0);
        let attacker = WorldCreatureId(1);
        world.creatures[victim.0].stun_duration = 4.0;
        world.knock_down(&kwd, victim);
        // Анимаций у фикстуры нет: полный срок `FALLEN`+`GETTING_UP` = 4.
        world.creatures[victim.0].fall_recovery = Some(2.0);
        // Фикстура даёт всем вид 1, а бес тоже 1: атакующий сначала не бес.
        world.creatures[attacker.0].creature_id = 2;
        world.creatures[attacker.0].attack_target = Some(victim);

        world.extend_stun(&kwd, victim);
        // Пролежал 2 с, остаток 2, продление min(2 * 50%, 2) = 1.
        assert_eq!(world.creatures[victim.0].fall_recovery, Some(3.0));

        world.creatures[attacker.0].creature_id = kwd.imp_id.expect("imp id из фикстуры");
        world.extend_stun(&kwd, victim);
        assert_eq!(world.creatures[victim.0].fall_recovery, Some(3.0));
    }
}
