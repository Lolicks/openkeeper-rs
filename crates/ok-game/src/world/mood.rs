//! Настроение существ: компонент `CreatureMood` и `CreatureMoodSystem`
//! (OpenKeeper, GPL-3.0-or-later).
//!
//! Гнев хранится шестью независимыми счётчиками (общий, без еды, без логова,
//! без работы, без жалованья, прочий), каждый в пределах `0..=MAX_ANGER`.
//! Состояние существа (спокойно, недовольно, в ярости) определяет наибольший
//! счётчик и порог `unhappyThreshold` в процентах от 32767.
//!
//! Гнев растёт каждый такт на `anger*/4` (значения KWD — в секунду, а DKII
//! делит их на 4):
//! - без еды — в `CreatureMoodSystem`, пока существу нужна вся порция кур
//!   (`amountNeeded >= hungerFill`) и у хранителя есть или доступен Инкубатор;
//!   каждая съеденная курица (`sate`) сбрасывает этот гнев;
//! - без логова — там же, пока у существа нет кровати, а у хранителя есть
//!   или доступно Логово; кровать сбрасывает гнев сразу;
//! - без жалованья — в `PayDaySystem.updateAnger` (`pay.rs`), пока существу
//!   должны; когда долга нет, гнев сброшен;
//! - без работы — в `findWork` (`research_work.rs`), когда существо не нашло
//!   любимой работы и не брало её последние 5 секунд; в
//!   `CreatureDisturbanceSystem` (`disturbance.rs`) — от мешающих работать
//!   существ, пока существо отчитывает ближайшего из них (`TELLING_OFF`).
//!
//! Спящий в логове раз в игровую секунду (по `CreatureRecuperating`, от
//! целой секунды, в которую лёг) получает к прочему гневу
//! `MODIFY_ANGER_OF_CREATURE_IN_LAIR_PER_SECOND` без деления на 4.
//!
//! Как в оригинале, `CreatureMoodSystem` обходит только существ с
//! `CreatureSleep` (`timeSleep` > 0): без него нет и гнева за еду и логово.
//! Существо без сознания гневается дальше. Гнева за нужды нет у рабочих и
//! Рогатого жнеца (`isNeedAngerHeld`).
//!
//! `isNeedAngerHeld` перенесён полностью для существующих в Rust
//! состояний: вселение, тюрьма, пытки и добровольная пытка
//! (`CreatureMoodSystem.java:211-221,255-259`); `takePay` — в `world.rs`
//! (`drop_gold_object`). Не перенесены прочие источники гнева: шлепки,
//! Казино, пытки, молитва, Арена.

use ok_assets::kwd::creatures::{creature_flag, Creature};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::lair::LAIR_ROOM_ID;
use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreature, WorldCreatureId, NEUTRAL_PLAYER_ID};

/// `CreatureMoodSystem.HATCHERY_ROOM_ID`.
const HATCHERY_ROOM_ID: u8 = 4;
/// `CreatureMoodSystem.SECONDS_IN_HAND_BEFORE_ANGER`: фиксированные 20 секунд,
/// переменная уровня `TIME_IN_HAND_BEFORE_CREATURES_BECOME_ANGRY_SECONDS` не
/// читается, как в оригинале.
const SECONDS_IN_HAND_BEFORE_ANGER: f64 = 20.0;

/// Причины гнева, индексы счётчиков `CreatureMood`.
pub const REASON_GENERAL: usize = 0;
pub const REASON_NO_FOOD: usize = 1;
pub const REASON_NO_LAIR: usize = 2;
pub const REASON_NO_WORK: usize = 3;
pub const REASON_NO_PAY: usize = 4;
pub const REASON_OTHER: usize = 5;

/// Порт компонента `CreatureMood`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CreatureMood {
    /// Счётчики по причинам `REASON_*`.
    pub counters: [i32; 6],
}

impl CreatureMood {
    pub const MAX_ANGER: i32 = 65533;

    /// `add`: знаковое изменение с ограничением `0..=MAX_ANGER`.
    pub fn add(&mut self, reason: usize, value: i32) {
        let sum = i64::from(self.counters[reason]) + i64::from(value);
        self.counters[reason] = sum.clamp(0, i64::from(Self::MAX_ANGER)) as i32;
    }

    /// `clear`.
    pub fn clear(&mut self, reason: usize) {
        self.counters[reason] = 0;
    }

    pub fn get(&self, reason: usize) -> i32 {
        self.counters[reason]
    }

    /// `getDominantReason`: первая причина с наибольшим гневом.
    pub fn dominant_reason(&self) -> usize {
        let mut result = 0;
        for i in 1..self.counters.len() {
            if self.counters[i] > self.counters[result] {
                result = i;
            }
        }
        result
    }

