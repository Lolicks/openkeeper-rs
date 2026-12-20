//! Порт `SacrificeController` и `SacrificeHistory` — OpenKeeper,
//! GPL-3.0-or-later.
//!
//! Существо, брошенное рукой в бассейн Храма, приносится в жертву:
//! Храм помнит последние три жертвы, рецепты уровня проверяются в
//! исходном порядке, совпал рецепт — награда на случайном полу
//! храма (существо среднего уровня, объект, золото или мана),
//! наставник говорит владельцу речь рецепта либо что ничего не
//! вышло. В порту жертва исполняется следующим тактом после сброса
//! (флаг `pending_sacrifice` на существе).

use std::collections::BTreeMap;

use ok_assets::kwd::variables::Sacrifice;
use ok_assets::kwd::KwdFile;

use crate::movement::position_tile;
use crate::navigation::Point;

use super::events::{GameEvent, GameEventType};
use super::{SpawnKind, World, WorldCreatureId};

/// `SacrificeType.CREATURE`.
const SACRIFICE_CREATURE: u8 = 1;
/// `SacrificeRewardType`.
const REWARD_CREATURE: u8 = 1;
const REWARD_OBJECT: u8 = 2;
const REWARD_GOLD: u8 = 3;
const REWARD_MANA: u8 = 4;
/// `SacrificeHistory.MAX_ITEMS`.
const MAX_ITEMS: usize = 3;

