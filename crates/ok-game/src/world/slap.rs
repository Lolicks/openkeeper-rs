//! Шлепки хранителя: порт `SlapSystem` (OpenKeeper, GPL-3.0-or-later).
//!
//! Шлепок даёт разовый гнев, урон, +10 к эффективности на 100 тактов,
//! ускоряет существо на 50 % на 100 секунд и сокращает долг сна спящего на
//! четверть. Удар по объектам (`Interaction.dieWhenSlapped`) и казино пока
//! не перенесены — в Rust ещё нет соответствующих компонентов.

use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::{
    AiState, CreatureCondition, CreatureMood, GameEvent, GameEventType, World, WorldCreatureId,
    REASON_OTHER,
};

const EFFICIENCY_BONUS: i32 = 10;
/// `SLAP_SPEED_UP_PERCENTAGE`.
pub(super) const SPEED_UP_PERCENTAGE: f32 = 150.0;
/// `SLAP_SPEED_UP_SECONDS`.
const SPEED_UP_SECONDS: f64 = 100.0;
/// `WORK_FASTER_TICKS`.
const WORK_FASTER_TICKS: f64 = 100.0;

/// `SlapRules.canSlapCreature`: пленника шлёпает только держатель, свободное
/// существо — только владелец.
fn can_slap_creature_rule(player_id: u8, owner_id: u8, control_id: u8, imprisoned: bool) -> bool {
    if imprisoned {
        control_id == player_id
    } else {
        owner_id == player_id
    }
}

impl World {
    /// `GameWorldController.canSlapCreature`: цель должна быть
    /// `slappable`, дееспособной (не падать) и управляться игроком по
    /// `SlapRules` (своё или пленник).
    pub fn can_slap_creature(&self, id: WorldCreatureId, player_id: u8) -> bool {
        let Some(creature) = self.creatures.get(id.0) else {
            return false;
        };
        // `isEntityIncapacitated`: нет здоровья, без сознания, падает.
        // Рука (`InHand`) и сон в логове шлёпку не мешают.
        if !creature.is_slappable()
            || creature.removed
            || creature.health.is_none()
            || creature.condition != CreatureCondition::Mobile
            || creature.falling
        {
            return false;
        }
        can_slap_creature_rule(
            player_id,
            creature.owner_id,
            creature.control_id(),
            creature.is_imprisoned(),
        )
    }

    /// Шлепок от имени игрока с проверкой `SlapRules`/дееспособности.
    pub fn slap_creature_by(&mut self, id: WorldCreatureId, player_id: u8) -> bool {
        if !self.can_slap_creature(id, player_id) {
            return false;
        }
        self.apply_slap(id, player_id)
    }

    /// Шлепок из руки хранителя (`KeeperHandState`): рука держит только
    /// существо под своим контролем, поэтому действует от `controlId`.
    pub fn slap_creature(&mut self, id: WorldCreatureId) -> bool {
        let Some(control_id) = self.creatures.get(id.0).map(|creature| creature.control_id()) else {
            return false;
        };
        self.slap_creature_by(id, control_id)
    }

