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
//! - Только доставленное тело получает отметку хранения, как в Java.
//! - `World::spawn_creature` повторяет `CreaturesController.spawnCreature`
//!   для `SpawnType.PLACE`: вампир поднимается `created_creature_id` первого
//!   уровня за владельцем у склепа (`OBJECT_CRYPT_ID = 75`) или в центре
//!   комнаты; событие `GRAVEYARD_VAMPIRE_RISEN` публикуется только при
//!   успешном спавне.
//! - Склепы расставляет `construct_one_graveyard_crypts` (порт
//!   `GraveyardController.constructObjects`): `tileCount / TILES_PER_CRYPT`
//!   объектов 75 на случайных тайлах, у каждого из которых все восемь
//!   соседей — тайлы Кладбища и нет склепов-соседей; звонок из
//!   `World::construct_room_objects` добавляет координатор. Вместимость —
//!   окружённые тайлы минус размещённые склепы; до их размещения — оценка
//!   `tileCount / TILES_PER_CRYPT`.

use std::collections::HashSet;

use ok_assets::kwd::creatures::creature_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::events::{GameEvent, GameEventType};
use super::pay::misc_value;
use super::{CreatureCondition, RoomInstance, RoomMatrix, World, WorldCreatureId, WorldObject};
use crate::movement::position_tile;
use crate::navigation::JavaRandom;

/// `GraveyardController.TILES_PER_CRYPT`.
const TILES_PER_CRYPT: usize = 10;

/// `GraveyardController.OBJECT_CRYPT_ID`, у которого поднимается вампир.
pub(super) const OBJECT_CRYPT_ID: u8 = 75;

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

/// `GraveyardController.getCryptCount`: один склеп на каждые 10 тайлов.
fn crypt_count(tile_count: usize) -> usize {
    tile_count / TILES_PER_CRYPT
}

/// Порт `GraveyardController.isCryptTile`: сам тайл и все восемь соседей —
/// тайлы комнаты, и ни один из них не занят уже выбранным склепом.
fn is_crypt_tile(matrix: &RoomMatrix, crypts: &[(i32, i32)], x: i32, y: i32) -> bool {
    for dx in -1..=1 {
        for dy in -1..=1 {
            let neighbour = (x + dx, y + dy);
            if !matrix.at(neighbour.0, neighbour.1) || crypts.contains(&neighbour) {
                return false;
            }
        }
    }
    true
}