impl World {
    /// Исполнение отложенных жертв (сбросы рукой в бассейн Храма).
    pub(super) fn tick_sacrifice(&mut self, kwd: &KwdFile) {
        let victims: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, c)| c.pending_sacrifice && !c.removed)
            .map(|(index, _)| WorldCreatureId(index))
            .collect();
        for id in victims {
            self.sacrifice_one(kwd, id);
        }
    }

    pub(super) fn sacrifice_one(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let creature = &self.creatures[id.0];
        let tile = position_tile(creature.pose.position);
        let room_index = tile
            .and_then(|tile| self.tile(tile.0, tile.1))
            .and_then(|t| t.room_id);
        let Some(room_index) = room_index else {
            self.creatures[id.0].pending_sacrifice = false;
            return;
        };
        let room = &self.rooms[room_index as usize];
        let in_pool = tile.is_some_and(|tile| room.inside_coordinates().contains(&tile));
        if !in_pool {
            self.creatures[id.0].pending_sacrifice = false;
            return;
        }
        let owner = room.owner_id;
        let creature_def_id = self.creatures[id.0].creature_id;
        let level = i32::from(self.creatures[id.0].level).max(1);
        let creature_id = creature_def_id;
        let position = self.creatures[id.0].pose.position;
        self.emit_game_event(
            GameEvent::new(GameEventType::CreatureSacrificed)
                .about_creature(id, creature_id, position),
        );
        self.remove_creature(kwd, id);

        // История храма и проверка рецептов.
        let history = self.sacrifice_histories.entry(room_index).or_default();
        if history.len() == MAX_ITEMS {
            history.remove(0);
        }
        history.push((SACRIFICE_CREATURE, creature_def_id, level));
        let recipes = &kwd.vars.sacrifices;
        let matched = recipes.iter().find_map(|recipe| {
            let items: Vec<(u8, i16)> = [
                (recipe.type1, recipe.id1),
                (recipe.type2, recipe.id2),
                (recipe.type3, recipe.id3),
            ]
            .into_iter()
            .filter(|&(ty, _)| ty != 0)
            .map(|(ty, id)| (ty, i16::from(id)))
            .collect();
            if items.is_empty() || items.len() > history.len() {
                return None;
            }
            let start = history.len() - items.len();
            let mut creatures = 0;
            let mut levels = 0;
            for (i, &(ty, item_id)) in items.iter().enumerate() {
                let offering = history[start + i];
                if offering.0 != ty || offering.1 != item_id {
                    return None;
                }
                if offering.0 == SACRIFICE_CREATURE {
                    creatures += 1;
                    levels += offering.2;
                }
            }
            let level = if creatures > 0 {
                (levels / creatures).max(1)
            } else {
                1
            };
            Some((*recipe, level))
        });
        let mut speech_id: i32 = 1;
        if let Some((recipe, match_level)) = matched {
            if let Some(history) = self.sacrifice_histories.get_mut(&room_index) {
                history.clear();
            }
            self.sacrifice_reward(kwd, room_index, owner, &recipe, match_level);
            speech_id = i32::from(recipe.speech_id);
        }
        if speech_id != 0 {
            let mut event =
                GameEvent::new(GameEventType::SacrificeSpeech).to_player(owner);
            event.subject_id = speech_id;
            self.emit_game_event(event);
        }
    }

    fn sacrifice_reward(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        owner: u8,
        recipe: &Sacrifice,
        match_level: i32,
    ) {
        let room = self.rooms[room_index as usize].clone();
        let pool = room.inside_coordinates();
        let floor: Vec<Point> = room
            .coordinates
            .iter()
            .copied()
            .filter(|tile| !pool.contains(tile))
            .collect();
        let tile = if floor.is_empty() {
            room.coordinates.first().copied()
        } else {
            Some(floor[self.fast_math.next_int(floor.len() as u32) as usize])
        };
        let Some(tile) = tile else { return };
        match recipe.reward_type {
            REWARD_CREATURE => {
                // `SacrificeController.reward`: `SpawnType.PLACE`.
                self.spawn_creature(
                    kwd,
                    recipe.reward_value as i16,
                    owner,
                    [f32::from(tile.0), f32::from(tile.1)],
                    match_level.clamp(1, 255) as u8,
                    SpawnKind::Place,
                );
            }
            REWARD_OBJECT => {
                self.push_object(super::WorldObject {
                    object_id: recipe.reward_value as u8,
                    owner_id: owner,
                    position: [
                        f32::from(tile.0),
                        super::object_position_y(recipe.reward_value as u8),
                        f32::from(tile.1),
                    ],
                    rotation: 0.0,
                    additional_mesh: None,
                    library_item: None,
                    loose_gold: None,
                    loose_gold_max: None,
                    health: super::object_health(kwd, recipe.reward_value as u8),
                    damage: 0,
                    regeneration: super::object_regeneration(kwd, recipe.reward_value as u8),
                    regeneration_time: None,
                    decay: None,
                });
            }
            REWARD_GOLD => {
                self.add_gold(kwd, owner, None, recipe.reward_value);
            }
            REWARD_MANA => {
                self.add_keeper_mana(owner, recipe.reward_value);
            }
            _ => {}
        }
        self.emit_game_event(
            GameEvent::new(GameEventType::SacrificeReward)
                .about_room(room_index, room.room_id, Some(tile)),
        );
    }
}

