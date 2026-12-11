//! Порт `CreaturesController.spawnHeroParty`
//! (`CreaturesController.java:730-762`), задач `SEND_TO_ACTION_POINT` /
//! `WAIT` (`TaskManager.java:1139-1188`, `CreatureState.java:92-99`).
//!
//! Партия живёт на существах: `hero_party_id` и задача героя — поля
//! `WorldCreature` (см. `creatures.rs`), отдельных записей партии в мире
//! не заводится; `WorldHeroParty.created` только отражает факт спавна.

use ok_assets::kwd::things::{objective, thing_creature_flag, HeroParty};
use ok_assets::kwd::KwdFile;

use super::creatures::good_creature_objective_target;
use super::{CreatureOrder, World, WorldCreatureId};
use crate::keeper::GOOD_PLAYER_ID;
use crate::movement::distance_squared;

/// Прибытие в точку: тот же допуск, что `navigateToAssignedTask` без
/// рабочей позиции (`creatures.rs`: квадрат расстояния < 0.5).
const ARRIVAL_DISTANCE2: f32 = 0.5;

impl World {
    /// Порт `CreaturesController.spawnHeroParty(partyId, NONE, position)`:
    /// спавн партии из вещи KWD в позициях её членов.
    pub(super) fn spawn_hero_party(
        &mut self,
        kwd: &KwdFile,
        party_thing: &HeroParty,
    ) -> Vec<WorldCreatureId> {
        self.spawn_hero_party_at(kwd, party_thing, None)
    }

    /// `spawnHeroParty` с явной позицией спавна (центр action point из
    /// `CREATE_HERO_PARTY`, `TriggerControl.java:279-286` +
    /// `WorldUtils.ActionPointToVector2f`): Java спавнит всех в ней.
    /// Без явной позиции каждый член спавнится в своей позиции из KWD.
    ///
    /// Видимость `pub(crate)`, а не `pub(super)`: `triggers_logic`
    /// подключается в корне крейта (`lib.rs`, `#[path]`), и `pub(super)`-
    /// метод из этого модуля ему недоступен, как и у `spawn_creature`.
    ///
    /// Скорость партии — самого медленного члена (`Mobile.maxSpeed`,
    /// `CreaturesController.java:744-752`); лидер — первый с флагом
    /// `LEADER` (`PartyController.addMemberInstance`).
    pub(crate) fn spawn_hero_party_at(
        &mut self,
        kwd: &KwdFile,
        party_thing: &HeroParty,
        position: Option<[f32; 2]>,
    ) -> Vec<WorldCreatureId> {
        let leader_index = party_thing
            .hero_party_members
            .iter()
            .position(|member| member.base.flags & thing_creature_flag::LEADER != 0);
        let mut spawned = Vec::new();
        for (index, member) in party_thing.hero_party_members.iter().enumerate() {
            let position = position.unwrap_or([member.base.pos_x as f32, member.base.pos_y as f32]);
            let Some(id) = self.spawn_creature(
                kwd,
                member.base.creature_id,
                GOOD_PLAYER_ID as u8,
                position,
                member.base.level,
            ) else {
                continue;
            };
            let creature = &mut self.creatures[id.0];
            creature.hero_party_id = i32::from(party_thing.id);
            creature.hero_objective_kind = member.objective;
            creature.hero_objective_target = good_creature_objective_target(member);
            // `Party(partyController.getId())` в Java: здесь тот же id
            // вещи — отдельной нумерации контроллеров партии в порте нет.
            creature.party_id = Some(u32::from(party_thing.id));
            creature.is_leader = leader_index == Some(index);
            // `spawnCreature(GoodCreature)`: без `WILL_FIGHT` — `Peaceful`.
            creature.peaceful = member.base.flags & thing_creature_flag::WILL_FIGHT == 0;
            spawned.push(id);
        }
        if let Some(slowest) = spawned
            .iter()
            .map(|id| self.creatures[id.0].base_speed)
            .reduce(f32::min)
        {
            for id in &spawned {
                self.creatures[id.0].base_speed = slowest;
            }
        }
        if let Some(party) = self
            .hero_parties
            .iter_mut()
            .find(|party| party.party_id == party_thing.id)
        {
            party.created = true;
        }
        spawned
    }

