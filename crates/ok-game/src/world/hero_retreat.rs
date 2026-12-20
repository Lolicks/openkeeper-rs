//! Отступление героя в Логово героев (`CreatureController.withdrawToHeroLair`,
//! `CreatureState.HERO_RECUPERATING`, `CreatureController.wanderOnOwnLand`)
//! и выбор соперника в Боевой Яме (`CreatureController.getCombatPitOpponent`,
//! ветка `CombatPitFighter` в `getAttackTarget`) (OpenKeeper, GPL-3.0-or-later).
//!
//! Видимость методов `pub(in crate::world)`, а не `pub(super)`: модуль
//! объявлен в `research_work.rs` через `#[path]` (прецедент `possessed`),
//! поэтому `pub(super)` достигал бы только `research_work`, а точка
//! подключения в `combat.rs` — соседний модуль `world`.
//!
//! Подключение координатором (см. отчёт агента):
//! - `combat.rs::fight_update`: после успешного `get_attack_target` и до
//!   `is_scared` — `if self.withdraw_to_hero_lair(kwd, id, def) { return; }`;
//! - `combat.rs::get_attack_target`: первой веткой, до `Peaceful`, — бойцы
//!   Ямы получают `combat_pit_opponent` вместо обычного выбора цели.

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::things::action_point_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::keeper::GOOD_PLAYER_ID;
use crate::movement::{position_tile, RouteRequest};
use crate::navigation::JavaRandom;
use crate::world::combat::java_distance;
use crate::world::{AiState, CreatureOrder, World, WorldCreatureId, REASON_OTHER};

/// `CreatureController.OWN_LAND_WANDER_DISTANCE`.
const OWN_LAND_WANDER_DISTANCE: i32 = 10;
/// Значение `COMBAT_PIT_MAX_EXPERIENCE_LEVEL` по умолчанию (`Variable.java:471`),
/// когда переменной нет в уровне.
const DEFAULT_COMBAT_PIT_MAX_LEVEL: i32 = 8;
/// Значение `MODIFY_ANGER_OF_COMBAT_PIT_VICTOR` по умолчанию (`Variable.java:418`).
const DEFAULT_COMBAT_PIT_VICTOR_ANGER: i32 = -16400;

/// Переменная уровня или java-значение по умолчанию, когда её нет в KWD.
fn misc_value_or(kwd: &KwdFile, kind: MiscType, default: i32) -> i32 {
    kwd.vars
        .variables
        .get(&kind.value())
        .map_or(default, |variable| variable.value as i32)
}

impl World {
    /// Порт `CreatureController.withdrawToHeroLair` (`:2917-2935`): герой
    /// ниже 1/6 здоровья (целочисленное `maxHealth / 6`, строго меньше)
    /// идёт к первой достижимой точке действия с флагом `HERO_LAIR`.
    ///
    /// Условия отказа в точности как в Java: владелец не `GOOD_PLAYER_ID`,
    /// нет флага `RETURN_TO_HERO_LAIR`, существо бесстрашно или боец Ямы,
    /// здоровья нет или оно не ниже порога. Перебор точек — в порядке
    /// `levelInfo.getActionPoints()` (порядок загрузки в `action_points`):
    /// `createNavigation` в Java возвращает `true` только когда путь не
    /// найден (и ставит `PathRetry`), а при созданной навигации или атаке
    /// двери на первом шаге — `false`, и `withdrawToHeroLair` завершается
    /// успехом. В Rust это `CreatureOrder::Moving`/`AttackDoor`.
    ///
    /// В Java смену состояния делает вызывающий `FIGHT.update`
    /// (`changeState(HERO_RECUPERATING)`); здесь состояние ставится сразу
    /// (`exit` прежнего состояния, `enter` нового в Java пусты для
    /// `FIGHT`/`HERO_RECUPERATING`, кроме выхода из `WORK`), а вызывающий
    /// только выходит из `fight_update`.
    pub(in crate::world) fn withdraw_to_hero_lair(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        _def: &Creature,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if i16::from(creature.owner_id) != GOOD_PLAYER_ID
            || !creature.return_to_hero_lair
            || creature.fearless
            || creature.is_combat_pit_fighter()
        {
            return false;
        }
        let Some(health) = creature.health else {
            return false;
        };
        if health.current >= health.maximum / 6 {
            return false;
        }

        let candidates: Vec<(u8, crate::navigation::Point)> = self
            .action_points
            .iter()
            .filter(|point| point.flags & action_point_flag::HERO_LAIR != 0)
            .filter_map(|point| {
                let x = u16::try_from(point.start_x).ok()?;
                let y = u16::try_from(point.start_y).ok()?;
                Some((point.id, (x, y)))
            })
            .collect();
        for (_point_id, target) in candidates {
            let request = RouteRequest { target, face: None, work_position: None };
            let order = self.navigate_creature(kwd, id, request, self.game_time);
            if matches!(order, CreatureOrder::Moving | CreatureOrder::AttackDoor(_)) {
                let creature = &mut self.creatures[id.0];
                creature.exit_state();
                // В Java задача героя здесь не трогается: только навигация
                // к точке и состояние; после выздоровления (`IDLE` из
                // `HERO_RECUPERATING`) прежняя задача продолжается через
                // `findStuffToDo`.
                creature.ai_state = Some(AiState::HeroRecuperating);
                return true;
            }
        }
        false
    }