    /// `SlapSystem.handleCreatureSlap` + начисление бонуса эффективности.
    ///
    /// Время шлепка берётся из часов `SlapSystem`; в игре действие приходит
    /// между тактами, поэтому эффекты применяются сразу, как только
    /// `processTick` увидел новый `Slapped`.
    fn apply_slap(&mut self, id: WorldCreatureId, player_id: u8) -> bool {
        let tps = i32::from(self.logic_ticks_per_second()).max(1);
        let work_faster = Self::slap_work_faster_seconds(self.logic_ticks_per_second());
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        let start = self.game_time;
        let previous = creature.slap_started_at;
        // Java `processChangedEntities` не реагирует, если startTime не изменился.
        if previous == Some(start) {
            return true;
        }

        // Бонус к работе не складывается: если он ещё не истёк, новый шлепок
        // только продлевает окно. Если истёк — начисляем заново.
        if creature.slap_work_bonus
            && previous.is_some_and(|previous| start - previous >= work_faster)
        {
            creature.efficiency -= EFFICIENCY_BONUS;
            creature.slap_work_bonus = false;
        }
        if !creature.slap_work_bonus {
            creature.efficiency += EFFICIENCY_BONUS;
            creature.slap_work_bonus = true;
        }
        creature.slap_started_at = Some(start);

        let creature_id = creature.creature_id;
        let owner_id = creature.owner_id;
        let damage = creature.slap_damage;
        let anger = creature.anger_slap;
        let time_sleep = creature.time_sleep;

        if self.players.contains(&owner_id) {
            self.player_stats_mut(owner_id)
                .creature_slapped_id(creature_id);
        }

        // `CreatureController.processTick`: новый `Slapped` будит
        // `interruptWork` — рабочий в `WORK` бросает дело и уходит в `IDLE`.
        let in_work = {
            let creature = &self.creatures[id.0];
            creature.worker
                && (creature.ai_state == Some(AiState::Work)
                    || creature.dig_work.is_some()
                    || self.gold_work.contains_key(&id))
        };
        if in_work {
            let creature = &mut self.creatures[id.0];
            // WORK.exit: снять задачу; IDLE.enter: перезапросить работу.
            creature.exit_state();
            creature.clear_tasks();
            creature.dig_work = None;
            creature.ai_state = Some(AiState::Idle);
            creature.worker_lost_task = true;
            self.gold_work.remove(&id);
        }

        let creature = &mut self.creatures[id.0];
        if damage != 0 {
            creature.add_damage(damage);
        }
        if anger != 0 {
            if let Some(mood) = creature.mood.as_mut() {
                mood.add(REASON_OTHER, anger);
            }
        }
        if creature.ai_state == Some(AiState::Sleeping) {
            if let Some(sleep) = creature.sleep.as_mut() {
                if sleep.sleep_need != 0 {
                    // Java: toRuntimeSleepNeed(authoredTimeSleep, tps) / 4.
                    let reduction = (i64::from(time_sleep) * i64::from(tps) / 4) as i32;
                    sleep.sleep_need = (sleep.sleep_need - reduction).max(0);
                }
            }
        }
        if creature.slap_speed_until.is_none() {
            creature.slap_speed_until = Some(start + SPEED_UP_SECONDS);
        }
        // Крупный победитель Казино: отдельный откат (`slapBigWinner`).
        let is_big_winner = creature.casino_big_winner.is_some();
        drop(creature);
        if is_big_winner {
            self.slap_big_winner(id);
        }

        // `GameWorldController.notifySlap`: шлепок пришёл из руки игрока,
        // поэтому `HAND_SLAP` получает только он, а `SLAPPED` — все (место —
        // позиция существа на момент шлепка).
        let (creature_id, position) = {
            let creature = &self.creatures[id.0];
            (creature.creature_id, creature.pose.position)
        };
        self.emit_game_event(GameEvent::new(GameEventType::HandSlap).to_player(player_id));
        self.emit_game_event(
            GameEvent::new(GameEventType::Slapped).about_creature(id, creature_id, position),
        );

        true
    }

    /// `SlapSystem.processTick` после `super.processTick`.
    pub(super) fn tick_slap(&mut self, kwd: &KwdFile, tpf: f32) {
        let elapsed = self.game_time;
        let before = elapsed - f64::from(tpf);
        let work_faster = Self::slap_work_faster_seconds(self.logic_ticks_per_second());
        // Java приводит значение настройки к int до сравнения с double.
        let max_slap_duration = f64::from(misc_value(
            kwd,
            MiscType::IncreasedWorkRateDurationFromSlappingSeconds,
        ) as i32);

        for creature in &mut self.creatures {
            let Some(start) = creature.slap_started_at else {
                continue;
            };
            let slapped = elapsed - start;

            // Бонус заканчивается ровно на своём такте, до нового шлепка.
            if creature.slap_work_bonus && slapped >= work_faster && before - start < work_faster {
                creature.efficiency -= EFFICIENCY_BONUS;
                creature.slap_work_bonus = false;
            }

            // `Slapped` снимается; если бонус ещё не истёк, он снимается вместе
            // с компонентом (`processDeletedEntities`).
            if slapped >= max_slap_duration {
                if creature.slap_work_bonus && slapped < work_faster {
                    creature.efficiency -= EFFICIENCY_BONUS;
                    creature.slap_work_bonus = false;
                }
                creature.slap_started_at = None;
            }
        }

        // `processSpeedChanges`.
        for creature in &mut self.creatures {
            if creature.slap_speed_until.is_some_and(|end| elapsed >= end) {
                creature.slap_speed_until = None;
            }
        }

        // `TurncoatSystem` идёт сразу после `SlapSystem` и до `HealthSystem`.
        self.tick_turncoat();
    }