    /// `getMaximum`.
    pub fn maximum(&self) -> i32 {
        self.counters[self.dominant_reason()]
    }

    /// `getAverage`: среднее шести счётчиков.
    pub fn average(&self) -> i32 {
        self.counters.iter().sum::<i32>() / 6
    }

    /// `getState`: 0 — спокойно, 1 — недоволен, 2 — в ярости. При пороге 0
    /// существо всегда хотя бы недовольно, как в оригинале.
    pub fn state(&self, unhappy_threshold: i32) -> u8 {
        let maximum = self.maximum();
        if maximum < unhappy_threshold {
            0
        } else if maximum <= 32767 {
            1
        } else {
            2
        }
    }

    /// `toRuntimeValue`: скорость гнева из KWD в такт DKII.
    pub fn runtime_value(value: i32) -> i32 {
        value / 4
    }

    /// `toRuntimeThreshold`: порог в процентах в шкалу DKII.
    pub fn runtime_threshold(value: i32) -> i32 {
        value * 32767 / 100
    }
}

impl WorldCreature {
    /// `CreatureMood`; нет у трупов.
    pub fn mood(&self) -> Option<&CreatureMood> {
        self.mood.as_ref()
    }
}

/// `CreatureMoodSystem.isHeldByCallToArms`: существо отвечает на Призыв к
/// оружию (состояние `CALL_TO_ARMS`) или у его хранителя поднято знамя
/// (DKII.EXE 0x4888C0). Такое существо не получает жалованья, не копит гнев
/// нужд и не берёт задачу настроения.
pub(super) fn is_held_by_call_to_arms(world: &World, creature: &WorldCreature) -> bool {
    creature.ai_state == Some(AiState::CallToArms)
        || world
            .banners
            .iter()
            .flatten()
            .any(|banner| banner.owner_id == creature.owner_id && banner.is_up())
}

/// `CreatureMoodSystem.isNeedAngerHeld` (`:211-221`): рабочий, Рогатый
/// жнец, вселённое (`Possessed`), пленник, пытаемое, состояния боя и
/// входа (`FIGHT`/`MELEE_ATTACK`/`BACK_OFF`/`CAST_SPELL`/
/// `ENTERING_DUNGEON` в `CreatureAi`; состояний `IMPRISONED`/`TORTURED`
/// в Rust нет — их несут сами флаги пленника/жертвы) и добровольно пытающее себя
/// существо (`isTorturingItself`, `:255-259`: задача `TORTURE` началась, а
/// цели-существа нет — в Rust `torture_work` с `whip=false` и `started`).
/// Призыв к оружию проверяется отдельно (`is_held_by_call_to_arms`), как в
/// `CreatureMoodSystem.processTick`.
pub(super) fn is_need_anger_held(def: &Creature, creature: &WorldCreature) -> bool {
    def.has_flag(creature_flag::IS_WORKER)
        || def.has_flag(creature_flag::IS_HORNY)
        || creature.possessed_movement.is_some()
        || creature.imprisoned
        || creature.tortured
        || creature.tortured_info.is_some()
        || matches!(creature.recorded_state, Some(AiState::Fight | AiState::MeleeAttack | AiState::BackOff | AiState::CastSpell | AiState::EnteringDungeon))
        || creature
            .torture_work
            .as_ref()
            .is_some_and(|work| !work.whip && work.started)
}

