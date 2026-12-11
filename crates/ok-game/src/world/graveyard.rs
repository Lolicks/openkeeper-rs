//! Порт `GraveyardSystem` (OpenKeeper, GPL-3.0-or-later).
//!
//! Когда труп истлевает на тайле Кладбища, его `decomposeValue` достаётся
//! этой комнате. Как только накоплено
//! `DECOMPOSE_VALUE_NEEDED_FOR_VAMPIRE`, счётчик обнуляется, и в комнате
//! поднимается вампир — существо с флагом `CAN_BE_RESURECTED` — первого
//! уровня, за владельца Кладбища. Владелец может держать столько вампиров,
//! сколько у всех его Кладбищ тайлов под тела; пока лимит достигнут, вампир
//! не поднимается, а Кладбище продолжает копить.
//!
//! Отличия порта:
//! - `Stored`/`RoomCorpseControl` в Rust нет: телом считается труп
//!   (`CreatureCondition::Dead` с `dead_body_since`), лежащий на тайле
//!   Кладбища. Импы пока не таскают тела в комнату (U7), поэтому «положено
//!   в Кладбище» — это «умерло/лежит на его тайле».
//! - `World::spawn_creature` повторяет `CreaturesController.spawnCreature`
//!   для `SpawnType.PLACE`: вампир поднимается `created_creature_id` первого
//!   уровня за владельцем у склепа (`OBJECT_CRYPT_ID = 75`) или в центре
//!   комнаты; событие `GRAVEYARD_VAMPIRE_RISEN` публикуется только при
//!   успешном спавне.
//! - Склепы (`GraveyardController.constructObjects`) не портированы, поэтому
//!   в мире их нет, а вместимость считается как «окружённые тайлы» минус
//!   `tileCount / TILES_PER_CRYPT`; точная раскладка склепов — TODO.

use std::collections::HashMap;

use ok_assets::kwd::creatures::creature_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::events::{GameEvent, GameEventType};
use super::pay::misc_value;
use super::{CreatureCondition, RoomInstance, World, WorldCreatureId};
use crate::movement::position_tile;

/// `GraveyardController.TILES_PER_CRYPT`.
const TILES_PER_CRYPT: usize = 10;

/// `GraveyardController.OBJECT_CRYPT_ID`, у которого поднимается вампир.
const OBJECT_CRYPT_ID: u8 = 75;

/// Порт `GraveyardSystem.StoredCorpse`: тело, лежащее в Кладбище.
#[derive(Debug, Clone, Copy)]
pub(super) struct StoredCorpse {
    /// Номер инстанса комнаты в `World::rooms`.
    pub(super) room_index: u32,
    /// `CreatureComponent.decomposeValue` тела.
    pub(super) decompose_value: i32,
}

/// Порт `RoomControllerFactory`: комнату зовут «Graveyard».
pub(super) fn is_graveyard_room(kwd: &KwdFile, room: &RoomInstance) -> bool {
    kwd.rooms_by_terrain_id
        .as_ref()
        .and_then(|rooms| rooms.get(&room.terrain_id))
        .is_some_and(|definition| definition.name.eq_ignore_ascii_case("Graveyard"))
}

/// `RoomCorpseControl.getMaxCapacity`: тайлы, окружённые Кладбищем, минус
/// склепы (`getCryptCount`). Склепы в порте не расставляются, поэтому их
/// число — только оценка `tileCount / TILES_PER_CRYPT`.
pub(super) fn corpse_capacity(room: &RoomInstance) -> i32 {
    let accessible = room.inside_coordinates().len() as i32;
    let crypts = (room.coordinates.len() / TILES_PER_CRYPT) as i32;
    accessible.saturating_sub(crypts).max(0)
}

