//! Порт `CreatureExperienceSystem` и `CreatureExperience`
//! (`toniarts.openkeeper.game.logic`, `game.component`), а также
//! `CreaturesController.setAttributesByLevel` (OpenKeeper, GPL-3.0-or-later).
//!
//! Опыт за бой начисляется каждый такт, за работу — раз в секунду, тренировка
//! даёт опыт каждый такт. Уровень поднимает `CreaturesController.levelUpCreature`:
//! новый уровень начинает с нуля опыта, характеристики пересчитываются по
//! процентам `CreatureStats` уровня, а текущее здоровье сохраняет долю от
//! максимума. Перенесены и странности оригинала: первый такт работы только
//! заводит счётчик времени (нулевой вклад), опыт сверх порога нового уровня
//! теряется, а не переносится.
//!
//! Не перенесены установка `TaskComponent` типа `TRAIN` и
//! `CombatPitFighter` — комнаты тренировки и Арены ещё не реализованы.
//! Поля `training_task`/`training_started`/`combat_pit_fighter` уже
//! повторяют их влияние на опыт и будут выставляться этими системами.
//! `setSpells` перенесён в `creature_spells.rs` и вызывается здесь при
//! повышении уровня, как в `CreaturesController.levelUpCreature`;
//! состояние `CAST_SPELL` оригинал считает боем для опыта.

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::{creature_stat_type as stat, MiscType};
use ok_assets::kwd::KwdFile;

use super::{CreatureCondition, GameEvent, GameEventType, World, WorldCreatureId};
use crate::movement::position_tile;
use crate::world::research_work::AiState;

/// `Utils.MAX_CREATURE_LEVEL`.
pub const MAX_CREATURE_LEVEL: i32 = 10;

/// `CreaturesController.HERO_LAIR_TERRAIN_ID`.
const HERO_LAIR_TERRAIN_ID: u8 = 35;

/// Порт `CreatureExperienceSystem.ExperienceGainReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExperienceGainReason {
    None,
    Working,
    Fighting,
}

/// Характеристики существа, которые `setAttributesByLevel` пересчитывает по
/// уровню. Отдельная структура позволяет одинаково задать их при загрузке и
/// при повышении уровня.
pub(super) struct LevelAttributes {
    pub height: f32,
    pub max_health: i32,
    pub own_land_health_increase: i32,
    pub fear: i32,
    pub threat: i32,
    pub pay: i32,
    pub max_gold: i32,
    pub hunger_fill: i32,
    pub mana_gen_prayer: i32,
    pub experience_to_next_level: i32,
    pub experience_per_second: i32,
    pub experience_per_tick_training: i32,
    pub research_per_tick: i32,
    pub manufacture_per_tick: i32,
    pub decompose_value: i32,
    pub speed: f32,
    pub run_speed: f32,
    pub torture_time_to_convert: f32,
    pub possession_mana_cost: i32,
    pub distance_can_hear: f32,
    pub melee_damage: i32,
    pub melee_recharge: f32,
}

