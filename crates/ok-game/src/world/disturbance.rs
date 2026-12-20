//! `CreatureDisturbanceSystem`: существа, которые стоят без дела в
//! Библиотеке или на Тренировке, злят работающих там (OpenKeeper,
//! GPL-3.0-or-later).
//!
//! Раз в игровую секунду каждое неработающее в комнате существо даёт
//! исследователям или ученикам в трёх тайлах от себя гнев без работы. Если
//! прочий гнев работающего больше десятой части порога недовольства, он
//! поворачивается к ближайшему помехе и отчитывает его (`TELLING_OFF`), пока
//! идёт анимация `MELEE_ATTACK`; каждый такт отчитывания даёт ему гнев без
//! работы (DKII.EXE 0x4E8660, 0x4E88A0, 0x4762D0, 0x4859E0, 0x478F00).

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::KwdFile;

use super::mood::{CreatureMood, REASON_OTHER};
use super::research_work::AiState;
use super::{CreatureCondition, World, WorldCreatureId};
use crate::movement::PlanePoint;
use crate::navigation::JavaRandom;

/// `CreatureDisturbanceSystem.LIBRARY_ROOM_ID`.
const LIBRARY_ROOM_ID: u8 = 6;
/// `CreatureDisturbanceSystem.TRAINING_ROOM_ID`.
const TRAINING_ROOM_ID: u8 = 7;
/// `CreatureDisturbanceSystem.DISTURBANCE_TILES`.
const DISTURBANCE_TILES: i32 = 3;
/// `CreatureDisturbanceSystem.TELL_OFF_ANGER_PERCENTAGE`.
const TELL_OFF_ANGER_PERCENTAGE: i32 = 10;

impl World {
    /// `CreatureDisturbanceSystem.processTick`.
    pub(super) fn tick_disturbance(&mut self, kwd: &KwdFile, time: f64, tpf: f32, rng: &mut JavaRandom) {
        // Отчитывающий получает гнев без работы каждый такт
        for index in 0..self.creatures.len() {
            if self.creatures[index].ai_state == Some(AiState::TellingOff) {
                let Some(def) = creature_def(kwd, &self.creatures[index].creature_id) else {
                    continue;
                };
                self.add_no_work_anger(def, WorldCreatureId(index));
            }
        }

        // Остальное — раз в игровую секунду. Как в Java:
        // Math.floor(gameTime) == Math.floor(gameTime - tpf).
        if time.floor() == (time - f64::from(tpf)).floor() {
            return;
        }

        // Существа в каждой Библиотеке и Тренировке, которые там не работают
        let mut in_the_way: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for index in 0..self.creatures.len() {
            let Some(room) = self.disturbance_room(index) else {
                continue;
            };
            let creature = &self.creatures[index];
            if !self.is_working_in(index, room)
                && creature.condition != CreatureCondition::Dead
                && creature.ai_state != Some(AiState::TellingOff)
            {
                in_the_way.entry(room).or_default().push(index);
            }
        }

        for index in 0..self.creatures.len() {
            let Some(room) = self.disturbance_room(index) else {
                continue;
            };
            let Some(others) = in_the_way.get(&room) else {
                continue;
            };
            let creature = &self.creatures[index];
            if !self.is_working_in(index, room)
                || creature.worker
                || !self.task_started_in(index, room)
                || creature.ai_state != Some(AiState::Work)
            {
                continue;
            }

            let position = creature.pose.position;
            let mut near = 0;
            let mut nearest: Option<PlanePoint> = None;
            let mut nearest_distance = 0.0;
            for &other in others {
                let other_position = self.creatures[other].pose.position;
                let dx = other_position[0] - position[0];
                let dz = other_position[1] - position[1];
                let distance = dx * dx + dz * dz;
                if distance < (DISTURBANCE_TILES * DISTURBANCE_TILES) as f32 {
                    near += 1;
                }
                // Ближайший выбирается строгим сравнением: при равной
                // дистанции остаётся первый в порядке существ.
                if nearest.is_none() || distance < nearest_distance {
                    nearest = Some(other_position);
                    nearest_distance = distance;
                }
            }
            let Some(nearest) = nearest else {
                continue;
            };
            let Some(mood) = creature.mood else {
                continue;
            };
            let Some(def) = creature_def(kwd, &creature.creature_id) else {
                continue;
            };
            if near == 0 {
                continue;
            }

            let threshold = CreatureMood::runtime_threshold(i32::from(def.attributes.unhappy_threshold))
                * TELL_OFF_ANGER_PERCENTAGE
                / 100;
            if mood.get(REASON_OTHER) > threshold {
                let creature = &mut self.creatures[index];
                creature.pose.rotation = f32::atan2(
                    nearest[0] - creature.pose.position[0],
                    nearest[1] - creature.pose.position[1],
                );
                self.change_state(kwd, WorldCreatureId(index), def, AiState::TellingOff, time, rng);
            } else {
                self.add_no_work_anger_times(def, WorldCreatureId(index), near);
            }
        }
    }