    /// Порт `CreatureState.HERO_RECUPERATING.update` (`:1034-1048`): по
    /// пути герой встретит врага через `shouldFleeOrAttack`; остановившись,
    /// при полном здоровье (`isFullHealth`: `health == maxHealth`) уходит
    /// в `IDLE`, иначе бродит по своей земле.
    pub(in crate::world) fn hero_recuperating_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if self.should_flee_or_attack(kwd, id, def, time, rng) {
            return;
        }
        if self.creatures[id.0].navigation().is_none() {
            let full_health = self.creatures[id.0].health.is_some_and(|health| {
                health.current == health.maximum
            });
            if full_health {
                self.change_state(kwd, id, def, AiState::Idle, time, rng);
            } else {
                self.wander_on_own_land(kwd, id, rng);
            }
        }
    }

    /// Порт `CreatureController.wanderOnOwnLand` (`:2938-2958`): первый
    /// найденный от случайного начала обход периметра квадрата в
    /// `OWN_LAND_WANDER_DISTANCE` тайлов вокруг существа — тайл своей
    /// земли, не сплошной. Обход не зациклен: от случайного старта только
    /// до конца периметра, поэтому в этот раз может не найти ничего.
    ///
    /// Отклонение: Java берёт старт из незасеянного `ThreadLocalRandom`,
    /// Rust — из переданного генератора мира (детерминированность);
    /// распределение и порядок обхода те же.
    pub(in crate::world) fn wander_on_own_land(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) {
        let creature = &self.creatures[id.0];
        let Some(tile) = position_tile(creature.pose.position) else {
            return;
        };
        let owner_id = creature.owner_id;
        let side = OWN_LAND_WANDER_DISTANCE * 2;
        let start = i32::try_from(rng.next_int((side * 4) as u32)).unwrap_or(0);
        for i in start..side * 4 {
            let offset = i % side - OWN_LAND_WANDER_DISTANCE;
            let destination = match i / side {
                0 => (i32::from(tile.0) + offset, i32::from(tile.1) - OWN_LAND_WANDER_DISTANCE),
                1 => (i32::from(tile.0) + OWN_LAND_WANDER_DISTANCE, i32::from(tile.1) + offset),
                2 => (i32::from(tile.0) + offset, i32::from(tile.1) + OWN_LAND_WANDER_DISTANCE),
                _ => (i32::from(tile.0) - OWN_LAND_WANDER_DISTANCE, i32::from(tile.1) + offset),
            };
            let (Ok(x), Ok(y)) = (u16::try_from(destination.0), u16::try_from(destination.1))
            else {
                continue;
            };
            let own_land = self
                .tile(x, y)
                .is_some_and(|tile| tile.owner_id == owner_id);
            if own_land && !self.is_solid(kwd, x, y) {
                let request = RouteRequest { target: (x, y), face: None, work_position: None };
                self.navigate_creature(kwd, id, request, self.game_time);
                return;
            }
        }
    }

    /// Порт `CreatureController.getCombatPitOpponent` (`:1126-1165`):
    /// боец Ямы держит уже выбранного годного соперника; иначе побеждённый
    /// соперник (`isIncapacitated`) даёт бонус настроения (один раз —
    /// выбор нового соперника затирает его), затем выбирается ближайший
    /// враг из бойцов той же Ямы, а если его нет — ближайший свой.
    ///
    /// Отклонения от сигнатуры задания, вынужденные Java-семантикой:
    /// метод принимает `&mut self`, потому что оригинал ставит
    /// `AttackTarget` и начисляет гнев. Игроки одной Ямы определяются
    /// по экземпляру комнаты, назначенному при сбросе.
    pub(in crate::world) fn combat_pit_opponent(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
    ) -> Option<WorldCreatureId> {
        if !self.creatures[id.0].is_combat_pit_fighter() {
            return None;
        }
        if let Some(current) = self.creatures[id.0].attack_target {
            if self.is_combat_pit_opponent(kwd, id, current) {
                return Some(current);
            }
        }

        self.combat_pit_victor_mood(kwd, id);

        let mut nearest_enemy: Option<WorldCreatureId> = None;
        let mut nearest_enemy_distance = f32::MAX;
        let mut nearest_other: Option<WorldCreatureId> = None;
        let mut nearest_other_distance = f32::MAX;
        if !self.is_at_top_combat_pit_level(kwd, id) {
            for index in 0..self.creatures.len() {
                let other = WorldCreatureId(index);
                if !self.is_combat_pit_opponent(kwd, id, other) {
                    continue;
                }
                let distance = java_distance(
                    self.creatures[id.0].pose.position,
                    self.creatures[other.0].pose.position,
                );
                if self.is_pit_enemy(kwd, id, other) {
                    if distance < nearest_enemy_distance {
                        nearest_enemy_distance = distance;
                        nearest_enemy = Some(other);
                    }
                } else if distance < nearest_other_distance {
                    nearest_other_distance = distance;
                    nearest_other = Some(other);
                }
            }
        }

        let opponent = nearest_enemy.or(nearest_other);
        self.creatures[id.0].attack_target = opponent;
        self.creatures[id.0].heart_attack_target = None;
        opponent
    }

    /// Бонус настроения победителя Ямы (`CreatureController.java:1132-1138`):
    /// прежняя цель — выбывший боец той же Ямы и существо ещё не убрано,
    /// к прочему гневу прибавляется `MODIFY_ANGER_OF_COMBAT_PIT_VICTOR`.
    /// Возвращает, начислен ли бонус. Вызывается из
    /// `combat_pit_opponent` ровно в java-точке; отдельное подключение
    /// (например, из обработки смерти) вызовет повторное начисление, пока
    /// `attack_target` не заменён, — не делать.
    pub(in crate::world) fn combat_pit_victor_mood(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
    ) -> bool {
        if !self.creatures[id.0].is_combat_pit_fighter() {
            return false;
        }
        let Some(beaten) = self.creatures[id.0].attack_target else {
            return false;
        };
        if !self.creatures[beaten.0].is_combat_pit_fighter()
            || !self.same_combat_pit(id, beaten)
            || !self.creatures[beaten.0].is_incapacitated()
            || self.creatures[id.0].mood.is_none()
        {
            return false;
        }
        let anger = misc_value_or(
            kwd,
            MiscType::ModifyAngerOfCombatPitVictor,
            DEFAULT_COMBAT_PIT_VICTOR_ANGER,
        );
        if let Some(mood) = self.creatures[id.0].mood.as_mut() {
            mood.add(REASON_OTHER, anger);
        }
        true
    }

    fn same_combat_pit(&self, one: WorldCreatureId, other: WorldCreatureId) -> bool {
        self.creatures[one.0].combat_pit_room.is_some_and(|pit| {
            self.creatures[other.0].combat_pit_room == Some(pit)
        })
    }

    /// CombatPitController.remove/captured releases its own fighters, even
    /// if they are no longer standing on one of its tiles.
    pub(in crate::world) fn release_combat_pit_fighters(&mut self, room_index: u32) {
        for creature in &mut self.creatures {
            if creature.combat_pit_room == Some(room_index) {
                creature.combat_pit_room = None;
                creature.control_id = creature.owner_id;
            }
        }
    }

    /// `isAtTopCombatPitLevel`: уровень не ниже предела Ямы — такое
    /// существо в Яме не дерётся и соперником не бывает.
    fn is_at_top_combat_pit_level(&self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let max_level = misc_value_or(
            kwd,
            MiscType::CombatPitMaxExperienceLevel,
            DEFAULT_COMBAT_PIT_MAX_LEVEL,
        );
        i32::from(self.creatures[id.0].level) >= max_level
    }

    /// `isCombatPitOpponent`: не мы сами, боец той же Ямы, дееспособен и
    /// не на верхнем уровне Ямы.
    fn is_combat_pit_opponent(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        other: WorldCreatureId,
    ) -> bool {
        other != id
            && self.same_combat_pit(id, other)
            && !self.creatures[other.0].is_incapacitated()
            && !self.is_at_top_combat_pit_level(kwd, other)
    }

    /// `isEnemy` для существа Ямы: сторона с учётом `Turncoat`, хранитель
    /// и союзы уровня — как `combat::is_enemy_owner` (приватная, поэтому
    /// повторена здесь).
    fn is_pit_enemy(&self, kwd: &KwdFile, id: WorldCreatureId, other: WorldCreatureId) -> bool {
        let ours = self.creature_side_id(id);
        let theirs = self.creature_side_id(other);
        let (one, two) = (i32::from(ours), i32::from(theirs));
        let allied = kwd.vars.player_alliances.iter().any(|alliance| {
            let pair = (alliance.player_id_one, alliance.player_id_two);
            pair == (one, two) || pair == (two, one)
        });
        self.keeper(ours)
            .is_some_and(|keeper| keeper.is_enemy(i16::from(theirs)) && !allied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::creatures::CreatureAttributes;
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{
        action_point_flag, thing_creature_flag, ActionPoint, CreatureThing, GoodCreature,
        KeeperCreature, Thing,
    };
    use ok_assets::kwd::variables::MiscVariable;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const WIDTH: u16 = 24;
    const HEIGHT: u16 = 24;
    const LAIR_ID: u8 = 7;
    const LAIR_TILE: (u16, u16) = (20, 20);

    fn creature_def() -> Creature {
        Creature {
            creature_id: 1,
            attributes: CreatureAttributes {
                width: 0.75,
                height: 0.75,
                hp: 1000,
                speed: 2.0,
                run_speed: 3.0,
                distance_can_see: 10.0,
                distance_can_hear: 10.0,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        }
    }

    fn fixture(things: Vec<Thing>, players: &[u8]) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: GOOD_PLAYER_ID as u8,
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
            creatures: Some([(1, creature_def())].into()),
            things: Some(things),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, players).expect("world");
        (kwd, world)
    }

    fn hero(flags: u8, x: i32, y: i32) -> Thing {
        Thing::GoodCreature(GoodCreature {
            base: CreatureThing {
                creature_id: 1,
                pos_x: x,
                pos_y: y,
                level: 1,
                initial_health: 100,
                flags,
                ..CreatureThing::default()
            },
            ..GoodCreature::default()
        })
    }

    fn hero_lair() -> Thing {
        Thing::ActionPoint(ActionPoint {
            start_x: i32::from(LAIR_TILE.0),
            start_y: i32::from(LAIR_TILE.1),
            end_x: i32::from(LAIR_TILE.0),
            end_y: i32::from(LAIR_TILE.1),
            flags: action_point_flag::HERO_LAIR,
            id: LAIR_ID,
            ..ActionPoint::default()
        })
    }

    fn hero_fixture() -> (KwdFile, World, WorldCreatureId) {
        let (kwd, world) = fixture(
            vec![
                hero(
                    thing_creature_flag::WILL_FIGHT | thing_creature_flag::RETURN_TO_HERO_LAIR,
                    12,
                    12,
                ),
                hero_lair(),
            ],
            &[1, 3],
        );
        (kwd, world, WorldCreatureId(0))
    }

    fn hurt(world: &mut World, id: WorldCreatureId) {
        let health = world.creatures[id.0].health.as_mut().expect("health");
        health.current = health.maximum / 6 - 1;
    }

    #[test]
    fn good_creature_return_flag_is_preserved_on_load() {
        let (_kwd, world, id) = hero_fixture();
        assert!(world.creature(id).expect("hero").return_to_hero_lair());

        let (_kwd, world) = fixture(
            vec![hero(thing_creature_flag::WILL_FIGHT, 12, 12), hero_lair()],
            &[1, 3],
        );
        assert!(!world.creature(WorldCreatureId(0)).expect("hero").return_to_hero_lair());
    }

    #[test]
    fn hero_below_a_sixth_withdraws_to_hero_lair() {
        let (kwd, mut world, id) = hero_fixture();
        let def = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&1))
            .unwrap()
            .clone();
        world.creatures[id.0].ai_state = Some(AiState::Fight);
        // Задача героя отступлением не трогается (в Java — только навигация
        // и состояние; продолжится через `findStuffToDo` после выздоровления).
        world.creatures[id.0].hero_objective_kind = 7;
        world.creatures[id.0].hero_objective_target = 99;
        hurt(&mut world, id);

        assert!(world.withdraw_to_hero_lair(&kwd, id, &def));

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.ai_state(), Some(AiState::HeroRecuperating));
        assert_eq!(creature.hero_objective_kind(), 7);
        assert_eq!(creature.hero_objective_target(), 99);
        assert_eq!(creature.navigation().expect("path").target, LAIR_TILE);
    }

    #[test]
    fn healthy_hero_stays_in_the_fight() {
        let (kwd, mut world, id) = hero_fixture();
        let def = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&1))
            .unwrap()
            .clone();
        world.creatures[id.0].ai_state = Some(AiState::Fight);
        // Ровно порог: `health >= maxHealth / 6` — ещё не отступление.
        let health = world.creatures[id.0].health.as_mut().expect("health");
        health.current = health.maximum / 6;

        assert!(!world.withdraw_to_hero_lair(&kwd, id, &def));
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.ai_state(), Some(AiState::Fight));
        assert!(creature.navigation().is_none());

        // Бесстрашный и боец Ямы раненым тоже не отступают.
        hurt(&mut world, id);
        world.creatures[id.0].fearless = true;
        assert!(!world.withdraw_to_hero_lair(&kwd, id, &def));
        world.creatures[id.0].fearless = false;
        world.creatures[id.0].combat_pit_room = Some(0);
        assert!(!world.withdraw_to_hero_lair(&kwd, id, &def));
    }

    #[test]
    fn recuperating_hero_wanders_own_land_and_returns_at_full_health() {
        let (kwd, mut world, id) = hero_fixture();
        let def = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&1))
            .unwrap()
            .clone();
        world.creatures[id.0].ai_state = Some(AiState::HeroRecuperating);
        hurt(&mut world, id);
        let mut rng = JavaRandom::new(42);

        world.hero_recuperating_update(&kwd, id, &def, 1.0, &mut rng);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.ai_state(), Some(AiState::HeroRecuperating));
        let target = creature.navigation().expect("wander path").target;
        let chebyshev = i32::from(target.0)
            .abs_diff(12)
            .max(i32::from(target.1).abs_diff(12));
        assert_eq!(chebyshev, OWN_LAND_WANDER_DISTANCE as u32);

        // Пока идёт — никуда не сворачивает и цель не меняет.
        world.hero_recuperating_update(&kwd, id, &def, 2.0, &mut rng);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.ai_state(), Some(AiState::HeroRecuperating));
        assert_eq!(creature.navigation().expect("wander path").target, target);

        // Остановился здоровым — обратно в IDLE.
        world.creatures[id.0].stop_navigation();
        let health = world.creatures[id.0].health.as_mut().expect("health");
        health.current = health.maximum;
        world.hero_recuperating_update(&kwd, id, &def, 3.0, &mut rng);
        assert_eq!(world.creature(id).expect("hero").ai_state(), Some(AiState::Idle));
    }

    fn pit_fixture(starts: &[(u8, u16, u16)]) -> (KwdFile, World) {
        let things = starts
            .iter()
            .map(|&(owner, x, y)| {
                Thing::KeeperCreature(KeeperCreature {
                    player_id: owner,
                    base: CreatureThing {
                        creature_id: 1,
                        pos_x: i32::from(x),
                        pos_y: i32::from(y),
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                })
            })
            .collect();
        let (kwd, mut world) = fixture(things, &[1, 3, 4]);
        for creature in &mut world.creatures {
            creature.combat_pit_room = Some(0);
        }
        (kwd, world)
    }

    fn set_misc(kwd: &mut KwdFile, kind: MiscType, value: f32) {
        kwd.vars.variables.insert(
            kind.value(),
            MiscVariable { variable_id: kind.value(), value, ..MiscVariable::default() },
        );
    }

    #[test]
    fn pit_fighters_keep_separate_arena_ids_even_when_they_leave_the_tiles() {
        let (kwd, mut world) = pit_fixture(&[(3, 5, 5), (4, 6, 5), (4, 8, 5)]);
        let us = WorldCreatureId(0);
        let other_pit = WorldCreatureId(1);
        let same_pit = WorldCreatureId(2);
        world.creatures[other_pit.0].combat_pit_room = Some(1);
        assert_eq!(world.combat_pit_opponent(&kwd, us), Some(same_pit));
        world.release_combat_pit_fighters(0);
        assert!(!world.creatures[us.0].is_combat_pit_fighter());
        assert!(world.creatures[other_pit.0].is_combat_pit_fighter());
        assert!(!world.creatures[same_pit.0].is_combat_pit_fighter());
    }

    #[test]
    fn pit_opponent_prefers_nearest_enemy_over_nearer_ally() {
        let (kwd, mut world) = pit_fixture(&[(3, 5, 5), (3, 5, 6), (4, 9, 5)]);
        let us = WorldCreatureId(0);
        let ally = WorldCreatureId(1);
        let enemy = WorldCreatureId(2);

        assert_eq!(world.combat_pit_opponent(&kwd, us), Some(enemy));
        assert_eq!(world.creature(us).expect("us").attack_target(), Some(enemy));

        // Выбранный соперник держится, пока годен.
        assert_eq!(world.combat_pit_opponent(&kwd, us), Some(enemy));
        let _ = ally;
    }

    #[test]
    fn pit_victor_gets_mood_bonus_once_when_picking_next_opponent() {
        let (mut kwd, mut world) = pit_fixture(&[(3, 5, 5), (4, 6, 5), (3, 7, 5)]);
        set_misc(&mut kwd, MiscType::ModifyAngerOfCombatPitVictor, -4000.0);
        set_misc(&mut kwd, MiscType::CombatPitMaxExperienceLevel, 8.0);
        let us = WorldCreatureId(0);
        let beaten = WorldCreatureId(1);
        let next = WorldCreatureId(2);
        world.creatures[us.0].mood.as_mut().expect("mood").counters[REASON_OTHER] = 20000;
        world.creatures[us.0].attack_target = Some(beaten);
        // Побеждённый недееспособен.
        world.creatures[beaten.0].removed = true;

        assert_eq!(world.combat_pit_opponent(&kwd, us), Some(next));
        assert_eq!(
            world.creature(us).expect("us").mood().expect("mood").counters[REASON_OTHER],
            16000
        );

        // Живого соперника бонус повторно не начисляет.
        assert_eq!(world.combat_pit_opponent(&kwd, us), Some(next));
        assert_eq!(
            world.creature(us).expect("us").mood().expect("mood").counters[REASON_OTHER],
            16000
        );
    }

    #[test]
    fn pit_fighter_at_top_level_has_no_opponent() {
        let (mut kwd, mut world) = pit_fixture(&[(3, 5, 5), (4, 6, 5)]);
        set_misc(&mut kwd, MiscType::CombatPitMaxExperienceLevel, 8.0);
        world.creatures[0].level = 8;

        assert_eq!(world.combat_pit_opponent(&kwd, WorldCreatureId(0)), None);
        assert_eq!(world.creature(WorldCreatureId(0)).expect("us").attack_target(), None);
    }
}