/// `CreaturesController.setAttributesByLevel` без записи компонентов.
pub(super) fn attributes_at_level(kwd: &KwdFile, def: &Creature, level: i32) -> LevelAttributes {
    let stats = kwd.vars.creature_statistics.get(&level);
    // `getStatPercent`: если данных уровня нет вообще — 100%. В реальных KWD
    // набор статов уровня полный, как и ожидает оригинал.
    let percent = |stat_id: i32| stats.and_then(|s| s.get(&stat_id)).map_or(100, |s| s.value);
    let scale = |value: i32, stat_id: i32| value * percent(stat_id) / 100;
    let scale_float = |value: f32, stat_id: i32| value * percent(stat_id) as f32 / 100.0;
    let ticks_per_sec = i32::from(kwd.level.as_ref().map_or(30, |level| level.ticks_per_sec).max(1));
    // `getPointsPerTick`: сначала целочисленное деление на такты, но не
    // меньше единицы, затем процент уровня.
    let per_tick = |points_per_second: i32, stat_id: i32| {
        if points_per_second <= 0 {
            0
        } else {
            scale((points_per_second / ticks_per_sec).max(1), stat_id)
        }
    };
    let a = def.attributes;
    LevelAttributes {
        height: scale_float(a.height, stat::HEIGHT_TILES),
        max_health: scale(i32::from(a.hp), stat::HEALTH),
        // `Regeneration` существует только при положительном значении.
        own_land_health_increase: scale(i32::from(a.own_land_health_increase), stat::OWN_LAND_HEALTH_INCREASE_PER_SECOND)
            .max(0),
        fear: scale(i32::from(a.fear), stat::FEAR),
        threat: scale(i32::from(a.threat), stat::THREAT),
        pay: scale(i32::from(a.pay), stat::PAY),
        max_gold: scale(i32::from(a.max_gold_held), stat::MAX_GOLD_HELD),
        hunger_fill: scale(i32::from(a.hunger_fill), stat::HUNGER_FILL_CHICKENS),
        mana_gen_prayer: scale(i32::from(a.mana_gen_prayer), stat::MANA_GENERATED_BY_PRAYER_PER_SECOND),
        experience_to_next_level: scale(
            i32::from(a.exp_for_next_level),
            stat::EXPERIENCE_POINTS_FOR_NEXT_LEVEL,
        ),
        experience_per_second: scale(i32::from(a.exp_per_second), stat::EXPERIENCE_POINTS_PER_SECOND),
        experience_per_tick_training: per_tick(
            i32::from(a.exp_per_second_training),
            stat::EXPERIENCE_POINTS_FROM_TRAINING_PER_SECOND,
        ),
        research_per_tick: per_tick(i32::from(a.research_per_second), stat::RESEARCH_POINTS_PER_SECOND),
        manufacture_per_tick: per_tick(
            i32::from(a.manufacture_per_second),
            stat::MANUFACTURE_POINTS_PER_SECOND,
        ),
        decompose_value: scale(i32::from(a.decompose_value), stat::DECOMPOSE_VALUE),
        // Оригинал не масштабирует скорости по уровню.
        speed: a.speed,
        run_speed: a.run_speed,
        torture_time_to_convert: scale_float(
            a.torture_time_to_convert,
            stat::TORTURE_TIME_TO_CONVERT_SECONDS,
        ),
        possession_mana_cost: scale(
            i32::from(a.possession_mana_cost),
            stat::POSSESSION_MANA_COST_PER_SECOND,
        ),
        distance_can_hear: scale_float(a.distance_can_hear, stat::DISTANCE_CAN_HEAR_TILES),
        melee_damage: scale(i32::from(def.melee_damage), stat::MELEE_DAMAGE),
        melee_recharge: scale_float(def.melee_recharge, stat::MELEE_RECHARGE_TIME_SECONDS),
    }
}

/// `Variable.MiscVariable` или значение по умолчанию, если переменной нет.
fn misc_or(kwd: &KwdFile, kind: MiscType, default: i32) -> i32 {
    kwd.vars
        .variables
        .get(&kind.value())
        .map_or(default, |variable| variable.value as i32)
}

/// Снимок `CreatureExperience` на начало такта для `trainingEntities`.
/// `EntitySet` в Java не видит изменений, сделанных в этом же такте, поэтому
/// тренировка считает от старого опыта и затирает боевой прирост.
#[derive(Clone, Copy)]
struct TrainingSnapshot {
    level: u8,
    experience: i32,
    experience_to_next_level: i32,
    experience_per_second: i32,
    experience_per_tick_training: i32,
}

impl World {
    /// `CreatureExperienceSystem.processTick`.
    pub(super) fn tick_creature_experience(&mut self, kwd: &KwdFile, tpf: f32) {
        let imp_experience_gain_per_second =
            misc_or(kwd, MiscType::ImpExperienceGainPerSecond, 0);
        let training_room_max_experience_level = misc_or(
            kwd,
            MiscType::TrainingRoomMaxExperienceLevel,
            MAX_CREATURE_LEVEL,
        );
        let combat_pit_max_level =
            misc_or(kwd, MiscType::CombatPitMaxExperienceLevel, MAX_CREATURE_LEVEL);
        let experience_loss_per_tick =
            misc_or(kwd, MiscType::EPLossSecondWhileNotTraining, 0);

        // `trainingEntities` набирается в начале такта; всё, что цикл опыта
        // изменит ниже, тренировка увидит только в следующем такте.
        let training: Vec<Option<TrainingSnapshot>> = self
            .creatures
            .iter()
            .map(|creature| {
                (creature.training_started
                    && !creature.hand_carried
                    && !creature.removed
                    && creature.condition != CreatureCondition::Dead).then_some(
                    TrainingSnapshot {
                        level: creature.level,
                        experience: creature.experience,
                        experience_to_next_level: creature.experience_to_next_level,
                        experience_per_second: creature.experience_per_second,
                        experience_per_tick_training: creature.experience_per_tick_training,
                    },
                )
            })
            .collect();

        // Java drops a creature out of the CreatureAi query on pickup or
        // removal, including its accumulated work time. Unconsciousness
        // alone is not a reason to exclude it.
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            let creature = &self.creatures[index];
            if !creature.has_creature_ai() {
                self.creatures[index].experience_work_time = None;
                continue;
            }
            self.handle_experience(
                kwd,
                id,
                tpf,
                imp_experience_gain_per_second,
                combat_pit_max_level,
            );
            if experience_loss_per_tick > 0 && !self.creatures[index].training_task {
                self.lose_experience(kwd, id, experience_loss_per_tick);
            }
        }