    /// `getRoom`: только Библиотека и Тренировка.
    fn disturbance_room(&self, index: usize) -> Option<u32> {
        let creature = &self.creatures[index];
        // A creature in the hand no longer has a position in Java's query.
        if creature.hand_carried || creature.removed {
            return None;
        }
        let tile = crate::movement::position_tile(creature.pose.position)?;
        let room = self.tile(tile.0, tile.1)?.room_id?;
        let room_id = self.rooms.get(room as usize)?.room_id;
        (room_id == LIBRARY_ROOM_ID || room_id == TRAINING_ROOM_ID).then_some(room)
    }

    /// DK II идёт по состоянию: исследование в Библиотеке и тренировка на
    /// Тренировке, включая путь к шкафу или манекену.
    fn is_working_in(&self, index: usize, room: u32) -> bool {
        let room_id = self.rooms[room as usize].room_id;
        let creature = &self.creatures[index];
        if room_id == LIBRARY_ROOM_ID {
            creature.research_work.is_some()
        } else if room_id == TRAINING_ROOM_ID {
            creature.training_task
        } else {
            false
        }
    }

    /// `TaskComponent.taskStarted`.
    fn task_started_in(&self, index: usize, room: u32) -> bool {
        let room_id = self.rooms[room as usize].room_id;
        let creature = &self.creatures[index];
        if room_id == LIBRARY_ROOM_ID {
            creature.research_work.is_some_and(|work| work.elapsed.is_some())
        } else if room_id == TRAINING_ROOM_ID {
            creature.training_started
        } else {
            false
        }
    }
}

fn creature_def<'a>(kwd: &'a KwdFile, creature_id: &i16) -> Option<&'a Creature> {
    kwd.creatures.as_ref()?.get(creature_id)
}