impl World {
    /// `CreatureMoodSystem.processTick`.
    pub(super) fn tick_mood(&mut self, kwd: &KwdFile, time: f64, tpf: f32) {
        let in_lair = misc_value(kwd, MiscType::ModifyAngerOfCreatureInLairPerSecond) as i32;
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            let creature = &self.creatures[index];
            if creature.mood.is_none() || creature.sleep.is_none() {
                continue;
            }
            // Только у хранителей: у героев и нейтральных настроения нет
            if i16::from(creature.owner_id) <= i16::from(NEUTRAL_PLAYER_ID) {
                continue;
            }
            let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id)) else {
                continue;
            };
            self.apply_in_hand_anger(index, def, time, tpf);
            let held = {
                let creature = &self.creatures[index];
                is_need_anger_held(def, creature) || is_held_by_call_to_arms(self, creature)
            };
            if !held {
                self.apply_no_food_anger(kwd, id, def);
            }

            // Назначенная кровать сразу снимает гнев без логова
            if self.has_lair(id) {
                let creature = &mut self.creatures[index];
                if let Some(mood) = creature.mood.as_mut() {
                    mood.clear(REASON_NO_LAIR);
                }
                // applyLairMoodRecovery
                if let Some(recuperating) = creature.recuperating.as_mut() {
                    if time - recuperating.mood_check_time >= 1.0 {
                        recuperating.mood_check_time += 1.0;
                        if in_lair != 0 {
                            if let Some(mood) = creature.mood.as_mut() {
                                mood.add(REASON_OTHER, in_lair);
                            }
                        }
                    }
                }
                continue;
            }

            let owner = self.creatures[index].owner_id;
            if held || def.lair_object_id == 0 || !self.is_room_available_or_owned(kwd, owner, LAIR_ROOM_ID) {
                continue;
            }
            let anger = CreatureMood::runtime_value(i32::from(def.attributes.anger_no_lair));
            if anger != 0 {
                if let Some(mood) = self.creatures[index].mood.as_mut() {
                    mood.add(REASON_NO_LAIR, anger);
                }
            }
        }
    }

    /// `CreatureMoodSystem.applyInHandAnger`: существо, удерживаемое рукой,
    /// раз в игровую секунду после 20 секунд получает к прочему гневу
    /// `angerInHand/4`. Время подъёма (`InHand.startTime`) запоминается при
    /// первом такте в руке; при сбросе запись удаляется.
    fn apply_in_hand_anger(&mut self, index: usize, def: &Creature, time: f64, tpf: f32) {
        if !self.creatures[index].hand_carried {
            self.pay_days.in_hand_since.remove(&index);
            return;
        }
        let since = *self.pay_days.in_hand_since.entry(index).or_insert(time);
        if time - since <= SECONDS_IN_HAND_BEFORE_ANGER {
            return;
        }
        // Только на такте, пересекающем целую игровую секунду.
        if time.floor() == (time - f64::from(tpf)).floor() {
            return;
        }
        let anger = CreatureMood::runtime_value(i32::from(def.attributes.anger_in_hand));
        if anger != 0 {
            if let Some(mood) = self.creatures[index].mood.as_mut() {
                mood.add(REASON_OTHER, anger);
            }
        }
    }

    /// `applyNoFoodAnger`.
    fn apply_no_food_anger(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature) {
        let creature = &self.creatures[id.0];
        let Some(hunger) = creature.hunger else { return };
        if creature.hunger_fill == 0 || hunger.amount_needed < creature.hunger_fill {
            return;
        }
        if !self.is_room_available_or_owned(kwd, creature.owner_id, HATCHERY_ROOM_ID) {
            return;
        }
        let anger = CreatureMood::runtime_value(i32::from(def.attributes.anger_no_food));
        if let Some(mood) = self.creatures[id.0].mood.as_mut() {
            mood.add(REASON_NO_FOOD, anger);
        }
    }

    /// `isRoomAvailableOrOwned`: комната есть в KWD и хранитель может её
    /// строить (она в списке доступных, открыта или нет) или владеет ею.
    pub(super) fn is_room_available_or_owned(&self, kwd: &KwdFile, player: u8, room_id: u8) -> bool {
        let Some(keeper) = self.keeper(player) else { return false };
        if !kwd.rooms.as_ref().is_some_and(|rooms| rooms.contains_key(&room_id)) {
            return false;
        }
        keeper.available_rooms().iter().any(|room| room.id() == i16::from(room_id))
            || self
                .rooms
                .iter()
                .any(|room| room.room_id == room_id && room.owner_id == player && !room.destroyed)
    }

    /// `CreatureController.addNoWorkAnger`.
    pub(super) fn add_no_work_anger(&mut self, def: &Creature, id: WorldCreatureId) {
        self.add_no_work_anger_times(def, id, 1);
    }

    /// `addNoWorkAnger(entity, times)`: гнев без работы за `times` помех.
    pub(super) fn add_no_work_anger_times(&mut self, def: &Creature, id: WorldCreatureId, times: i32) {
        let anger = CreatureMood::runtime_value(i32::from(def.attributes.anger_no_work));
        if let Some(mood) = self.creatures[id.0].mood.as_mut() {
            mood.add(REASON_NO_WORK, times * anger);
        }
    }

    /// `CreaturesController.getAngryCreatureCount`: существа хранителя (не
    /// рабочие, со здоровьем) в ярости; тип 0 — любые. С Java не сверено.
    pub fn angry_creature_count(&self, kwd: &KwdFile, player: u8, creature_id: i16) -> usize {
        self.creatures
            .iter()
            .filter(|c| c.owner_id == player && c.health.is_some() && !c.removed)
            .filter(|c| creature_id == 0 || c.creature_id == creature_id)
            .filter(|c| {
                let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&c.creature_id)) else {
                    return false;
                };
                let threshold = CreatureMood::runtime_threshold(i32::from(def.attributes.unhappy_threshold));
                !def.has_flag(creature_flag::IS_WORKER) && c.mood.is_some_and(|mood| mood.state(threshold) == 2)
            })
            .count()
    }

    /// `CreaturesController.makeCreaturesHappy`: весь гнев существ хранителя
    /// сброшен. С Java не сверено.
    pub fn make_creatures_happy(&mut self, player: u8) {
        for creature in self.creatures.iter_mut().filter(|c| c.owner_id == player) {
            if let Some(mood) = creature.mood.as_mut() {
                *mood = CreatureMood::default();
            }
        }
    }

    /// `CreaturesController.angerEnemyCreatures`: все счётчики чужих существ
    /// на максимум. С Java не сверено.
    pub fn anger_enemy_creatures(&mut self, player: u8) {
        for creature in self.creatures.iter_mut().filter(|c| c.owner_id != player) {
            if let Some(mood) = creature.mood.as_mut() {
                mood.counters = [CreatureMood::MAX_ANGER; 6];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_clamps_and_state_follows_maximum() {
        let mut mood = CreatureMood::default();
        mood.add(REASON_NO_PAY, -5);
        assert_eq!(mood.get(REASON_NO_PAY), 0);
        mood.add(REASON_NO_PAY, i32::MAX);
        assert_eq!(mood.get(REASON_NO_PAY), CreatureMood::MAX_ANGER);
        mood.add(REASON_NO_FOOD, CreatureMood::MAX_ANGER);
        // Первая из равных
        assert_eq!(mood.dominant_reason(), REASON_NO_FOOD);
        assert_eq!(mood.state(CreatureMood::runtime_threshold(50)), 2);
        mood.clear(REASON_NO_FOOD);
        mood.clear(REASON_NO_PAY);
        mood.add(REASON_OTHER, 32767);
        assert_eq!(mood.state(CreatureMood::runtime_threshold(100)), 1);
        assert_eq!(mood.state(32768), 0);
        assert_eq!(mood.average(), 32767 / 6);
        assert_eq!(CreatureMood::runtime_value(-7), -1);
    }

    /// Мир 4×4 с одним существом вида 1 для `is_need_anger_held`.
    fn mood_fixture() -> (KwdFile, World, WorldCreatureId) {
        use ok_assets::kwd::creatures::{CreatureAttributes};
        use ok_assets::kwd::terrain::{terrain_flag, Terrain};
        use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
        use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 4,
                height: 4,
                tiles: (0..4)
                    .flat_map(|_| {
                        (0..4).map(|_| Tile {
                            terrain_id: 1,
                            player_id: 3,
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
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        attributes: CreatureAttributes { hp: 100, ..CreatureAttributes::default() },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: 3,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 1,
                    pos_y: 1,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3]).expect("world");
        (kwd, world, WorldCreatureId(0))
    }

    /// `isNeedAngerHeld`: гнев нужд удерживают вселение, тюрьма, пытки и
    /// добровольная пытка (`whip=false`, задача началась); палач с кнутом
    /// и незачатая задача удержания не дают.
    #[test]
    fn need_anger_held_for_possessed_imprisoned_tortured_and_self_torture() {
        use super::super::{TortureWork, WorldObjectId};

        let (kwd, mut world, id) = mood_fixture();
        let def = kwd.creatures.as_ref().expect("creatures").get(&1).expect("def").clone();
        let held = |world: &World| is_need_anger_held(&def, &world.creatures[id.0]);
        assert!(!held(&world));

        world.creatures[id.0].imprisoned = true;
        assert!(held(&world), "пленник");
        world.creatures[id.0].imprisoned = false;

        world.creatures[id.0].tortured = true;
        assert!(held(&world), "жертва пыток");
        world.creatures[id.0].tortured = false;

        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.5, 2.0));
        assert!(held(&world), "вселённое");
        assert!(world.clear_possessed_movement(id));
        assert!(!held(&world));

        world.creatures[id.0].torture_work = Some(TortureWork {
            room_index: 0,
            device: WorldObjectId(0),
            device_tile: (0, 0),
            position: [0.0, 0.0],
            face: (0, 0),
            whip: false,
            started: true,
        });
        assert!(held(&world), "пытает себя");
        world.creatures[id.0].torture_work.as_mut().expect("work").whip = true;
        assert!(!held(&world), "палач жертву не держит");
        let work = world.creatures[id.0].torture_work.as_mut().expect("work");
        work.whip = false;
        work.started = false;
        assert!(!held(&world), "незачатая задача не держит");
    }
}