        // `trainingEntities`: задача TRAIN уже началась. `CreatureAi` в Java
        // есть и у без сознания, поэтому состояние ИИ здесь не проверяется.
        for (index, snapshot) in training.iter().enumerate() {
            if let Some(snapshot) = snapshot {
                self.handle_training(
                    kwd,
                    WorldCreatureId(index),
                    training_room_max_experience_level,
                    snapshot,
                );
            }
        }
    }

    /// `handleEntity`: бой даёт опыт каждый такт, работа — раз в секунду.
    fn handle_experience(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        tpf: f32,
        imp_experience_gain_per_second: i32,
        combat_pit_max_level: i32,
    ) {
        let creature = &self.creatures[id.0];
        if i32::from(creature.level) >= MAX_CREATURE_LEVEL {
            return;
        }
        // Арена учит только до своего предела.
        if i32::from(creature.level) >= combat_pit_max_level && creature.is_combat_pit_fighter() {
            return;
        }

        let reason = self.experience_gain_reason(kwd, id);
        if reason == ExperienceGainReason::None {
            return;
        }

        if reason != ExperienceGainReason::Fighting {
            // `compute`: при первом обращении значение 0.0 и такт не
            // засчитывается; далее накапливается `tpf`.
            let time_working = match self.creatures[id.0].experience_work_time {
                None => {
                    self.creatures[id.0].experience_work_time = Some(0.0);
                    return;
                }
                Some(time) => time + f64::from(tpf),
            };
            self.creatures[id.0].experience_work_time = Some(time_working);
            if time_working < 1.0 {
                return;
            }
            // `merge(-1.0, Double::sum)`: остаток переносится.
            self.creatures[id.0].experience_work_time = Some(time_working - 1.0);
        }

        let gain = self.experience_gain(kwd, id, reason, imp_experience_gain_per_second);
        self.add_experience(kwd, id, gain);
    }

    /// `handleTraining`: тренировка даёт опыт каждый такт, но не больше
    /// оставшегося до следующего уровня. Все значения берутся из снимка
    /// начала такта, поэтому боевой прирост этого такта затирается.
    fn handle_training(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        training_room_max_level: i32,
        snapshot: &TrainingSnapshot,
    ) {
        let level = i32::from(snapshot.level);
        if level >= MAX_CREATURE_LEVEL || level >= training_room_max_level {
            return;
        }
        let still_needed = snapshot.experience_to_next_level - snapshot.experience;
        let gain = snapshot
            .experience_per_tick_training
            .min(still_needed)
            .max(0);
        let experience = snapshot.experience + gain;
        if experience >= snapshot.experience_to_next_level {
            self.level_up_creature(kwd, id, level + 1, 0);
        } else {
            let creature = &mut self.creatures[id.0];
            creature.level = snapshot.level;
            creature.experience = experience;
            creature.experience_to_next_level = snapshot.experience_to_next_level;
            creature.experience_per_second = snapshot.experience_per_second;
            creature.experience_per_tick_training = snapshot.experience_per_tick_training;
        }
    }

    /// `loseExperience`: уровни не теряются, опыт останавливается на нуле.
    fn lose_experience(&mut self, kwd: &KwdFile, id: WorldCreatureId, loss_per_tick: i32) {
        let creature = &self.creatures[id.0];
        if i32::from(creature.level) < MAX_CREATURE_LEVEL && creature.experience > 0 {
            let loss = loss_per_tick.min(creature.experience);
            self.add_experience(kwd, id, -loss);
        }
    }

    /// `addExperience`: при достижении порога уровень повышается, и новый
    /// уровень начинает с нуля — излишек опыта теряется, как в оригинале.
    fn add_experience(&mut self, kwd: &KwdFile, id: WorldCreatureId, gain: i32) {
        let creature = &self.creatures[id.0];
        let experience = creature.experience + gain;
        if experience >= creature.experience_to_next_level {
            self.level_up_creature(kwd, id, i32::from(creature.level) + 1, 0);
        } else {
            self.creatures[id.0].experience = experience;
        }
    }

    /// `CreaturesController.levelUpCreature`: пересчитать характеристики по
    /// уровню, сохранив долю текущего здоровья и золото в руках.
    pub fn level_up_creature(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        level: i32,
        experience: i32,
    ) {
        let creature_id = self.creatures[id.0].creature_id;
        let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature_id)) else {
            return;
        };
        let attrs = attributes_at_level(kwd, def, level);
        let creature = &mut self.creatures[id.0];
        // Уровень в оригинале `int`, но выше `MAX_CREATURE_LEVEL` не поднимается.
        creature.level = level.clamp(0, i32::from(u8::MAX)) as u8;
        creature.experience = experience;
        creature.height = attrs.height;
        creature.fear = attrs.fear;
        creature.threat = attrs.threat;
        creature.pay = attrs.pay;
        creature.max_gold = attrs.max_gold;
        creature.hunger_fill = attrs.hunger_fill;
        creature.mana_gen_prayer = attrs.mana_gen_prayer;
        creature.experience_to_next_level = attrs.experience_to_next_level;
        creature.experience_per_second = attrs.experience_per_second;
        creature.experience_per_tick_training = attrs.experience_per_tick_training;
        creature.research_per_tick = attrs.research_per_tick;
        creature.manufacture_per_tick = attrs.manufacture_per_tick;
        creature.decompose_value = attrs.decompose_value;
        // Скорости оригинал берёт из записи существа без поправки на уровень.
        creature.base_speed = attrs.speed;
        creature.run_speed = attrs.run_speed;
        creature.torture_time_to_convert = attrs.torture_time_to_convert;
        creature.possession_mana_cost = attrs.possession_mana_cost;
        if let Some(senses) = creature.senses.as_mut() {
            senses.hear = attrs.distance_can_hear;
        }
        if let Some(health) = creature.health.as_mut() {
            let previous_max = health.maximum;
            health.maximum = attrs.max_health;
            // `HealthSystem` и `setAttributesByLevel` хранят здоровье целым.
            if previous_max != 0 {
                health.current = health.maximum * health.current / previous_max;
            }
            creature.own_land_health_increase = attrs.own_land_health_increase;
        }
        creature.melee.damage = attrs.melee_damage;
        creature.melee.recharge = attrs.melee_recharge;
        // `goldComponent.gold` вызывающий код возвращает из сохранённого
        // значения, поэтому золото в руках не меняется.
        // `CreaturesController.levelUpCreature`: событие видно всем.
        let (creature_id, position) = {
            let creature = &self.creatures[id.0];
            (creature.creature_id, creature.pose.position)
        };
        self.emit_game_event(
            GameEvent::new(GameEventType::CreatureLevelUp)
                .about_creature(id, creature_id, position),
        );
        // `CreaturesController.levelUpCreature`: заклинания по новому уровню.
        self.set_spells(kwd, id);
    }

    /// `isFightingACreature` + `isEntityWorking` из `handleEntity`.
    fn experience_gain_reason(&self, kwd: &KwdFile, id: WorldCreatureId) -> ExperienceGainReason {
        if self.is_fighting_a_creature(id) {
            return if self.is_worker_fighting_without_gain(kwd, id) {
                ExperienceGainReason::None
            } else {
                ExperienceGainReason::Fighting
            };
        }
        if self.is_entity_working(id) {
            ExperienceGainReason::Working
        } else {
            ExperienceGainReason::None
        }
    }

    /// `CreaturesController.levelUpTools`: живые Hero Toolbox существа
    /// (`tool == true`, с компонентом здоровья), всё ещё стоящие на
    /// Hero Lair, получают уровень индикатора и ноль опыта. Игрока
    /// оригинал не фильтрует: `tool`-существа принадлежат GOOD, а
    /// индикатор поворачивает хранитель. Существо в руке теряет
    /// позицию (Java снимает `Position`), поэтому не попадает в набор.
    pub(super) fn level_up_tools(&mut self, kwd: &KwdFile, level: i32) {
        let targets: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter_map(|(index, creature)| {
                if !creature.tool
                    || creature.removed
                    || creature.hand_carried
                    || creature.condition == CreatureCondition::Dead
                    || creature.health.is_none()
                    || i32::from(creature.level) == level
                {
                    return None;
                }
                let tile = position_tile(creature.pose.position)?;
                self.tile(tile.0, tile.1)
                    .is_some_and(|state| state.terrain_id == HERO_LAIR_TERRAIN_ID)
                    .then_some(WorldCreatureId(index))
            })
            .collect();
        for id in targets {
            self.level_up_creature(kwd, id, level, 0);
        }
    }

    /// `isFightingACreature`: цель — существо, путь не строится, состояние
    /// боя уже наступило.
    fn is_fighting_a_creature(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        if !matches!(
            creature.ai_state,
            Some(AiState::Fight | AiState::MeleeAttack | AiState::CastSpell)
        ) {
            return false;
        }
        if creature.navigation.is_some() {
            return false;
        }
        creature
            .attack_target
            .is_some_and(|target| target.0 < self.creatures.len())
    }

    /// `isWorkerFightingWithoutGain`: рабочий-не-герой (бес) в бою не учится.
    fn is_worker_fighting_without_gain(&self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        if creature.ai_state == Some(AiState::Work) || !creature.worker {
            return false;
        }
        kwd.creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
            .is_some_and(|def| !def.has_flag(ok_assets::kwd::creatures::creature_flag::IS_GOOD))
    }

    /// `isEntityWorking`: состояние WORK, рабочий и задача не является только
    /// переходом в точку (`GO_TO_LOCATION`, `KILL_PLAYER`).
    fn is_entity_working(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        creature.ai_state == Some(AiState::Work)
            && creature.worker
            && (has_worker_job(creature) || self.gold_work.contains_key(&id))
    }

    /// `getCreatureExperienceGain`.
    fn experience_gain(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        reason: ExperienceGainReason,
        imp_experience_gain_per_second: i32,
    ) -> i32 {
        let creature = &self.creatures[id.0];
        match reason {
            // Опыт за секунду боя, размазанный по тактам, но не меньше единицы.
            ExperienceGainReason::Fighting => {
                if creature.experience_per_second > 0 {
                    (creature.experience_per_second / i32::from(self.ticks_per_sec.max(1))).max(1)
                } else {
                    0
                }
            }
            // Любой рабочий, включая героя-гнома, учится опыту беса со своих
            // работ. Ветка с личным опытом недостижима, пока состояние WORK,
            // но повторена как в оригинале.
            ExperienceGainReason::Working => {
                if kwd.imp_id == Some(creature.creature_id) || creature.ai_state == Some(AiState::Work) {
                    imp_experience_gain_per_second
                } else {
                    creature.experience_per_second
                }
            }
            ExperienceGainReason::None => 0,
        }
    }
}