/// Порт `GraveyardController.chooseCryptTiles`: кандидатов пересобирают
/// после каждого выбора (порядок — `x` внешний, `y` внутренний, как в
/// `boolean[][] map[x][y]`), пока хватает подходящих тайлов.
fn choose_crypt_tiles(
    matrix: &RoomMatrix,
    count: usize,
    rng: &mut JavaRandom,
) -> Vec<(i32, i32)> {
    let mut crypts = Vec::with_capacity(count);
    for _ in 0..count {
        let mut candidates = Vec::new();
        for x in 0..matrix.width() {
            for y in 0..matrix.height() {
                let (x, y) = (x as i32, y as i32);
                if is_crypt_tile(matrix, &crypts, x, y) {
                    candidates.push((x, y));
                }
            }
        }
        if candidates.is_empty() {
            break;
        }
        let pick = candidates[rng.next_int(candidates.len() as u32) as usize];
        crypts.push(pick);
    }
    crypts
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
        let previous = std::mem::take(&mut self.stored_corpses);
        let mut decomposed = Vec::new();
        for (id, stored) in previous {
            let Some(room) = self.rooms.get(stored.room_index as usize)
                .filter(|room| !room.destroyed && is_graveyard_room(kwd, room))
            else { continue };
            let creature = self.creatures.get(id.0);
            if creature.is_none_or(|creature| creature.removed) {
                decomposed.push((stored.room_index, stored.decompose_value));
                continue;
            }
            let creature = creature.expect("existing creature");
            // Moving a body out of storage or raising it isn't decay.
            if creature.condition == CreatureCondition::Dead
                && creature.dead_body_since.is_some()
                && creature.hauled_by.is_none()
                && position_tile(creature.pose.position).is_some_and(|tile| {
                    self.tile(tile.0, tile.1).and_then(|cell| cell.room_id) == Some(stored.room_index)
                        && self.is_graveyard_spot(room, tile)
                })
            {
                self.stored_corpses.insert(id, stored);
            }
        }
        decomposed.sort_unstable_by_key(|&(room, _)| room);

        for (room_index, value) in decomposed {
            self.corpse_decomposed(kwd, room_index, value, needed);
        }
    }

    /// Тайл занят склепом этой Кладбища (`OBJECT_CRYPT_ID` на тайле
    /// комнаты). Тела на склепах Кладбище не держит.
    pub(super) fn is_crypt_tile(&self, room: &RoomInstance, tile: (u16, u16)) -> bool {
        self.crypt_tiles(room).contains(&tile)
    }

    /// RoomCorpseControl.addItem: only an explicit delivery claims storage.
    pub(super) fn store_graveyard_corpse(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        room_index: u32,
        tile: (u16, u16),
    ) -> bool {
        let Some(room) = self.rooms.get(room_index as usize) else { return false };
        let Some(creature) = self.creatures.get(id.0) else { return false };
        if creature.removed
            || creature.condition != CreatureCondition::Dead
            || creature.dead_body_since.is_none()
            || room.destroyed
            || !is_graveyard_room(kwd, room)
            || self.tile(tile.0, tile.1).and_then(|cell| cell.room_id) != Some(room_index)
            || !self.is_graveyard_spot(room, tile)
            || self.stored_corpses.contains_key(&id)
        {
            return false;
        }
        let mut bodies = 0;
        for (other, stored) in &self.stored_corpses {
            if stored.room_index != room_index {
                continue;
            }
            bodies += 1;
            if self.creatures.get(other.0).and_then(|body| position_tile(body.pose.position)) == Some(tile) {
                return false;
            }
        }
        if bodies >= self.corpse_capacity_for_room(room) {
            return false;
        }
        let decompose_value = creature.decompose_value.max(0);
        let corpse = &mut self.creatures[id.0];
        corpse.pose.position = [f32::from(tile.0), f32::from(tile.1)];
        corpse.hauled_by = None;
        self.stored_corpses.insert(id, StoredCorpse { room_index, decompose_value });
        true
    }

    /// `RoomCorpseControl.addItem`: тело принимается на тайл из
    /// `getCoordinates` (в матрице, не склеп, окружён Кладбищем); свободность
    /// тайла и вместимость проверяет вызывающий.
    fn is_graveyard_spot(&self, room: &RoomInstance, tile: (u16, u16)) -> bool {
        let Some(matrix) = room.matrix() else {
            return false;
        };
        let (mx, my) = (
            i32::from(tile.0) - matrix.start_x,
            i32::from(tile.1) - matrix.start_y,
        );
        matrix.at(mx, my)
            && !self.is_crypt_tile(room, tile)
            && is_crypt_tile(&matrix, &[], mx, my)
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
            .map(|room| self.corpse_capacity_for_room(room))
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

    /// Фактическая вместимость под тела: порт
    /// `AbstractRoomObjectControl.calculateMaxCapacity` для
    /// `RoomCorpseControl` из `GraveyardController.construct` — тайлы,
    /// окружённые Кладбищем, минус тайлы размещённых склепов. Комната без
    /// матрицы вместимости не имеет.
    pub(super) fn corpse_capacity_for_room(&self, room: &RoomInstance) -> i32 {
        let Some(matrix) = room.matrix() else {
            return 0;
        };
        // `RoomCorpseControl.getCoordinates` в GraveyardController:
        // `AbstractRoomObjectControl.getCoordinates` (доступные тайлы
        // комнаты; у обычной комнаты Кладбища доступны все) без тайлов
        // склепов и без тайлов, не окружённых Кладбищем со всех восьми
        // сторон.
        // `cryptTiles` хранит тайлы мира; матрица склепов — те же точки в её
        // координатах.
        let crypts: Vec<(i32, i32)> = self
            .crypt_positions(room)
            .iter()
            .filter_map(|&[x, z]| {
                let tile = position_tile([x, z])?;
                Some((i32::from(tile.0) - matrix.start_x, i32::from(tile.1) - matrix.start_y))
            })
            .collect();
        let mut capacity = 0;
        for x in 0..matrix.width() {
            for y in 0..matrix.height() {
                let (x, y) = (x as i32, y as i32);
                if matrix.at(x, y) && !crypts.contains(&(x, y)) && is_crypt_tile(&matrix, &[], x, y) {
                    capacity += 1;
                }
            }
        }
        capacity
    }

    /// Порт `GraveyardController.constructObjects` для одной комнаты:
    /// `tileCount / TILES_PER_CRYPT` склепов (`OBJECT_CRYPT_ID`) на тайлах
    /// из `chooseCryptTiles`. Идемпотентно: если в комнате уже есть склеп —
    /// выход. В Java выбор идёт незасеянным статическим `Random`; постройка
    /// комнат в порте детерминирована, поэтому локальный генератор сеется
    /// от левого верхнего угла комнаты.
    pub(super) fn construct_one_graveyard_crypts(&mut self, kwd: &KwdFile, room_index: u32) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        if room.destroyed || !is_graveyard_room(kwd, &room) {
            return;
        }
        if !self.crypt_positions(&room).is_empty() {
            return;
        }
        let Some(matrix) = room.matrix() else {
            return;
        };
        let count = crypt_count(room.coordinates.len());
        if count == 0 {
            return;
        }
        let seed = (i64::from(matrix.start_x) << 16) ^ i64::from(matrix.start_y);
        let mut rng = JavaRandom::new(seed);
        let floor_ids: Vec<u8> = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .map_or_else(Vec::new, |def| {
                def.objects[0..3].iter().copied().filter(|&id| id != 0).collect()
            });
        // Склепы становятся мебелью комнаты (`floorFurniture.add`), поэтому
        // тела и другие хранилища их тайлы видят занятыми; в порте мебель
        // определяется по объектам мира, и объект 75 на тайле считается
        // склепом (`crypt_positions`). Отдельного списка мебели нет.
        for (mx, my) in choose_crypt_tiles(&matrix, count, &mut rng) {
            let tile = (
                (matrix.start_x + mx) as u16,
                (matrix.start_y + my) as u16,
            );
            // `GraveyardController.removeFloorFurniture`: мебель пола,
            // стоящая на выбранном тайле, уступается склепу.
            if !floor_ids.is_empty() {
                for slot in self.objects.iter_mut() {
                    let remove = slot.as_ref().is_some_and(|object| {
                        floor_ids.contains(&object.object_id)
                            && position_tile([object.position[0], object.position[2]]) == Some(tile)
                    });
                    if remove {
                        *slot = None;
                    }
                }
            }
            self.push_object(WorldObject {
                object_id: OBJECT_CRYPT_ID,
                owner_id: room.owner_id,
                position: [
                    f32::from(tile.0),
                    super::object_position_y(OBJECT_CRYPT_ID),
                    f32::from(tile.1),
                ],
                rotation: 0.0,
                additional_mesh: None,
                library_item: None,
                loose_gold: None,
                loose_gold_max: None,
                health: super::object_health(kwd, OBJECT_CRYPT_ID),
                damage: 0,
                regeneration: super::object_regeneration(kwd, OBJECT_CRYPT_ID),
                regeneration_time: None,
                decay: None,
            });
        }
    }

    /// Порт `GraveyardSystem.raiseVampire`: `spawnCreature(createdCreatureId,
    /// ownerId, 1, location, SpawnType.PLACE)` и событие только при успехе.
    ///
    /// Java берёт случайный склеп (`OBJECT_CRYPT_ID = 75`,
    /// `Utils.getRandomItem`), иначе центр комнаты. В цепочке
    /// `GraveyardSystem` нет генератора игры, поэтому броски — из
    /// `fast_math` (порт статических генераторов мира; одиночный склеп
    /// броска не тратит, как `getRandomItem`).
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
        let center = room.center();
        let crypts = self.crypt_positions(room);
        let location = if crypts.is_empty() {
            let Some((x, y)) = center else {
                return;
            };
            [x as f32, y as f32]
        } else if crypts.len() == 1 {
            crypts[0]
        } else {
            crypts[self.fast_math.next_int(crypts.len() as u32) as usize]
        };

        if self
            .spawn_creature(kwd, creature_id, owner_id, location, 1, crate::world::SpawnKind::Place)
            .is_some()
        {
            // `emitToPlayer(GRAVEYARD_VAMPIRE_RISEN, ownerId)`: событие без
            // предмета и места.
            self.emit_game_event(
                GameEvent::new(GameEventType::GraveyardVampireRisen).to_player(owner_id),
            );
        }
    }

    /// Позиции всех склепов (`OBJECT_CRYPT_ID`) на тайлах этой Кладбища,
    /// по одному на тайл, в порядке создания объектов.
    fn crypt_positions(&self, room: &RoomInstance) -> Vec<[f32; 2]> {
        let mut seen: HashSet<(u16, u16)> = HashSet::new();
        let mut positions = Vec::new();
        for (_, object) in self.objects() {
            if object.object_id != OBJECT_CRYPT_ID {
                continue;
            }
            let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                continue;
            };
            if room.coordinates.contains(&tile) && seen.insert(tile) {
                positions.push([object.position[0], object.position[2]]);
            }
        }
        positions
    }

    /// Тайлы всех склепов этой Кладбища (см. `crypt_positions`).
    fn crypt_tiles(&self, room: &RoomInstance) -> Vec<(u16, u16)> {
        self.crypt_positions(room)
            .iter()
            .filter_map(|position| position_tile(*position))
            .collect()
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

        assert!(world.store_graveyard_corpse(&kwd, WorldCreatureId(0), 0, (2, 2)));
        world.creatures[0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), 0, "порог съеден вампиром");
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::GraveyardVampireRisen);
        assert_eq!(events[0].player, Some(OWNER));
        // `emitToPlayer`: событие без предмета и места.
        assert_eq!(events[0].entity, None);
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
                .spawn_creature(&kwd, 99, OWNER, [1.0, 1.0], 1, crate::world::SpawnKind::Place)
                .is_none(),
            "неизвестный вид не спавнится"
        );

        assert!(world.store_graveyard_corpse(&kwd, WorldCreatureId(0), 0, (2, 2)));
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
            .spawn_creature(&kwd, VAMPIRE_CREATURE, OWNER, [4.0, 3.0], 1, crate::world::SpawnKind::Place)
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
        assert!(world.store_graveyard_corpse(&kwd, corpse, 0, (2, 2)));
        let mut rng = crate::navigation::JavaRandom::new(0);

        world.tick_level_logic(
            &kwd, 0.0, 1.0, &mut rng, &mut crate::TriggerSystem::new(), &Default::default(),
        );

        assert!(!world.stored_corpses.contains_key(&corpse));
        assert!(world.take_game_events().iter().any(|event| {
            event.event_type == GameEventType::GraveyardVampireRisen
        }));
    }

    /// Пока лимит вампиров достигнут (3×3 кладбище: один внутренний
    /// тайл — один вампир, и он уже жив), Кладбище копит дальше и
    /// событие не публикует.
    #[test]
    fn vampire_limit_keeps_gathering() {
        let grave: Vec<(u16, u16)> = (0..3).flat_map(|y| (0..3).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(
            3,
            3,
            &grave,
            vec![dead_body(1, 1), living_vampire(0, 0)],
            5.0,
        );
        let corpse = world
            .creatures()
            .find(|(_, creature)| creature.condition == CreatureCondition::Dead)
            .map(|(id, _)| id)
            .expect("corpse");
        assert!(world.store_graveyard_corpse(&kwd, corpse, 0, (1, 1)));
        assert!(world.stored_corpses.contains_key(&corpse));
        world.creatures[corpse.0].removed = true;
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
            vec![dead_body(1, 1), living_vampire(1, 0)],
            5.0,
        );
        // Существа загружаются группами: сначала KeeperCreature, затем DeadBody.
        let corpse = world
            .creatures()
            .find(|(_, creature)| creature.condition == CreatureCondition::Dead)
            .map(|(id, _)| id)
            .expect("corpse");
        assert!(world.store_graveyard_corpse(&kwd, corpse, 0, (1, 1)));
        world.creatures[corpse.0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), DECOMPOSE_VALUE as i32);
        assert!(world.take_game_events().is_empty());
    }

    #[test]
    fn unstored_corpse_on_graveyard_tile_does_not_count_at_decay() {
        let grave: Vec<(u16, u16)> = (0..3).flat_map(|y| (0..3).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(3, 3, &grave, vec![dead_body(1, 1)], 5.0);
        world.tick_graveyard(&kwd);
        assert!(world.stored_corpses.is_empty());
        world.creatures[0].removed = true;
        world.tick_graveyard(&kwd);
        assert_eq!(world.graveyard_decompose(0), 0);
        assert!(world.take_game_events().is_empty());
    }

    /// Тело вынесли из Кладбища до истлевания — оно не даёт decompose, даже
    /// если позже исчезнет.
    #[test]
    fn corpse_taken_out_of_graveyard_does_not_decompose() {
        let grave: Vec<(u16, u16)> = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(6, 6, &grave, vec![dead_body(1, 1)], 5.0);
        let id = WorldCreatureId(0);

        assert!(world.store_graveyard_corpse(&kwd, id, 0, (1, 1)));
        // Вынесли на обычную землю — GraveyardSystem теряет тело из виду.
        world.creatures[id.0].pose.position = [5.0, 5.0];
        world.tick_graveyard(&kwd);
        // И только потом тело исчезло.
        world.creatures[id.0].removed = true;
        world.tick_graveyard(&kwd);

        assert_eq!(world.graveyard_decompose(0), 0);
        assert!(world.take_game_events().is_empty());
    }

    fn crypt_tiles_in_world(world: &World) -> Vec<(u16, u16)> {
        let mut tiles: Vec<(u16, u16)> = world
            .objects()
            .filter(|(_, object)| object.object_id == OBJECT_CRYPT_ID)
            .filter_map(|(_, object)| {
                crate::movement::position_tile([object.position[0], object.position[2]])
            })
            .collect();
        tiles.sort_unstable();
        tiles
    }

    /// Кладбище 5×5: 25 тайлов — 2 склепа по правилу Java (все соседи —
    /// тайлы комнаты, без склепов-соседей); повторный вызов ничего не
    /// добавляет.
    #[test]
    fn construct_places_crypts_on_expected_tiles_5x5() {
        let grave: Vec<(u16, u16)> =
            (0..5).flat_map(|y| (0..5).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(5, 5, &grave, vec![], 5.0);

        world.construct_one_graveyard_crypts(&kwd, 0);
        world.construct_one_graveyard_crypts(&kwd, 0);

        let crypts: Vec<([f32; 3], u8)> = world
            .objects()
            .filter(|(_, object)| object.object_id == OBJECT_CRYPT_ID)
            .map(|(_, object)| (object.position, object.owner_id))
            .collect();
        assert_eq!(crypts.len(), 2, "25 / 10 = 2 склепа, без дублей");
        let tiles = crypt_tiles_in_world(&world);
        assert_eq!(tiles, vec![(2, 3), (3, 1)]);
        assert!(crypts.iter().all(|(_, owner)| *owner == OWNER));
        assert!(
            crypts
                .iter()
                .all(|(position, _)| position[1] == super::super::object_position_y(75))
        );
        let inside = world.rooms[0].inside_coordinates();
        assert!(tiles.iter().all(|tile| inside.contains(tile)));
        let chebyshev = (i32::from(tiles[0].0) - i32::from(tiles[1].0))
            .abs()
            .max((i32::from(tiles[0].1) - i32::from(tiles[1].1)).abs());
        assert!(chebyshev > 1, "склепы не соседи: {tiles:?}");
    }

    /// Вместимость после расстановки склепов — фактическая (окружённые
    /// тайлы минус размещённые склепы), а не оценка `tileCount / 10`.
    #[test]
    fn capacity_excludes_actual_crypt_tiles() {
        let grave: Vec<(u16, u16)> =
            (0..5).flat_map(|y| (0..5).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(5, 5, &grave, vec![], 5.0);
        let room = world.rooms[0].clone();
        assert_eq!(
            world.corpse_capacity_for_room(&room),
            9,
            "факт без склепов: RoomCorpseControl считает окружённые тайлы"
        );

        world.push_object(super::super::WorldObject {
            object_id: OBJECT_CRYPT_ID,
            owner_id: OWNER,
            position: [2.0, super::super::object_position_y(75), 2.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: super::super::object_health(&kwd, OBJECT_CRYPT_ID),
            damage: 0,
            regeneration: super::super::object_regeneration(&kwd, OBJECT_CRYPT_ID),
            regeneration_time: None,
            decay: None,
        });

        assert_eq!(
            world.corpse_capacity_for_room(&room),
            8,
            "факт: 9 окружённых - 1 размещённый склеп"
        );
    }

    /// Вампир поднимается на случайном склепе комнаты, а не в её центре.
    #[test]
    fn vampire_rises_on_crypt_tile() {
        let grave: Vec<(u16, u16)> =
            (0..6).flat_map(|y| (0..6).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(6, 6, &grave, vec![dead_body(2, 2)], 5.0);
        world.construct_one_graveyard_crypts(&kwd, 0);
        let crypt_tiles = crypt_tiles_in_world(&world);
        assert!(!crypt_tiles.is_empty(), "склепы расставлены");

        let storage_tile = (1..5).flat_map(|y| (1..5).map(move |x| (x, y)))
            .find(|tile| !crypt_tiles.contains(tile)).unwrap();
        assert!(world.store_graveyard_corpse(&kwd, WorldCreatureId(0), 0, storage_tile));
        world.creatures[0].removed = true;
        world.tick_graveyard(&kwd);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::GraveyardVampireRisen);
        let vampire = world
            .creatures()
            .find(|(_, creature)| creature.creature_id == VAMPIRE_CREATURE)
            .map(|(_, creature)| creature)
            .expect("vampire");
        let tile = crate::movement::position_tile(vampire.pose.position).expect("tile");
        assert!(
            crypt_tiles.contains(&tile),
            "вампир на склепе {tile:?}, склепы: {crypt_tiles:?}"
        );
    }

    /// Регистрация тел: только внутренний тайл, не склеп, не занятый
    /// уже зарегистрированным телом (H4).
    #[test]
    fn registration_requires_eligible_free_inside_tile() {
        let grave: Vec<(u16, u16)> =
            (0..6).flat_map(|y| (0..6).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(
            6,
            6,
            &grave,
            vec![
                dead_body(2, 2),
                dead_body(2, 2),
                dead_body(0, 0),
                dead_body(5, 5),
            ],
            5.0,
        );
        world.construct_one_graveyard_crypts(&kwd, 0);
        let crypts = crypt_tiles_in_world(&world);
        assert!(!crypts.is_empty());
        let ids: Vec<WorldCreatureId> = world
            .creatures()
            .filter(|(_, creature)| creature.condition == CreatureCondition::Dead)
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids.len(), 4);
        // Третье тело — на склепе, четвёртое остаётся на углу карты.
        world.creatures[ids[2].0].pose.position =
            [f32::from(crypts[0].0), f32::from(crypts[0].1)];

        assert!(world.store_graveyard_corpse(&kwd, ids[0], 0, (2, 2)));
        assert!(!world.store_graveyard_corpse(&kwd, ids[1], 0, (2, 2)));
        assert!(!world.store_graveyard_corpse(&kwd, ids[2], 0, crypts[0]));
        assert!(!world.store_graveyard_corpse(&kwd, ids[3], 0, (5, 5)));
        world.tick_graveyard(&kwd);

        assert!(world.stored_corpses.contains_key(&ids[0]), "первое тело на (2,2)");
        assert!(!world.stored_corpses.contains_key(&ids[1]), "тайл (2,2) уже занят");
        assert!(!world.stored_corpses.contains_key(&ids[2]), "тело на склепе");
        assert!(!world.stored_corpses.contains_key(&ids[3]), "тело не на внутреннем тайле");
    }

    /// Ёмкость ограничивает регистрацию: Кладбище 4×4 после расстановки
    /// склепов хранит 4 окружённых тайла − 1 склеп = 3 тела; четвёртое
    /// (на склепе) не регистрируется.
    #[test]
    fn registration_stops_at_capacity() {
        let grave: Vec<(u16, u16)> =
            (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).collect();
        let (kwd, mut world) = fixture(
            4,
            4,
            &grave,
            vec![
                dead_body(1, 1),
                dead_body(2, 1),
                dead_body(1, 2),
                dead_body(2, 2),
            ],
            5.0,
        );
        world.construct_one_graveyard_crypts(&kwd, 0);
        let crypts = crypt_tiles_in_world(&world);
        assert_eq!(crypts.len(), 1, "16 / 10 склепов");
        for index in 0..world.creatures.len() {
            let tile = position_tile(world.creatures[index].pose.position).unwrap();
            let _ = world.store_graveyard_corpse(&kwd, WorldCreatureId(index), 0, tile);
        }
        world.tick_graveyard(&kwd);
        assert_eq!(world.stored_corpses.len(), 3, "вместимость 4 − 1 склеп");
        let on_crypt = world
            .creatures()
            .find(|(_, creature)| {
                crate::movement::position_tile(creature.pose.position) == Some(crypts[0])
            })
            .map(|(id, _)| id)
            .expect("тело на тайле склепа");
        assert!(!world.stored_corpses.contains_key(&on_crypt), "тело на склепе");
    }

    /// Мебель пола на выбранном тайле склепа убирается перед
    /// установкой склепа (M7, `removeFloorFurniture`).
    #[test]
    fn crypt_construction_removes_floor_furniture_on_tile() {
        let grave: Vec<(u16, u16)> =
            (0..5).flat_map(|y| (0..5).map(move |x| (x, y))).collect();
        let (mut kwd, mut world) = fixture(5, 5, &grave, vec![], 5.0);
        kwd.rooms_by_terrain_id
            .as_mut()
            .expect("rooms")
            .get_mut(&GRAVE)
            .expect("graveyard")
            .objects[0] = 66;
        // Один из будущих склепов 5×5 (детерминированный сид) — (2,3).
        let floor = world.push_object(super::super::WorldObject {
            object_id: 66,
            owner_id: 0,
            position: [2.0, super::super::object_position_y(66), 3.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });

        world.construct_one_graveyard_crypts(&kwd, 0);

        assert!(world.object(floor).is_none(), "мебель на тайле склепа убрана");
        assert_eq!(crypt_tiles_in_world(&world), vec![(2, 3), (3, 1)]);
    }
}