impl World {
    /// Порт `GraveyardSystem.processTick`: собрать тела, увидеть истлевшие и
    /// раздать их `decomposeValue` комнатам.
    ///
    /// Вызывается после `DeathSystem` (`tick_death`), поэтому тело, которому
    /// в этом такте истёк `DEAD_BODY_DIES_AFTER_SECONDS`, уже помечено
    /// `removed`.
    pub(crate) fn tick_graveyard(&mut self, kwd: &KwdFile) {
        let needed = (misc_value(kwd, MiscType::DecomposeValueNeededForVampire) as i32).max(0);
        let current = self.graveyard_corpses(kwd);
        let previous = std::mem::take(&mut self.stored_corpses);
        let mut decomposed: Vec<(u32, i32)> = Vec::new();

        for (&id, stored) in &previous {
            // Тело всё ещё в Кладбище — переносим отметку на этот такт.
            if current.contains_key(&id) {
                continue;
            }
            // Тело вынесли из Кладбища, но оно ещё существует: как в Java,
            // `processRemovedCorpses` пропускает такую сущность, потому что у
            // неё остался `CreatureComponent`. Убираем отметку навсегда.
            let removed = self
                .creatures
                .get(id.0)
                .is_none_or(|creature| creature.removed);
            if !removed {
                continue;
            }
            let room_alive = self.rooms.get(stored.room_index as usize).is_some_and(|room| {
                !room.destroyed && is_graveyard_room(kwd, room)
            });
            if room_alive {
                decomposed.push((stored.room_index, stored.decompose_value));
            }
        }

        self.stored_corpses = current;

        for (room_index, value) in decomposed {
            self.corpse_decomposed(kwd, room_index, value, needed);
        }
    }

    /// Порт `GraveyardSystem.processAddedCorpses`: трупы, лежащие на тайлах
    /// Кладбища. Порядок — по возрастанию `EntityId`.
    fn graveyard_corpses(&self, kwd: &KwdFile) -> HashMap<WorldCreatureId, StoredCorpse> {
        self.creatures
            .iter()
            .enumerate()
            .filter_map(|(index, creature)| {
                if creature.removed
                    || creature.condition != CreatureCondition::Dead
                    || creature.dead_body_since.is_none()
                {
                    return None;
                }
                let tile = position_tile(creature.pose.position)?;
                let room_index = self.tile(tile.0, tile.1)?.room_id?;
                let room = self.rooms.get(room_index as usize)?;
                if !is_graveyard_room(kwd, room) {
                    return None;
                }
                Some((
                    WorldCreatureId(index),
                    StoredCorpse {
                        room_index,
                        decompose_value: creature.decompose_value.max(0),
                    },
                ))
            })
            .collect()
    }