    /// Минимальный исполнитель задач `SEND_TO_ACTION_POINT` / `WAIT`:
    /// герой идёт в центр action point по `hero_objective_target`, по
    /// прибытии задача становится `WAIT` и навигация снимается.
    /// `WAIT` ничего не делает, пока задачу не сменят извне.
    ///
    /// Отклонение от Java: `SendToActionPoint` после `waitDelay` ставит
    /// целью `nextWaypointId`; здесь путь по точкам и ожидание не
    /// моделируются — прибытие сразу завершает задачу `WAIT`.
    pub(super) fn hero_objective_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let creature = &self.creatures[id.0];
        match creature.hero_objective_kind {
            objective::SEND_TO_ACTION_POINT => {}
            // WAIT и все прочие задачи: ранний выход по виду — для
            // обычных существ с `NONE` метод не работает.
            _ => return,
        }
        let target = creature.hero_objective_target;
        if target == 0 {
            // Как `CreatureState`: дальше идти некуда, стоит на месте.
            return;
        }
        let Some(ap) = self
            .action_points
            .iter()
            .find(|ap| i32::from(ap.id) == target)
        else {
            // `TaskManager`: точки нет — задачи нет (Java пишет ошибку).
            return;
        };
        let center = [
            (ap.start_x + ap.end_x) as f32 / 2.0,
            (ap.start_y + ap.end_y) as f32 / 2.0,
        ];
        if distance_squared(creature.pose.position, center) < ARRIVAL_DISTANCE2 {
            let creature = &mut self.creatures[id.0];
            creature.stop_navigation();
            creature.hero_objective_kind = objective::WAIT;
            return;
        }
        if creature.navigation().is_some() {
            // Уже идёт к точке (или к двери на пути): маршрут не строим заново.
            return;
        }
        let order = self.navigate_creature_to_work(kwd, id, center, None, None, time);
        if order == CreatureOrder::AtWorkPosition {
            let creature = &mut self.creatures[id.0];
            creature.stop_navigation();
            creature.hero_objective_kind = objective::WAIT;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{
        thing_creature_flag, ActionPoint, CreatureThing, GoodCreature, Thing,
    };
    use ok_assets::kwd::triggers::{
        action_type, comparison_type, target_type, Trigger, TriggerAction, TriggerCommon,
        TriggerGeneric,
    };
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
    use std::collections::HashMap;

    use crate::navigation::JavaRandom;
    use crate::triggers_logic::{TriggerEvent, TriggerSystem};
    use crate::world::CreatureCondition;

    const WIDTH: u16 = 10;
    const HEIGHT: u16 = 6;
    const PARTY_ID: u8 = 3;
    const PARTY_TRIGGER_ID: u16 = 8;
    const ACTION_POINT_ID: u8 = 7;
    /// Центр единственного тайла action point (6, 2) фикстуры.
    const AP_CENTER: [f32; 2] = [6.0, 2.0];

    fn member(
        creature_id: i16,
        x: i32,
        y: i32,
        flags: u8,
        kind: u8,
        ap_target: i32,
        player_target: u8,
    ) -> GoodCreature {
        GoodCreature {
            base: CreatureThing {
                creature_id,
                pos_x: x,
                pos_y: y,
                level: 1,
                initial_health: 100,
                flags,
                ..CreatureThing::default()
            },
            objective_target_action_point_id: ap_target,
            objective_target_player_id: player_target,
            objective: kind,
            ..GoodCreature::default()
        }
    }

    fn creature_def(id: i16, speed: f32) -> Creature {
        Creature {
            creature_id: id,
            attributes: CreatureAttributes {
                width: 0.75,
                hp: 100,
                speed,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        }
    }

    fn fixture() -> (KwdFile, World) {
        let party = HeroParty {
            trigger_id: PARTY_TRIGGER_ID,
            id: PARTY_ID,
            hero_party_members: vec![
                // Быстрый лидер: задача — точка действия.
                member(
                    1,
                    1,
                    1,
                    thing_creature_flag::WILL_FIGHT | thing_creature_flag::LEADER,
                    objective::SEND_TO_ACTION_POINT,
                    i32::from(ACTION_POINT_ID),
                    0,
                ),
                // Медленный ведомый: задача — игрок 4.
                member(
                    2,
                    2,
                    1,
                    thing_creature_flag::WILL_FIGHT | thing_creature_flag::FOLLOWER,
                    objective::KILL_PLAYER,
                    0,
                    4,
                ),
            ],
            ..HeroParty::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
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
                [(1, creature_def(1, 2.0)), (2, creature_def(2, 0.6))]
                    .into_iter()
                    .collect(),
            ),
            things: Some(vec![
                Thing::ActionPoint(ActionPoint {
                    start_x: 6,
                    start_y: 2,
                    end_x: 6,
                    end_y: 2,
                    id: ACTION_POINT_ID,
                    ..ActionPoint::default()
                }),
                Thing::HeroParty(party),
            ]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3]).expect("world");
        (kwd, world)
    }

    fn party_thing(kwd: &KwdFile) -> &HeroParty {
        kwd.things
            .as_ref()
            .expect("things")
            .iter()
            .find_map(|thing| match thing {
                Thing::HeroParty(party) => Some(party),
                _ => None,
            })
            .expect("party thing")
    }

    /// `spawnHeroParty`: члены с позициями вещей, задачами и скоростью
    /// самого медленного; партия отмечена созданной.
    #[test]
    fn spawn_hero_party_sets_speed_objectives_and_created() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));

        assert_eq!(ids.len(), 2);
        let leader = world.creature(ids[0]).expect("leader");
        assert_eq!(leader.owner_id, GOOD_PLAYER_ID as u8);
        assert_eq!(leader.pose.position, [1.0, 1.0]);
        assert_eq!(
            leader.base_speed(),
            0.6,
            "скорость партии — самого медленного"
        );
        assert_eq!(
            (
                leader.hero_party_id(),
                leader.hero_objective_kind(),
                leader.hero_objective_target()
            ),
            (
                i32::from(PARTY_ID),
                objective::SEND_TO_ACTION_POINT,
                i32::from(ACTION_POINT_ID)
            )
        );
        assert_eq!(leader.party_id(), Some(u32::from(PARTY_ID)));
        assert!(leader.is_party_leader());

        let follower = world.creature(ids[1]).expect("follower");
        assert_eq!(follower.pose.position, [2.0, 1.0]);
        assert_eq!(follower.base_speed(), 0.6);
        assert_eq!(
            (
                follower.hero_party_id(),
                follower.hero_objective_kind(),
                follower.hero_objective_target()
            ),
            (i32::from(PARTY_ID), objective::KILL_PLAYER, 4)
        );
        assert!(!follower.is_party_leader());
        assert!(world.hero_parties()[0].created);
    }

    /// `SEND_TO_ACTION_POINT`: герой получает маршрут к точке, а по
    /// прибытии задача переходит в `WAIT` и герой стоит.
    #[test]
    fn send_to_action_point_navigates_then_waits() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];

        world.hero_objective_update(&kwd, id, 0.0);
        let creature = world.creature(id).expect("hero");
        assert_eq!(
            creature.hero_objective_kind(),
            objective::SEND_TO_ACTION_POINT
        );
        assert_eq!(
            creature.navigation().expect("route").target,
            (6, 2),
            "маршрут ведёт к тайлу точки"
        );

        // Прибытие (в игре герой доходит сам; здесь — телепорт в точку).
        world.creatures[id.0].pose.position = AP_CENTER;
        world.hero_objective_update(&kwd, id, 0.1);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());

        // WAIT: стоит, даже если его унесли от точки.
        world.creatures[id.0].pose.position = [1.0, 1.0];
        world.hero_objective_update(&kwd, id, 0.2);
        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
        assert_eq!(creature.pose.position, [1.0, 1.0]);
    }

    /// Подключение в `tick_researcher`: тот же переход срабатывает от
    /// обычного такта существа, а не только от прямого вызова.
    #[test]
    fn tick_researcher_completes_send_to_action_point() {
        let (kwd, mut world) = fixture();
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        let id = ids[0];
        world.creatures[id.0].pose.position = AP_CENTER;

        let mut rng = JavaRandom::new(0);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        let creature = world.creature(id).expect("hero");
        assert_eq!(creature.hero_objective_kind(), objective::WAIT);
        assert!(creature.navigation().is_none());
    }

    fn common(
        id: u16,
        repeat_times: u8,
        id_next: u16,
        id_child: u16,
        data: &[(&str, u32)],
    ) -> TriggerCommon {
        TriggerCommon {
            id,
            id_next,
            id_child,
            repeat_times,
            data: data
                .iter()
                .map(|(key, value)| ((*key).to_owned(), *value))
                .collect::<HashMap<_, _>>(),
        }
    }

    /// `CREATE_HERO_PARTY` (`TriggerControl.java:279-286`): партия
    /// спавнится в центре action point.
    #[test]
    fn create_hero_party_trigger_action_spawns_party_at_action_point() {
        let (mut kwd, mut world) = fixture();
        kwd.triggers = Some(vec![
            Trigger::Generic(TriggerGeneric {
                common: common(1, 1, 0, 2, &[("value", 0)]),
                trigger_type: target_type::LEVEL_TIME,
                comparison: Some(comparison_type::EQUAL_TO),
            }),
            Trigger::Action(TriggerAction {
                common: common(
                    2,
                    255,
                    0,
                    0,
                    &[
                        ("partyId", u32::from(PARTY_ID)),
                        ("type", 0),
                        ("actionPointId", u32::from(ACTION_POINT_ID)),
                    ],
                ),
                action_type: action_type::CREATE_HERO_PARTY,
            }),
        ]);

        let mut system = crate::triggers_logic::TriggerSystem::new();
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }

        let members: Vec<_> = world
            .creatures()
            .filter(|(_, creature)| creature.hero_party_id() == i32::from(PARTY_ID))
            .collect();
        assert_eq!(members.len(), 2);
        assert!(members
            .iter()
            .all(|(_, creature)| creature.pose.position == AP_CENTER));
        assert!(world.hero_parties()[0].created);
    }

    fn party_condition_fixture(target: u32) -> (KwdFile, World, TriggerSystem) {
        let (mut kwd, world) = fixture();
        kwd.triggers = Some(vec![
            Trigger::Generic(TriggerGeneric {
                common: common(PARTY_TRIGGER_ID, 1, 0, 9, &[("value", 1)]),
                trigger_type: target,
                comparison: Some(comparison_type::GREATER_OR_EQUAL_TO),
            }),
            Trigger::Action(TriggerAction {
                common: common(9, 255, 0, 0, &[("textId", 42)]),
                action_type: action_type::DISPLAY_TEXT_STRING,
            }),
        ]);
        (kwd, world, TriggerSystem::new())
    }

    /// `PartyTriggerControl.java:53-64`: условие срабатывает, когда
    /// участник мёртв (`Health` нет), и не раньше.
    #[test]
    fn party_members_killed_condition_fires_when_member_dies() {
        let (kwd, mut world, mut system) =
            party_condition_fixture(target_type::PARTY_MEMBERS_KILLED);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(
            system.take_events().is_empty(),
            "живые участники не считаются"
        );

        world.creatures[ids[0].0].health = None;
        world.creatures[ids[0].0].condition = CreatureCondition::Dead;
        // Два такта: переход к условию, затем действие-ребёнок.
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::DisplayTextString {
                text_id: 42,
                trigger_id: 9,
            }]
        );
    }

    /// `PartyTriggerControl.java:70-81`: условие срабатывает, когда
    /// участник недееспособен (`Unconscious`).
    #[test]
    fn party_members_incapacitated_condition_fires_when_member_down() {
        let (kwd, mut world, mut system) =
            party_condition_fixture(target_type::PARTY_MEMBERS_INCAPACITATED);
        let ids = world.spawn_hero_party(&kwd, party_thing(&kwd));
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert!(system.take_events().is_empty());

        world.creatures[ids[1].0].condition = CreatureCondition::Unconscious;
        for _ in 0..2 {
            system.tick(&kwd, &mut world, 0.0, 1.0);
        }
        assert_eq!(
            system.take_events(),
            vec![TriggerEvent::DisplayTextString {
                text_id: 42,
                trigger_id: 9,
            }]
        );
    }
}