    fn slap_work_faster_seconds(ticks_per_second: u16) -> f64 {
        WORK_FASTER_TICKS / f64::from(ticks_per_second.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::creatures::{creature_flag, Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::terrain_flag;
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::MiscVariable;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const PLAYER: u8 = 3;
    const TICKS_PER_SEC: u16 = 30;

    fn world() -> (KwdFile, World) {
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: TICKS_PER_SEC,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles: (0..9)
                    .map(|_| Tile {
                        terrain_id: 1,
                        player_id: PLAYER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    ok_assets::kwd::terrain::Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Default::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        attributes: CreatureAttributes {
                            hp: 100,
                            speed: 2.0,
                            slap_damage: 7,
                            anger_slap: 5,
                            time_sleep: 8,
                            ..CreatureAttributes::default()
                        },
                        flags: creature_flag::CAN_BE_SLAPPED,
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                base: CreatureThing {
                    pos_x: 1,
                    pos_y: 1,
                    creature_id: 1,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                player_id: PLAYER,
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        kwd.vars.variables.insert(
            MiscType::IncreasedWorkRateDurationFromSlappingSeconds.value(),
            MiscVariable {
                variable_id: MiscType::IncreasedWorkRateDurationFromSlappingSeconds.value(),
                value: 10.0,
                unknown1: 0,
                unknown2: 0,
            },
        );
        let world = World::new(&kwd, &[PLAYER]).expect("world");
        (kwd, world)
    }

    /// U34: `SlapSystem`/`GameWorldController.notifySlap` публикует
    /// `HAND_SLAP` только шлёпнувшему и `SLAPPED` всем.
    #[test]
    fn slap_emits_hand_slap_and_slapped_events() {
        let (_kwd, mut world) = world();
        world.take_game_events();
        let id = WorldCreatureId(0);

        assert!(world.slap_creature(id));

        let events = world.take_game_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event_type, GameEventType::HandSlap);
        assert_eq!(events[0].player, Some(PLAYER));
        assert_eq!(events[1].event_type, GameEventType::Slapped);
        assert_eq!(events[1].player, None);
        assert_eq!(events[1].subject_kind, Some(super::super::ThingFlag::Creature));
        assert_eq!(
            events[1].entity,
            Some(super::super::GameEventEntity::Creature(id))
        );
    }

    #[test]
    fn slap_applies_all_effects_and_expires() {
        let (kwd, mut world) = world();
        let id = WorldCreatureId(0);
        {
            let creature = &mut world.creatures[id.0];
            assert_eq!(creature.efficiency, 80);
            creature.mood = Some(CreatureMood::default());
            creature.mood.as_mut().unwrap().add(REASON_OTHER, 20);
            creature.sleep = Some(crate::world::CreatureSleep {
                sleep_need: 240,
                ..crate::world::CreatureSleep::new(0.0)
            });
            creature.ai_state = Some(AiState::Sleeping);
            creature.navigation = None;
        }

        assert!(world.slap_creature(id));
        world.advance_logic_time(1.0 / f32::from(TICKS_PER_SEC));
        world.tick_slap(&kwd, 1.0 / f32::from(TICKS_PER_SEC));
        let creature = &world.creatures[id.0];
        assert_eq!(creature.efficiency, 90);
        assert_eq!(creature.damage, Some(7));
        assert_eq!(creature.mood.unwrap().get(REASON_OTHER), 25);
        assert_eq!(creature.sleep.unwrap().sleep_need, 180); // 240 - 8*30/4
        assert_eq!(creature.slap_speed_until(), Some(100.0));
        assert_eq!(creature.effective_speed(), 3.0);
        assert_eq!(world.slap_count(PLAYER, 1), 1);

        // Бонус к работе длится `WORK_FASTER_TICKS` тактов (100/30 с): после
        // 99 тактов ещё действует, на 100-м заканчивается.
        let tick = |world: &mut World| {
            world.advance_logic_time(1.0 / f32::from(TICKS_PER_SEC));
            world.tick_slap(&kwd, 1.0 / f32::from(TICKS_PER_SEC));
        };
        for _ in 0..98 {
            tick(&mut world);
        }
        assert_eq!(world.creatures[id.0].efficiency, 90);
        tick(&mut world);
        assert_eq!(world.creatures[id.0].efficiency, 80);

        // Ускорение живёт 100 секунд, затем возвращается базовая скорость.
        assert_eq!(world.creatures[id.0].effective_speed(), 3.0);
        for _ in 0..(100 * u32::from(TICKS_PER_SEC) - 100) {
            tick(&mut world);
        }
        assert_eq!(world.creatures[id.0].effective_speed(), 2.0);
    }

    #[test]
    fn second_slap_does_not_stack_speed_or_bonus() {
        let (kwd, mut world) = world();
        let id = WorldCreatureId(0);
        world.creatures[id.0].mood = Some(CreatureMood::default());
        world.creatures[id.0].sleep = None;

        world.slap_creature(id);
        // Второй вызов в том же такте Java не видит: startTime не изменился.
        world.slap_creature(id);
        assert_eq!(world.slap_count(PLAYER, 1), 1);
        assert_eq!(world.creatures[id.0].damage, Some(7));
        world.advance_logic_time(1.0 / f32::from(TICKS_PER_SEC));
        world.tick_slap(&kwd, 1.0 / f32::from(TICKS_PER_SEC));
        world.slap_creature(id);
        let creature = &world.creatures[id.0];
        assert_eq!(world.slap_count(PLAYER, 1), 2);
        assert_eq!(creature.efficiency, 90);
        assert_eq!(creature.slap_speed_until(), Some(100.0));
        assert_eq!(creature.effective_speed(), 3.0);
    }

    #[test]
    fn work_bonus_can_restart_after_it_expires() {
        let (kwd, mut world) = world();
        let id = WorldCreatureId(0);
        world.creatures[id.0].sleep = None;
        world.slap_creature(id);
        for _ in 0..100 {
            world.advance_logic_time(1.0 / f32::from(TICKS_PER_SEC));
            world.tick_slap(&kwd, 1.0 / f32::from(TICKS_PER_SEC));
        }
        assert_eq!(world.creatures[id.0].efficiency, 80);
        world.slap_creature(id);
        assert_eq!(world.creatures[id.0].efficiency, 90);
        assert!(world.creatures[id.0].slap_work_bonus());
    }

    #[test]
    fn slap_removes_tag_after_configured_duration() {
        let (kwd, mut world) = world();
        let id = WorldCreatureId(0);
        world.creatures[id.0].sleep = None;
        world.slap_creature(id);
        for _ in 0..(10 * u32::from(TICKS_PER_SEC)) {
            world.advance_logic_time(1.0 / f32::from(TICKS_PER_SEC));
            world.tick_slap(&kwd, 1.0 / f32::from(TICKS_PER_SEC));
        }
        assert_eq!(world.creatures[id.0].slap_started_at(), None);
    }

    #[test]
    fn slap_matches_java_trace() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/slap.trace");
        let trace = std::fs::read_to_string(path).expect("slap.trace");
        let mut differences = Vec::new();

        for line in trace.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('|').collect();
            assert_eq!(fields.len(), 7, "bad trace line: {line}");

            let (kwd, mut world) = world();
            let id = WorldCreatureId(0);
            let ticks: u32 = fields[1].parse().unwrap();
            let slap_ticks: Vec<u32> = if fields[2] == "-" {
                Vec::new()
            } else {
                fields[2].split(',').map(|v| v.parse().unwrap()).collect()
            };
            let sleeping = fields[5] == "1";

            {
                let creature = &mut world.creatures[id.0];
                creature.mood = if fields[3] == "-" {
                    None
                } else {
                    let mut mood = CreatureMood::default();
                    mood.add(REASON_OTHER, fields[3].parse().unwrap());
                    Some(mood)
                };
                let mut sleep = crate::world::CreatureSleep::new(0.0);
                sleep.sleep_need = fields[4].parse().unwrap();
                creature.sleep = Some(sleep);
                creature.ai_state = Some(if sleeping {
                    AiState::Sleeping
                } else {
                    AiState::Idle
                });
            }

            // Порядок Java: действие игрока (шлепок) из очереди, затем
            // время такта растёт, затем системы, включая `SlapSystem`.
            for tick in 0..ticks {
                if slap_ticks.contains(&tick) {
                    world.slap_creature(id);
                }
                world.advance_logic_time(1.0 / f32::from(TICKS_PER_SEC));
                world.tick_slap(&kwd, 1.0 / f32::from(TICKS_PER_SEC));
            }

            let creature = &world.creatures[id.0];
            let mood = creature.mood.map_or_else(
                || "-".to_string(),
                |mood| mood.get(REASON_OTHER).to_string(),
            );
            let actual = format!(
                "{},{:.1},{},{},{},{},{},{}",
                creature.efficiency,
                creature.effective_speed(),
                creature.sleep.map_or(0, |sleep| sleep.sleep_need),
                mood,
                creature.damage.unwrap_or(0),
                u8::from(creature.slap_started_at().is_some()),
                u8::from(creature.slap_speed_until().is_some()),
                u8::from(world.slap_count(PLAYER, 1) > 0),
            );
            if actual != fields[6] {
                differences.push(format!("{} | {}", fields[0], actual));
            }
        }

        assert_eq!(
            differences,
            Vec::<String>::new(),
            "Slap trace mismatches (Rust)"
        );
    }

    /// C7: `interruptWork` — новый шлепок снимает задачу рабочего и
    /// переводит его из `WORK` в `IDLE`.
    #[test]
    fn slap_interrupts_worker_work() {
        let (_kwd, mut world) = world();
        let id = WorldCreatureId(0);
        {
            let creature = &mut world.creatures[id.0];
            creature.worker = true;
            creature.sleep = None;
            creature.ai_state = Some(AiState::Work);
            creature.research_work =
                Some(crate::world::research_work::test_research_work(true));
        }

        assert!(world.slap_creature(id));

        let creature = &world.creatures[id.0];
        assert_eq!(creature.ai_state(), Some(AiState::Idle));
        assert!(creature.research_work.is_none());
        assert!(creature.dig_work.is_none());
        assert!(creature.worker_lost_task);
    }

    /// U14: чужое существо не шлёпается (`SlapRules`: только владелец).
    #[test]
    fn foreign_creature_cannot_be_slapped() {
        let (_kwd, mut world) = world();
        let id = WorldCreatureId(0);
        let foreign = 4;
        world.creatures[id.0].owner_id = foreign;
        world.creatures[id.0].control_id = foreign;
        world.creatures[id.0].sleep = None;

        assert!(!world.can_slap_creature(id, PLAYER));
        assert!(!world.slap_creature_by(id, PLAYER));

        let creature = &world.creatures[id.0];
        assert!(creature.slap_started_at().is_none());
        assert_eq!(creature.efficiency, 80);
        assert_eq!(creature.damage, None);
        assert_eq!(world.slap_count(PLAYER, 1), 0);
    }

    /// U14: пленника шлёпает только держатель (`controlId`), а не владелец.
    #[test]
    fn prisoner_is_slapped_by_holder_only() {
        let (_kwd, mut world) = world();
        let id = WorldCreatureId(0);
        let owner = 4;
        world.creatures[id.0].owner_id = owner;
        world.creatures[id.0].control_id = PLAYER;
        world.creatures[id.0].imprisoned = true;
        world.creatures[id.0].sleep = None;

        // Владелец больше не шлёпает своего пленника.
        assert!(!world.can_slap_creature(id, owner));
        // Держатель шлёпает.
        assert!(world.can_slap_creature(id, PLAYER));
        assert!(world.slap_creature_by(id, PLAYER));
        assert_eq!(world.creatures[id.0].damage, Some(7));

        // Пленник другого держателя — недоступен.
        world.creatures[id.0].control_id = 5;
        assert!(!world.can_slap_creature(id, PLAYER));
    }

    /// U14: недееспособного (без сознания) и падающего не шлёпают.
    #[test]
    fn incapacitated_creature_cannot_be_slapped() {
        let (_kwd, mut world) = world();
        let id = WorldCreatureId(0);
        world.creatures[id.0].sleep = None;

        world.creatures[id.0].condition = CreatureCondition::Unconscious;
        assert!(!world.can_slap_creature(id, PLAYER));
        assert!(!world.slap_creature_by(id, PLAYER));

        world.creatures[id.0].condition = CreatureCondition::Mobile;
        world.creatures[id.0].falling = true;
        assert!(!world.can_slap_creature(id, PLAYER));
        assert!(!world.slap_creature_by(id, PLAYER));
        assert!(world.creatures[id.0].slap_started_at().is_none());
    }

    /// C16: `TurncoatSystem` снимает заклинание при потере сознания; сторона
    /// возвращается к владельцу.
    #[test]
    fn turncoat_resets_on_unconscious() {
        let (kwd, mut world) = world();
        let id = WorldCreatureId(0);
        assert!(world.turncoat_creature(id, 4, 100.0));
        assert_eq!(world.creature_side_id(id), 4);

        // Нокаут: `HealthSystem` ставит `Unconscious` уже после
        // `TurncoatSystem`, поэтому сброс произойдёт на следующем такте.
        world.creatures[id.0].condition = CreatureCondition::Unconscious;
        world.tick_slap(&kwd, 1.0 / f32::from(TICKS_PER_SEC));

        assert!(world.creatures[id.0].turncoat().is_none());
        assert_eq!(world.creature_side_id(id), PLAYER);
    }
}