    /// Порт `GraveyardSystem.corpseDecomposed`.
    fn corpse_decomposed(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        decompose_value: i32,
        needed: i32,
    ) {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return;
        };
        let owner_id = room.owner_id;
        let mut value = self
            .graveyard_decompose
            .get(&room_index)
            .copied()
            .unwrap_or(0)
            .saturating_add(decompose_value.max(0));
        // Лимит вампиров: пока он достигнут, комнаты продолжают копить.
        if value >= needed && !self.vampire_limit_reached(kwd, owner_id) {
            value = 0;
            self.raise_vampire(kwd, room_index);
        }
        self.graveyard_decompose.insert(room_index, value);
    }

    /// Порт `GraveyardSystem.isVampireLimitReached`: вампиров у хранителя не
    /// больше, чем тайлов под тела во всех его Кладбищах.
    fn vampire_limit_reached(&self, kwd: &KwdFile, player_id: u8) -> bool {
        let max_vampires: i32 = self
            .rooms
            .iter()
            .filter(|room| {
                room.owner_id == player_id
                    && !room.destroyed
                    && is_graveyard_room(kwd, room)
            })
            .map(corpse_capacity)
            .sum();

        let definitions = kwd.creatures.as_ref();
        let vampires = self
            .creatures
            .iter()
            .filter(|creature| {
                !creature.removed
                    && creature.health.is_some()
                    && creature.owner_id == player_id
            })
            .filter(|creature| {
                definitions
                    .and_then(|defs| defs.get(&creature.creature_id))
                    .is_some_and(|definition| {
                        definition.has_flag(creature_flag::CAN_BE_RESURECTED)
                    })
            })
            .count() as i32;

        vampires >= max_vampires
    }

    /// Порт `GraveyardSystem.raiseVampire`: `spawnCreature(createdCreatureId,
    /// ownerId, 1, location, SpawnType.PLACE)` и событие только при успехе.
    ///
    /// Java берёт случайный склеп (`OBJECT_CRYPT_ID = 75`), иначе центр
    /// комнаты. Склепы в порте не расставляются (`constructObjects` — TODO),
    /// поэтому на практике используется центр; для нескольких склепов
    /// выбирается первый, чтобы не добавлять RNG в `GraveyardSystem`.
    fn raise_vampire(&mut self, kwd: &KwdFile, room_index: u32) {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return;
        };
        let Some(creature_id) = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .map(|definition| definition.created_creature_id)
        else {
            return;
        };
        if creature_id == 0 {
            return;
        }
        let owner_id = room.owner_id;
        let room_id = room.room_id;
        let center = room.center();
        let location = self.crypt_position(room).or_else(|| {
            let (x, y) = center?;
            Some([x as f32, y as f32])
        });
        let Some(location) = location else {
            return;
        };
        let tile = center
            .and_then(|(x, y)| Some((u16::try_from(x).ok()?, u16::try_from(y).ok()?)))
            .or_else(|| room.coordinates.first().copied());

        if self
            .spawn_creature(kwd, creature_id, owner_id, location, 1)
            .is_some()
        {
            self.emit_game_event(
                GameEvent::new(GameEventType::GraveyardVampireRisen)
                    .about_room(room_index, room_id, tile)
                    .to_player(owner_id),
            );
        }
    }

    /// Склеп (`OBJECT_CRYPT_ID`) на тайле этой Кладбища, если он есть.
    fn crypt_position(&self, room: &RoomInstance) -> Option<[f32; 2]> {
        self.objects().find_map(|(_, object)| {
            if object.object_id != OBJECT_CRYPT_ID {
                return None;
            }
            let tile = position_tile([object.position[0], object.position[2]])?;
            room.coordinates
                .contains(&tile)
                .then_some([object.position[0], object.position[2]])
        })
    }

    /// Порт компонента `GraveyardDecompose` для комнаты (0 — не Кладбище).
    pub fn graveyard_decompose(&self, room_index: u32) -> i32 {
        self.graveyard_decompose
            .get(&room_index)
            .copied()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{Room, TileConstruction};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{
        thing_creature_flag, CreatureThing, DeadBody, KeeperCreature, Thing,
    };
    use ok_assets::kwd::variables::MiscVariable;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const GRAVE: u8 = 1;
    const LAND: u8 = 2;
    const CORPSE_CREATURE: i16 = 1;
    const VAMPIRE_CREATURE: i16 = 2;
    const DECOMPOSE_VALUE: u16 = 5;

    fn creature(id: i16, flags: u32, decompose_value: u16) -> Creature {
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
                decompose_value,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        }
    }

    fn terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    /// Карта `width×height`; тайлы из `graveyard` — Кладбище, остальные —
    /// обычная земля. `things` кладутся как есть.
    fn fixture(
        width: u16,
        height: u16,
        graveyard: &[(u16, u16)],
        things: Vec<Thing>,
        needed: f32,
    ) -> (KwdFile, World) {
        let is_grave = |x: u16, y: u16| graveyard.contains(&(x, y));
        let tiles = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| Tile {
                    terrain_id: if is_grave(x, y) { GRAVE } else { LAND },
                    player_id: OWNER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            })
            .collect();
        let terrains = [
            (GRAVE, terrain(GRAVE, terrain_flag::OWNABLE | terrain_flag::ROOM)),
            (LAND, terrain(LAND, terrain_flag::OWNABLE)),
        ]
        .into_iter()
        .collect();
        let rooms = [(
            GRAVE,
            Room {
                room_id: 12,
                name: "Graveyard".into(),
                terrain_id: GRAVE,
                tile_construction: TileConstruction::Normal,
                created_creature_id: VAMPIRE_CREATURE,
                ..Room::default()
            },
        )]
        .into_iter()
        .collect();
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(width),
                height: u32::from(height),
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms_by_terrain_id: Some(rooms),
            creatures: Some(
                [
                    (CORPSE_CREATURE, creature(CORPSE_CREATURE, 0, DECOMPOSE_VALUE)),
                    (
                        VAMPIRE_CREATURE,
                        creature(VAMPIRE_CREATURE, creature_flag::CAN_BE_RESURECTED, 0),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            things: Some(things),
            ..KwdFile::default()
        };
        let variable_id = MiscType::DecomposeValueNeededForVampire.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value: needed,
                ..MiscVariable::default()
            },
        );
        // Для теста порядка: тело не исчезает в первом же `tick_death`.
        let decay_id = MiscType::DeadBodyDiesAfterSeconds.value();
        kwd.vars.variables.insert(
            decay_id,
            MiscVariable {
                variable_id: decay_id,
                value: 1.0,
                ..MiscVariable::default()
            },
        );
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    fn dead_body(x: i32, y: i32) -> Thing {
        Thing::DeadBody(DeadBody {
            pos_x: x,
            pos_y: y,
            pos_z: 0,
            gold_held: 0,
            creature_id: CORPSE_CREATURE,
            player_id: OWNER,
        })
    }

    fn living_vampire(x: i32, y: i32) -> Thing {
        Thing::KeeperCreature(KeeperCreature {
            player_id: OWNER,
            base: CreatureThing {
                creature_id: VAMPIRE_CREATURE,
                pos_x: x,
                pos_y: y,
                level: 1,
                initial_health: 100,
                flags: thing_creature_flag::WILL_FIGHT,
                ..CreatureThing::default()
            },
            ..KeeperCreature::default()
        })
    }

    /// Тело истлело в Кладбище: `decomposeValue` копится, порог обнуляет
    /// счётчик и поднимает вампира (событие владельцу).
    #[test]
    fn corpse_decay_in_graveyard_raises_vampire() {
        let (kwd, mut world) = fixture(6, 6, &(0..6).flat_map(|y| (0..6).map(move |x| (x, y))).collect::<Vec<_>>(), vec![dead_body(2, 2)], 5.0);
        assert_eq!(world.creatures().count(), 1);

        world.tick_graveyard(&kwd);
        world.creatures[0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), 0, "порог съеден вампиром");
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::GraveyardVampireRisen);
        assert_eq!(events[0].player, Some(OWNER));
        assert_eq!(events[0].entity, Some(super::super::GameEventEntity::Room(0)));
        // Java создаёт существо через `spawnCreature(SpawnType.PLACE)`.
        assert_eq!(world.creatures().count(), 1, "вампир поднят");
        let vampire = world
            .creatures()
            .find(|(_, creature)| creature.creature_id == VAMPIRE_CREATURE)
            .map(|(_, creature)| creature)
            .expect("vampire");
        assert_eq!(vampire.owner_id, OWNER);
        assert_eq!(vampire.level, 1);
        assert_eq!(vampire.condition, CreatureCondition::Mobile);
        assert!(vampire.health.is_some(), "PLACE создаёт здоровое существо");
        assert_eq!(vampire.pose.position, [2.0, 2.0], "центр комнаты без склепов");
    }

    /// Неудачный `spawnCreature` (нет вида в каталоге) не публикует событие и
    /// не оставляет вампира; сам API возвращает `None`.
    #[test]
    fn vampire_spawn_failure_emits_no_event() {
        let grave: Vec<(u16, u16)> =
            (0..6).flat_map(|y| (0..6).map(move |x| (x, y))).collect();
        let (mut kwd, mut world) = fixture(6, 6, &grave, vec![dead_body(2, 2)], 5.0);
        kwd.rooms_by_terrain_id
            .as_mut()
            .expect("rooms")
            .get_mut(&GRAVE)
            .expect("graveyard")
            .created_creature_id = 99;
        assert!(
            world
                .spawn_creature(&kwd, 99, OWNER, [1.0, 1.0], 1)
                .is_none(),
            "неизвестный вид не спавнится"
        );

        world.tick_graveyard(&kwd);
        world.creatures[0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), 0, "порог съеден");
        assert_eq!(world.creatures().count(), 0, "вампира нет");
        assert!(world.take_game_events().is_empty());
    }

    /// Успешный внутренний спавн создаёт живое существо нужного уровня в
    /// заданной точке.
    #[test]
    fn spawn_creature_places_living_creature() {
        let (kwd, mut world) = fixture(6, 6, &[(0, 0)], vec![], 5.0);
        let id = world
            .spawn_creature(&kwd, VAMPIRE_CREATURE, OWNER, [4.0, 3.0], 1)
            .expect("vampire spawned");
        let creature = world.creature(id).expect("creature");
        assert_eq!(creature.creature_id, VAMPIRE_CREATURE);
        assert_eq!(creature.owner_id, OWNER);
        assert_eq!(creature.level, 1);
        assert_eq!(creature.condition, CreatureCondition::Mobile);
        assert_eq!(creature.pose.position, [4.0, 3.0]);
        assert_eq!(creature.health.expect("health").maximum, 100);
    }

    /// Порт `GameLoopManager`: `GraveyardSystem` тикает сразу после
    /// `DeathSystem` внутри `tick_level_logic` и видит тело в том же такте.
    #[test]
    fn graveyard_runs_inside_level_logic_after_death() {
        let grave: Vec<(u16, u16)> =
            (0..6).flat_map(|y| (0..6).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(6, 6, &grave, vec![dead_body(2, 2)], 5.0);
        let corpse = world
            .creatures()
            .find(|(_, creature)| creature.condition == CreatureCondition::Dead)
            .map(|(id, _)| id)
            .expect("corpse");
        let mut rng = crate::navigation::JavaRandom::new(0);

        world.tick_level_logic(&kwd, 0.0, 1.0 / 30.0, &mut rng);

        assert!(
            world.stored_corpses.contains_key(&corpse),
            "GraveyardSystem отработала внутри tick_level_logic"
        );
    }

    /// Пока лимит вампиров достигнут, Кладбище копит дальше и событие не
    /// публикует (комната без внутренних тайлов — вместимость 0).
    #[test]
    fn vampire_limit_keeps_gathering() {
        let (kwd, mut world) = fixture(1, 1, &[(0, 0)], vec![dead_body(0, 0)], 5.0);
        world.tick_graveyard(&kwd);
        world.creatures[0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), DECOMPOSE_VALUE as i32);
        assert!(world.take_game_events().is_empty());
    }

    /// Живой вампир занимает место: вместимость 3×3 Кладбища — один тайл,
    /// значит при одном вампире подъёма нет.
    #[test]
    fn living_vampire_counts_toward_limit() {
        let grave: Vec<(u16, u16)> = (0..3).flat_map(|y| (0..3).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(
            3,
            3,
            &grave,
            vec![dead_body(0, 0), living_vampire(1, 0)],
            5.0,
        );
        // Существа загружаются группами: сначала KeeperCreature, затем DeadBody.
        let corpse = world
            .creatures()
            .find(|(_, creature)| creature.condition == CreatureCondition::Dead)
            .map(|(id, _)| id)
            .expect("corpse");
        world.tick_graveyard(&kwd);
        world.creatures[corpse.0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), DECOMPOSE_VALUE as i32);
        assert!(world.take_game_events().is_empty());
    }

    /// Тело вынесли из Кладбища до истлевания — оно не даёт decompose, даже
    /// если позже исчезнет.
    #[test]
    fn corpse_taken_out_of_graveyard_does_not_decompose() {
        let grave: Vec<(u16, u16)> = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(6, 6, &grave, vec![dead_body(1, 1)], 5.0);
        let id = WorldCreatureId(0);

        world.tick_graveyard(&kwd);
        // Вынесли на обычную землю — GraveyardSystem теряет тело из виду.
        world.creatures[id.0].pose.position = [5.0, 5.0];
        world.tick_graveyard(&kwd);
        // И только потом тело исчезло.
        world.creatures[id.0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), 0);
        assert!(world.take_game_events().is_empty());
    }
}