/// История жертв одного Храма: `(тип, id, уровень)` последних трёх.
pub type SacrificeHistories = BTreeMap<u32, Vec<(u8, i16, i32)>>;

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room, TileConstruction};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::variables::{MiscType, MiscVariable, Sacrifice, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;

    #[allow(clippy::field_reassign_with_default)] // Как в читателях KWD: поля по одному.
    fn fixture() -> (KwdFile, World) {
        let mut vars = Variables::default();
        vars.sacrifices = vec![Sacrifice {
            type1: 1,
            id1: 2,
            type2: 0,
            id2: 0,
            type3: 0,
            id3: 0,
            reward_type: 3,
            speech_id: 7,
            reward_value: 500,
        }];
        vars.variables.insert(
            MiscType::MaxGoldPerTreasuryTile.value(),
            MiscVariable {
                variable_id: MiscType::MaxGoldPerTreasuryTile.value(),
                value: 1000.0,
                unknown1: 0,
                unknown2: 0,
            },
        );
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 10,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..10).map(move |x| Tile {
                            terrain_id: if (1..=5).contains(&x) && (1..=5).contains(&y) {
                                13
                            } else if (8..=9).contains(&x) && (6..=7).contains(&y) {
                                9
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
                    (13, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (9, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| {
                    (
                        id,
                        Terrain { terrain_id: id, flags, ..Terrain::default() },
                    )
                })
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [
                    Room {
                        room_id: 13,
                        terrain_id: 13,
                        name: "Temple".to_string(),
                        flags: room_flag::SPECIAL_TILES,
                        ..Room::default()
                    },
                    Room {
                        room_id: 9,
                        name: "Treasury".to_string(),
                        terrain_id: 9,
                        tile_construction: TileConstruction::Normal,
                        ..Room::default()
                    },
                ]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [2, 3]
                    .into_iter()
                    .map(|id| {
                        (
                            id,
                            Creature {
                                creature_id: id,
                                attributes: CreatureAttributes {
                                    width: 0.75,
                                    hp: 100,
                                    speed: 2.0,
                                    ..CreatureAttributes::default()
                                },
                                ..Creature::default()
                            },
                        )
                    })
                    .collect(),
            ),
            vars,
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    #[test]
    fn hand_offering_removes_victim_before_return_and_does_not_emit_landing() {
        let (kwd, mut world) = fixture();
        let victim = world
            .spawn_creature(&kwd, 2, OWNER, [0.0, 0.0], 3, SpawnKind::Place)
            .expect("spawn");
        world.creatures[victim.0].hand_carried = true;
        world.take_game_events();
        assert!(world.drop_hand_creature_with_catalog(&kwd, victim, (3, 3), [3.0, 3.0], OWNER));
        assert!(world.creatures[victim.0].removed);
        assert_eq!(world.take_hand_creature_by_id(OWNER, victim), None);
        let events = world.take_game_events();
        assert_eq!(events.first().map(|e| e.event_type), Some(GameEventType::Dropped));
        assert!(events.iter().any(|e| e.event_type == GameEventType::CreatureSacrificed));
        assert!(!events.iter().any(|e| e.event_type == GameEventType::CreatureLand));
    }

    #[test]
    fn drop_into_pool_sacrifices_and_rewards_gold() {
        let (kwd, mut world) = fixture();
        let victim = world
            .spawn_creature(&kwd, 2, OWNER, [0.0, 0.0], 3, SpawnKind::Place)
            .expect("spawn");
        world.creatures[victim.0].hand_carried = true;
        let gold_before = world.keeper(OWNER).expect("keeper").gold();
        assert!(world.drop_hand_creature_at_for_player(victim, (3, 3), OWNER));
        assert!(world.creatures[victim.0].pending_sacrifice);
        assert_eq!(world.take_hand_creature_by_id(OWNER, victim), None);
        world.tick_sacrifice(&kwd);
        assert!(world.creatures[victim.0].removed);
        // Рецепт выполнен: +500 золота хранителю, история очищена.
        assert_eq!(world.keeper(OWNER).expect("keeper").gold(), gold_before + 500);
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 13)
            .expect("temple") as u32;
        assert!(world.sacrifice_histories[&room_index].is_empty());
        let events = world.take_game_events();
        assert!(events.iter().any(|e| e.event_type == GameEventType::CreatureSacrificed));
        assert!(events.iter().any(|e| e.event_type == GameEventType::SacrificeReward));
        assert!(events
            .iter()
            .any(|e| e.event_type == GameEventType::SacrificeSpeech && e.subject_id == 7));
        // Неподходящая жертва: речь 1, награды нет.
        let other = world
            .spawn_creature(&kwd, 3, OWNER, [0.0, 0.0], 1, SpawnKind::Place)
            .expect("spawn other");
        world.creatures[other.0].hand_carried = true;
        assert!(world.drop_hand_creature_at_for_player(other, (3, 3), OWNER));
        world.tick_sacrifice(&kwd);
        assert_eq!(world.keeper(OWNER).expect("keeper").gold(), gold_before + 500);
        let events = world.take_game_events();
        assert!(events
            .iter()
            .any(|e| e.event_type == GameEventType::SacrificeSpeech && e.subject_id == 1));
        assert!(!events.iter().any(|e| e.event_type == GameEventType::SacrificeReward));
    }
}