#[cfg(test)]
mod tests {
    use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::creatures::{animation_type, Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::world::mood::{REASON_NO_WORK, REASON_OTHER};
    use crate::world::{AiState, CreatureCondition, CreatureMood, WorldCreature};

    const WIDTH: u16 = 11;
    const HEIGHT: u16 = 8;
    /// Террейн Библиотеки на 1..9,1..6.
    const LIBRARY_TERRAIN: u8 = 15;
    /// Террейн Тренировки на 1..9,1..6.
    const TRAINING_TERRAIN: u8 = 19;

    fn mesh(frames: u32, fps: u32) -> Option<ArtResource> {
        Some(ArtResource {
            name: "disturbance-fixture".into(),
            flags: 0,
            type_raw: 0,
            r#type: Some(ArtResourceType::AnimatingMesh),
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::AnimatingMesh {
                frames,
                fps,
                start_dist: 0,
                end_dist: 0,
            },
        })
    }

    fn fixture(fields: &[&str]) -> KwdFile {
        let room: Option<u8> = (fields[1] != "-").then(|| fields[1].parse().unwrap());
        let values: Vec<i32> = fields[4].split(',').map(|value| value.parse().unwrap()).collect();
        let creature = Creature {
            creature_id: 5,
            attributes: CreatureAttributes {
                width: 0.75,
                hp: 100,
                speed: 2.0,
                anger_no_work: values[0] as i16,
                unhappy_threshold: values[1] as u8,
                ..CreatureAttributes::default()
            },
            animations: [(animation_type::MELEE_ATTACK, mesh(values[2] as u32, values[3] as u32))]
                .into(),
            ..Creature::default()
        };
        let library = Room {
            room_id: 6,
            terrain_id: LIBRARY_TERRAIN,
            flags: room_flag::BUILDABLE,
            ..Room::default()
        };
        let training = Room {
            room_id: 7,
            terrain_id: TRAINING_TERRAIN,
            flags: room_flag::BUILDABLE,
            ..Room::default()
        };
        let in_room = |x: u16, z: u16| match room {
            Some(6) => (1..=9).contains(&x) && (1..=6).contains(&z),
            Some(7) => (1..=9).contains(&x) && (1..=6).contains(&z),
            _ => false,
        };
        let terrain_id = |x: u16, z: u16| {
            if in_room(x, z) {
                if room == Some(7) {
                    TRAINING_TERRAIN
                } else {
                    LIBRARY_TERRAIN
                }
            } else if x == 0 || z == 0 || x == WIDTH - 1 || z == HEIGHT - 1 {
                3
            } else {
                1
            }
        };

        KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|z| {
                        (0..WIDTH).map(move |x| Tile {
                            terrain_id: terrain_id(x, z),
                            player_id: 3,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (3, terrain_flag::SOLID),
                    (
                        LIBRARY_TERRAIN,
                        terrain_flag::ROOM | terrain_flag::OWNABLE,
                    ),
                    (
                        TRAINING_TERRAIN,
                        terrain_flag::ROOM | terrain_flag::OWNABLE,
                    ),
                ]
                .map(|(terrain_id, flags)| {
                    (
                        terrain_id,
                        Terrain {
                            terrain_id,
                            flags,
                            ..Terrain::default()
                        },
                    )
                })
                .into(),
            ),
            rooms: Some(
                [(6, library.clone()), (7, training.clone())]
                    .into_iter()
                    .collect(),
            ),
            rooms_by_terrain_id: Some(
                [(LIBRARY_TERRAIN, library), (TRAINING_TERRAIN, training)]
                    .into_iter()
                    .collect(),
            ),
            creatures: Some([(5, creature)].into()),
            things: Some(
                fields[3]
                    .split(';')
                    .map(|spec| {
                        let parts: Vec<&str> = spec.split(',').collect();
                        let owner: u8 = parts[0].parse().unwrap();
                        let base = CreatureThing {
                            creature_id: 5,
                            pos_x: parts[1].parse().unwrap(),
                            pos_y: parts[2].parse().unwrap(),
                            level: 1,
                            initial_health: 100,
                            ..CreatureThing::default()
                        };
                        if owner == 2 {
                            Thing::NeutralCreature(base)
                        } else {
                            Thing::KeeperCreature(KeeperCreature {
                                player_id: owner,
                                base,
                                ..KeeperCreature::default()
                            })
                        }
                    })
                    .collect(),
            ),
            ..KwdFile::default()
        }
    }

    fn state(value: &str) -> Option<AiState> {
        match value {
            "IDLE" => Some(AiState::Idle),
            "WORK" => Some(AiState::Work),
            "TELLING_OFF" => Some(AiState::TellingOff),
            "ENTERING_DUNGEON" => Some(AiState::EnteringDungeon),
            "DEAD" => None,
            other => panic!("неизвестное состояние {other}"),
        }
    }

    fn state_name(creature: &WorldCreature) -> &'static str {
        if creature.condition == CreatureCondition::Dead {
            return "DEAD";
        }
        match creature.ai_state {
            Some(AiState::Idle) => "IDLE",
            Some(AiState::Work) => "WORK",
            Some(AiState::TellingOff) => "TELLING_OFF",
            Some(AiState::EnteringDungeon) => "ENTERING_DUNGEON",
            other => panic!("неизвестное состояние {other:?}"),
        }
    }

    fn describe(creature: &WorldCreature) -> String {
        let mood = creature.mood.expect("в сценарии есть настроение");
        format!(
            "{},{},{},{:.4}",
            state_name(creature),
            mood.get(REASON_NO_WORK),
            mood.get(REASON_OTHER),
            creature.pose.rotation
        )
    }