/// Набор `GOING_SOMEWHERE` оригинала: задачи, которые только ведут в точку.
fn has_worker_job(creature: &super::WorldCreature) -> bool {
    // `KILL_PLAYER` в Rust пока не имеет отдельного `TaskComponent`, но
    // состояние WORK с этой целью опыта не даёт.
    if creature.kill_player.is_some() {
        return false;
    }
    creature.dig_work.is_some()
        || creature.haul_work.is_some()
        || creature.research_work.is_some()
        || creature.eat_work.is_some()
        || creature.lair_work.is_some()
        || creature.pay_work.is_some()
        || creature.mood_work.is_some()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use ok_assets::kwd::creatures::{creature_flag, Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{
        thing_creature_flag, thing_creature_flag2, CreatureThing, GoodCreature, KeeperCreature,
        Thing,
    };
    use ok_assets::kwd::variables::{
        creature_stat_type as stat, CreatureStats, MiscType, MiscVariable,
    };
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use crate::movement::Route;
    use crate::world::research_work::AiState;
    use crate::world::{
        CreatureCondition, GameEventType, World, WorldCreature, WorldCreatureId,
    };

    const TICKS_PER_SEC: u16 = 30;
    const OWNER: u8 = 3;
    const ROWS: [&str; 3] = ["..........", "..........", ".........."];

    /// Запись типа существа из `k=v,...`, по умолчанию как в `ExperienceParityTest`.
    fn definition(id: i16, spec: &str) -> Creature {
        let values: HashMap<&str, &str> = spec
            .split(',')
            .filter(|pair| !pair.is_empty())
            .map(|pair| pair.split_once('=').unwrap())
            .collect();
        let get = |key: &str, default: &str| values.get(key).copied().unwrap_or(default).to_string();
        let int = |key: &str, default: i32| get(key, &default.to_string()).parse::<i32>().unwrap();
        let float = |key: &str, default: f32| get(key, &default.to_string()).parse::<f32>().unwrap();
        let mut flags = 0;
        if int("worker", 0) == 1 {
            flags |= creature_flag::IS_WORKER;
        }
        if int("good", 0) == 1 {
            flags |= creature_flag::IS_GOOD;
        }
        if int("evil", 0) == 1 {
            flags |= creature_flag::IS_EVIL;
        }
        Creature {
            creature_id: id,
            flags,
            melee_damage: int("melee", 10) as u16,
            melee_range: 1.0,
            melee_recharge: float("recharge", 1.0),
            attributes: CreatureAttributes {
                width: 0.75,
                height: float("height", 0.75),
                hp: int("hp", 100) as u16,
                speed: float("speed", 2.0),
                run_speed: float("run", 3.0),
                distance_can_see: float("see", 8.0),
                distance_can_hear: float("hear", 8.0),
                fear: int("fear", 0) as u16,
                threat: int("threat", 0) as u16,
                exp_for_next_level: int("expnext", 100) as u16,
                exp_per_second: int("expsec", 30) as u16,
                exp_per_second_training: int("train", 150) as u16,
                research_per_second: int("research", 60) as u16,
                manufacture_per_second: int("manufacture", 60) as u16,
                decompose_value: int("decompose", 10) as u16,
                pay: int("pay", 10) as u16,
                max_gold_held: int("maxgold", 100) as u16,
                hunger_fill: int("hunger", 0) as u8,
                mana_gen_prayer: int("mana", 0) as u16,
                torture_time_to_convert: float("torture", 2.0),
                possession_mana_cost: int("possess", 1) as i16,
                own_land_health_increase: int("ownland", 0) as i16,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        }
    }

    fn stat_id(name: &str) -> i32 {
        match name {
            "height" => stat::HEIGHT_TILES,
            "hp" => stat::HEALTH,
            "fear" => stat::FEAR,
            "threat" => stat::THREAT,
            "melee" => stat::MELEE_DAMAGE,
            "pay" => stat::PAY,
            "maxgold" => stat::MAX_GOLD_HELD,
            "initialgold" => stat::INITIAL_GOLD_HELD,
            "hunger" => stat::HUNGER_FILL_CHICKENS,
            "mana" => stat::MANA_GENERATED_BY_PRAYER_PER_SECOND,
            "next" => stat::EXPERIENCE_POINTS_FOR_NEXT_LEVEL,
            "sec" => stat::EXPERIENCE_POINTS_PER_SECOND,
            "train" => stat::EXPERIENCE_POINTS_FROM_TRAINING_PER_SECOND,
            "research" => stat::RESEARCH_POINTS_PER_SECOND,
            "manufacture" => stat::MANUFACTURE_POINTS_PER_SECOND,
            "decompose" => stat::DECOMPOSE_VALUE,
            "torture" => stat::TORTURE_TIME_TO_CONVERT_SECONDS,
            "possess" => stat::POSSESSION_MANA_COST_PER_SECOND,
            "ownland" => stat::OWN_LAND_HEALTH_INCREASE_PER_SECOND,
            "hear" => stat::DISTANCE_CAN_HEAR_TILES,
            "recharge" => stat::MELEE_RECHARGE_TIME_SECONDS,
            other => panic!("неизвестный стат {other}"),
        }
    }

    fn level_stats(field: &str) -> BTreeMap<i32, BTreeMap<i32, CreatureStats>> {
        let mut result = BTreeMap::new();
        if field == "-" {
            return result;
        }
        for spec in field.split(';') {
            let (level, pairs) = spec.split_once(':').unwrap();
            let level: i32 = level.parse().unwrap();
            let mut stats: BTreeMap<i32, CreatureStats> = (0..=31)
                .map(|stat_id| {
                    (
                        stat_id,
                        CreatureStats {
                            stat_id,
                            value: 100,
                            level,
                        },
                    )
                })
                .collect();
            for pair in pairs.split(',') {
                if pair.is_empty() {
                    continue;
                }
                let (name, value) = pair.split_once('=').unwrap();
                let stat_id = stat_id(name);
                stats.get_mut(&stat_id).unwrap().value = value.parse().unwrap();
            }
            result.insert(level, stats);
        }
        result
    }

    fn fixture(fields: &[&str]) -> KwdFile {
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: TICKS_PER_SEC,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: ROWS[0].len() as u32,
                height: ROWS.len() as u32,
                tiles: ROWS
                    .iter()
                    .flat_map(|row| {
                        row.bytes().map(|_| Tile {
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
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                fields[3]
                    .split(';')
                    .enumerate()
                    .map(|(index, spec)| ((index + 1) as i16, definition((index + 1) as i16, spec)))
                    .collect(),
            ),
            things: Some(
                fields[2]
                    .split(';')
                    .map(|start| {
                        let parts: Vec<&str> = start.split(':').collect();
                        let (x, y) = (parts[0], parts[1]);
                        Thing::KeeperCreature(KeeperCreature {
                            player_id: OWNER,
                            base: CreatureThing {
                                creature_id: parts[2].parse().unwrap(),
                                pos_x: x.parse().unwrap(),
                                pos_y: y.parse().unwrap(),
                                level: parts[3].parse().unwrap(),
                                initial_health: parts[8].parse().unwrap(),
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
        kwd.imp_id = Some(1);
        kwd.vars.creature_statistics = level_stats(fields[4]);
        let misc: Vec<i32> = fields[5].split(',').map(|value| value.parse().unwrap()).collect();
        for (kind, value) in [
            (MiscType::ImpExperienceGainPerSecond, misc[0]),
            (MiscType::TrainingRoomMaxExperienceLevel, misc[1]),
            (MiscType::CombatPitMaxExperienceLevel, misc[2]),
            (MiscType::EPLossSecondWhileNotTraining, misc[3]),
        ] {
            let variable_id = kind.value();
            kwd.vars.variables.insert(
                variable_id,
                MiscVariable {
                    variable_id,
                    value: value as f32,
                    ..MiscVariable::default()
                },
            );
        }
        kwd
    }

    fn state(value: &str) -> AiState {
        match value {
            "IDLE" => AiState::Idle,
            "WORK" => AiState::Work,
            "FIGHT" => AiState::Fight,
            "MELEE_ATTACK" => AiState::MeleeAttack,
            "ENTERING_DUNGEON" => AiState::EnteringDungeon,
            "UNCONSCIOUS" => AiState::Idle,
            other => panic!("неизвестное состояние {other}"),
        }
    }

    fn scaled(value: f32) -> i32 {
        (value * 1000.0).round() as i32
    }

    fn describe(creature: &WorldCreature) -> String {
        let hp = creature
            .health
            .map_or_else(|| "-".to_string(), |health| format!("{}/{}", health.current, health.maximum));
        let hear = creature
            .senses
            .map_or_else(|| "-".to_string(), |senses| scaled(senses.hear).to_string());
        format!(
            "L{}/e{}/n{}/hp{}/h{}/fear{}/threat{}/pay{}/g{}/r{}/t{}/m{}/d{}/dmg{}/rc{}/hear{}",
            creature.level,
            creature.experience,
            creature.experience_to_next_level,
            hp,
            scaled(creature.height),
            creature.fear,
            creature.threat,
            creature.pay,
            creature.max_gold,
            creature.research_per_tick,
            creature.experience_per_tick_training,
            creature.mana_gen_prayer,
            creature.decompose_value,
            creature.melee.damage,
            scaled(creature.melee.recharge),
            hear
        )
    }

    fn replay(fields: &[&str]) -> String {
        let kwd = fixture(fields);
        let ticks: u32 = fields[1].parse().unwrap();
        let mut world = World::new(&kwd, &[OWNER]).unwrap();
        let starts: Vec<&str> = fields[2].split(';').collect();
        assert_eq!(starts.len(), world.creatures.len());
        for (index, start) in starts.iter().enumerate() {
            let parts: Vec<&str> = start.split(':').collect();
            let creature = &mut world.creatures[index];
            creature.ai_state = Some(state(parts[4]));
            match parts[5] {
                "-" => {}
                "DIG_TILE" => creature.dig_work = Some(super::super::dig_work::test_work((0, 0))),
                "GO_TO_LOCATION" => {}
                "TRAIN" => {
                    creature.training_task = true;
                    creature.training_started = true;
                }
                "TRAIN_WALK" => creature.training_task = true,
                other => panic!("неизвестная задача {other}"),
            }
            creature.experience = parts[7].parse().unwrap();
            if parts[6] != "-" {
                creature.attack_target = Some(WorldCreatureId(parts[6].parse().unwrap()));
            }
            creature.combat_pit_room = (parts[9] == "1").then_some(0);
            if parts.len() > 10 && parts[10] == "1" {
                creature.navigation = Some(Route {
                    target: (0, 0),
                    face: None,
                    waypoints: Vec::new(),
                });
            }
            if parts[4] == "UNCONSCIOUS" {
                creature.condition = CreatureCondition::Unconscious;
            }
        }

        let mut trace = Vec::new();
        let mut descriptions: Vec<Option<String>> = vec![None; world.creatures.len()];
        for tick in 1..=ticks {
            world.tick_creature_experience(&kwd, 1.0 / f32::from(TICKS_PER_SEC));
            for (index, creature) in world.creatures.iter().enumerate() {
                let description = describe(creature);
                if descriptions[index].as_deref() != Some(&description) {
                    trace.push(format!("{tick} @{index}={description}"));
                    descriptions[index] = Some(description);
                }
            }
        }
        trace.join(";")
    }

    #[test]
    fn carried_creature_keeps_experience_and_resets_work_time() {
        let kwd = fixture(&["held-loss", "0", "1:1:1:1:IDLE:-:-:10:100:0",
            "worker=0,expnext=100", "-", "7,2,5,2"]);
        let mut world = World::new(&kwd, &[OWNER]).unwrap();
        let creature = &mut world.creatures[0];
        creature.experience = 10;
        creature.experience_work_time = Some(0.5);
        creature.hand_carried = true;
        world.tick_creature_experience(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[0].experience, 10);
        assert_eq!(world.creatures[0].experience_work_time, None);

        world.creatures[0].hand_carried = false;
        world.tick_creature_experience(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[0].experience, 8);
    }

    #[test]
    fn possession_pauses_experience_loss_until_creature_ai_returns() {
        let kwd = fixture(&["possessed-loss", "0", "1:1:1:1:IDLE:-:-:10:100:0",
            "worker=0,expnext=100", "-", "7,2,5,2"]);
        let mut world = World::new(&kwd, &[OWNER]).unwrap();
        let id = WorldCreatureId(0);
        world.creatures[0].experience = 10;
        world.creatures[0].experience_work_time = Some(0.5);
        world.set_possessed_movement(id, [0.0, 0.0], 0.0, 0.0);
        world.tick_creature_experience(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[0].experience, 10);
        assert_eq!(world.creatures[0].experience_work_time, None);

        world.end_possession(id);
        world.tick_creature_experience(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[0].experience, 8);
    }

    #[test]
    fn hauling_object_counts_as_worker_experience() {
        let kwd = fixture(&["haul-xp", "0", "1:1:1:1:WORK:-:-:0:100:0",
            "worker=1,expnext=100", "-", "7,2,5,0"]);
        let mut world = World::new(&kwd, &[OWNER]).unwrap();
        let creature = &mut world.creatures[0];
        creature.ai_state = Some(AiState::Work);
        creature.haul_work = Some(crate::world::dig_work::HaulWork::FetchObject {
            object: crate::world::WorldObjectId(0),
            storage: None,
            phase: crate::world::dig_work::HaulPhase::Fetch,
        });
        world.tick_creature_experience(&kwd, 1.0);
        world.tick_creature_experience(&kwd, 1.0);
        assert_eq!(world.creatures[0].experience, 7);
    }

    #[test]
    fn experience_matches_java() {
        let mut differences = Vec::new();
        let mut checked = 0;
        for line in include_str!("../../tests/fixtures/experience.trace")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let fields: Vec<&str> = line.split('|').collect();
            let actual = replay(&fields);
            checked += 1;
            if actual != fields[6] {
                differences.push(format!("{} | {actual}", fields[0]));
            }
        }
        assert!(checked > 0, "нет сценариев опыта");
        assert!(
            differences.is_empty(),
            "Experience trace mismatches (Rust transitions)\n{}",
            differences.join("\n")
        );
    }

    /// U34: `CreaturesController.levelUpCreature` публикует
    /// `CREATURE_LEVEL_UP` о существе с его позицией.
    #[test]
    fn level_up_emits_creature_level_up_event() {
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: TICKS_PER_SEC,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 1,
                    player_id: OWNER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some([(1, definition(1, ""))].into()),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 0,
                    pos_y: 0,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER]).expect("world");
        world.take_game_events();

        world.level_up_creature(&kwd, WorldCreatureId(0), 2, 0);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureLevelUp);
        assert_eq!(
            events[0].entity,
            Some(super::super::GameEventEntity::Creature(WorldCreatureId(0)))
        );
        assert_eq!(events[0].tile, Some((0, 0)));
    }

    /// `CreaturesController.levelUpTools`: `tool` на Hero Lair получает
    /// уровень индикатора с нулём опыта; не-tool, tool вне Hero Lair и
    /// мёртвый tool не меняются, повторный вызов с тем же уровнем молчит.
    #[test]
    fn level_up_tools_levels_only_tools_on_hero_lair() {
        const HERO_LAIR: u8 = 35;
        let hero = |x: i32, tool: bool| GoodCreature {
            base: CreatureThing {
                creature_id: 22,
                pos_x: x,
                pos_y: 0,
                level: 1,
                initial_health: 100,
                flags: thing_creature_flag::WILL_FIGHT,
                ..CreatureThing::default()
            },
            flags2: if tool {
                thing_creature_flag2::I_AM_A_TOOL
            } else {
                0
            },
            ..GoodCreature::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: TICKS_PER_SEC,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 4,
                height: 1,
                tiles: [HERO_LAIR, HERO_LAIR, 1, HERO_LAIR]
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: OWNER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (
                        1,
                        Terrain {
                            terrain_id: 1,
                            flags: terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                    (
                        HERO_LAIR,
                        Terrain {
                            terrain_id: HERO_LAIR,
                            flags: terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            creatures: Some([(22, definition(22, ""))].into()),
            things: Some(vec![
                Thing::GoodCreature(hero(0, true)),
                Thing::GoodCreature(hero(1, false)),
                Thing::GoodCreature(hero(2, true)),
                Thing::GoodCreature(hero(3, true)),
            ]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER]).expect("world");
        assert_eq!(world.creatures.len(), 4);
        // Мёртвый tool: в Java у трупа нет компонента Health.
        world.creatures[3].condition = CreatureCondition::Dead;
        world.creatures[3].health = None;
        world.creatures[0].experience = 50;
        world.take_game_events();

        world.level_up_tools(&kwd, 4);

        let levels: Vec<u8> = world.creatures.iter().map(|creature| creature.level).collect();
        assert_eq!(levels, [4, 1, 1, 1]);
        assert_eq!(world.creatures[0].experience, 0);
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureLevelUp);

        // Тот же уровень снова: Java пропускает (`level != level` в фильтре).
        world.level_up_tools(&kwd, 4);
        assert!(world.take_game_events().is_empty());
    }
}