    fn replay(fields: &[&str]) -> String {
        let kwd = fixture(fields);
        let mut world = World::new(&kwd, &[3]).unwrap();
        let specs: Vec<&str> = fields[3].split(';').collect();
        assert_eq!(specs.len(), world.creatures.len());
        for (index, spec) in specs.iter().enumerate() {
            let parts: Vec<&str> = spec.split(',').collect();
            let task = parts[3];
            let started = parts[4] == "1";
            let state = state(parts[5]);
            let no_work: i32 = parts[8].parse().unwrap();
            let other: i32 = parts[7].parse().unwrap();
            let creature = &mut world.creatures[index];
            creature.pose.position = [parts[1].parse().unwrap(), parts[2].parse().unwrap()];
            creature.worker = parts[6] == "1";
            creature.mood = Some(CreatureMood {
                counters: [0, 0, 0, no_work, 0, other],
            });
            creature.ai_state = state;
            creature.recorded_state = state;
            creature.state_started_at = parts[9].parse().unwrap();
            if parts[5] == "DEAD" {
                creature.condition = CreatureCondition::Dead;
            }
            match task {
                "RESEARCH" => {
                    creature.research_work =
                        Some(super::super::research_work::test_research_work(started));
                }
                "TRAIN" => {
                    creature.training_task = true;
                    creature.training_started = started;
                }
                "-" | "GO_TO_EAT" => {}
                other => panic!("неизвестная задача {other}"),
            }
        }

        let times: Vec<f64> = fields[2].split(',').map(|value| value.parse().unwrap()).collect();
        let mut trace = Vec::new();
        let mut descriptions: Vec<Option<String>> = vec![None; world.creatures.len()];
        let mut previous_time = 0.0;
        let mut rng = JavaRandom::new(0);
        for (step, &now) in times.iter().enumerate() {
            world.tick_disturbance(&kwd, now, (now - previous_time) as f32, &mut rng);
            // GameLoopManager: CreatureAiSystem после CreatureDisturbanceSystem
            for index in 0..world.creatures.len() {
                if world.creatures[index].ai_state != Some(AiState::TellingOff) {
                    continue;
                }
                let creature_id = world.creatures[index].creature_id;
                let def = kwd.creatures.as_ref().unwrap().get(&creature_id).unwrap();
                world.telling_off_update(&kwd, WorldCreatureId(index), def, now, &mut rng);
            }
            previous_time = now;
            // CreatureController.processTick записывает CreatureAi в конце такта
            for index in 0..world.creatures.len() {
                let creature = &mut world.creatures[index];
                if creature.recorded_state != creature.ai_state {
                    creature.recorded_state = creature.ai_state;
                    creature.state_started_at = now;
                }
                let description = describe(creature);
                if descriptions[index].as_deref() != Some(&description) {
                    trace.push(format!("{} @{index}={description}", step + 1));
                    descriptions[index] = Some(description);
                }
            }
        }
        trace.join(";")
    }

    #[test]
    fn held_creature_does_not_disturb_trainees_at_previous_position() {
        let kwd = fixture(&["held-bystander", "7", "1",
            "3,5,5,TRAIN,1,WORK,0,0,0,0;3,6,5,-,0,IDLE,0,0,0,0", "70,50,300,25"]);
        let mut world = World::new(&kwd, &[3]).unwrap();
        let trainee = &mut world.creatures[0];
        trainee.training_task = true;
        trainee.training_started = true;
        trainee.ai_state = Some(AiState::Work);
        trainee.mood = Some(CreatureMood::default());
        world.creatures[1].hand_carried = true;

        let mut rng = JavaRandom::new(0);
        world.tick_disturbance(&kwd, 1.0, 0.25, &mut rng);
        assert_eq!(world.creatures[0].mood.unwrap().counters[REASON_NO_WORK], 0);

        world.creatures[1].hand_carried = false;
        world.tick_disturbance(&kwd, 2.0, 0.25, &mut rng);
        assert!(world.creatures[0].mood.unwrap().counters[REASON_NO_WORK] > 0);
    }

    #[test]
    fn disturbance_matches_java() {
        let mut differences = Vec::new();
        let mut checked = 0;
        for line in include_str!("../../tests/fixtures/disturbance.trace")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let fields: Vec<&str> = line.split('|').collect();
            let actual = replay(&fields);
            checked += 1;
            if actual != fields[5] {
                differences.push(format!("{} | {actual}", fields[0]));
            }
        }
        assert!(checked > 0, "нет сценариев помех");
        assert!(
            differences.is_empty(),
            "Disturbance trace mismatches (Rust transitions)\n{}",
            differences.join("\n")
        );
    }
}
