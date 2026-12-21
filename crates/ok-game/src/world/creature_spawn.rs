//! Порт `CreatureSpawnSystem` и выбора существа порталом
//! (`PortalCreatureChoice`) — OpenKeeper, GPL-3.0-or-later.
//!
//! Часы входов: портал (`ThreeByThreeController`, компонент
//! `CreatureGenerator`) ведёт `lastSpawnTime` и `generatedCount`;
//! пауза цикла — `ENTRANCE_GENERATION_SPEED_SECONDS + generated²`,
//! за 3 с до цикла шлётся событие `PortalPreparing` (один раз на цикл).
//! Сердце (`FiveByFiveRotatedController`, `ImpGenerator`) раз в
//! `TIME_BEFORE_FREE_IMP_GENERATED_SECONDS` даёт бесплатного беса, пока
//! их меньше `MINIMUM_IMP_THRESHOLD`.
//!
//! Уникальные существа секретных комнат (`PortalCreatureChoice`): только
//! на скирмиш/мультиплеер-уровнях, один раз за уровень на хранителя,
//! перед обычным существом портала. Вызываются жёсткими схемами комнат
//! (`UNIQUE_LAYOUTS`), а не `SPECIAL_TILES` и не существами из level things.

use std::collections::{BTreeMap, HashSet};

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::creatures::{creature_flag, creature_flag2, AttractionType, Creature};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::{lev_flag, KwdFile};

use crate::navigation::JavaRandom;

use super::creatures::{CreatureCondition, SpawnKind};
use super::events::{GameEvent, GameEventType};
use super::pay::misc_value;
use super::World;

/// `PortalCreatureChoice.PORTAL_ROOM_ID`.
const PORTAL_ROOM_ID: u8 = 3;
/// `CreatureSpawnSystem.HERO_PORTAL_ROOM_ID`.
const HERO_PORTAL_ROOM_ID: u8 = 25;
const LIBRARY_ROOM_ID: u8 = 6;
const TRAINING_ROOM_ID: u8 = 7;
const WORKSHOP_ROOM_ID: u8 = 10;
const TORTURE_CHAMBER_ROOM_ID: u8 = 12;
const TEMPLE_ROOM_ID: u8 = 13;
const CASINO_ROOM_ID: u8 = 15;
/// `PortalCreatureChoice.PENALTY_GENERATIONS`.
pub(super) const PENALTY_GENERATIONS: i32 = 10;
const FAVOURED_GENERATIONS: i32 = 10;
const FIRST_GENERATION_FAVOUR: f64 = 200.0;
const GOBLIN_BED_OBJECT_ID: u8 = 22;

/// Схема секретной комнаты уникального существа (`UniqueLayout`):
/// центральная комната хранителя заданного типа и точного размера,
/// вокруг неё на тайлах любого игрока — узор типов комнат от левого
/// верхнего угла центральной комнаты.
#[derive(Debug, Clone, Copy)]
struct UniqueLayout {
    creature_id: i16,
    room_id: u8,
    room_size: usize,
    pattern: UniquePattern,
}

/// Узор схемы: как помощники `cornered`/`ringed` в Java, плюс две
/// явные матрицы последних схем.
#[derive(Debug, Clone, Copy)]
enum UniquePattern {
    /// Квадрат: углы одного типа, остальное — другого (`cornered`).
    Cornered { size: usize, corner: u8, rest: u8 },
    /// Квадрат: кольцо одного типа, внутренность — другого (`ringed`).
    Ringed { size: usize, ring: u8, inner: u8 },
    /// Явная матрица типов комнат по строкам сверху вниз.
    Explicit(&'static [&'static [u8]]),
}

impl UniquePattern {
    fn dimensions(self) -> (usize, usize) {
        match self {
            UniquePattern::Cornered { size, .. } | UniquePattern::Ringed { size, .. } => {
                (size, size)
            }
            UniquePattern::Explicit(rows) => {
                (rows.len(), rows.first().map_or(0, |row| row.len()))
            }
        }
    }

    fn at(self, row: usize, column: usize) -> u8 {
        match self {
            UniquePattern::Cornered { size, corner, rest } => {
                let last = size - 1;
                if (row == 0 || row == last) && (column == 0 || column == last) {
                    corner
                } else {
                    rest
                }
            }
            UniquePattern::Ringed { size, ring, inner } => {
                if row == 0 || row == size - 1 || column == 0 || column == size - 1 {
                    ring
                } else {
                    inner
                }
            }
            UniquePattern::Explicit(rows) => rows[row][column],
        }
    }
}

/// `PortalCreatureChoice.UNIQUE_LAYOUTS` в порядке проверки оригинала.
const UNIQUE_LAYOUTS: &[UniqueLayout] = &[
    UniqueLayout {
        creature_id: 32,
        room_id: 2,
        room_size: 1,
        pattern: UniquePattern::Cornered { size: 3, corner: 2, rest: 4 },
    },
    UniqueLayout {
        creature_id: 33,
        room_id: 4,
        room_size: 1,
        pattern: UniquePattern::Cornered { size: 3, corner: 4, rest: 2 },
    },
    UniqueLayout {
        creature_id: 34,
        room_id: 2,
        room_size: 1,
        pattern: UniquePattern::Cornered { size: 5, corner: 2, rest: 6 },
    },
    UniqueLayout {
        creature_id: 35,
        room_id: 2,
        room_size: 1,
        pattern: UniquePattern::Cornered { size: 5, corner: 2, rest: 10 },
    },
    UniqueLayout {
        creature_id: 36,
        room_id: 7,
        room_size: 16,
        pattern: UniquePattern::Ringed { size: 5, ring: 7, inner: 9 },
    },
    UniqueLayout {
        creature_id: 37,
        room_id: 1,
        room_size: 1,
        pattern: UniquePattern::Cornered { size: 5, corner: 1, rest: 11 },
    },
    UniqueLayout {
        creature_id: 38,
        room_id: 12,
        room_size: 16,
        pattern: UniquePattern::Ringed { size: 5, ring: 12, inner: 11 },
    },
    UniqueLayout {
        creature_id: 39,
        room_id: 2,
        room_size: 1,
        pattern: UniquePattern::Cornered { size: 5, corner: 2, rest: 7 },
    },
    UniqueLayout {
        creature_id: 40,
        room_id: 1,
        room_size: 1,
        pattern: UniquePattern::Cornered { size: 5, corner: 1, rest: 15 },
    },
    UniqueLayout {
        creature_id: 41,
        room_id: 10,
        room_size: 24,
        pattern: UniquePattern::Ringed { size: 7, ring: 10, inner: 4 },
    },
    UniqueLayout {
        creature_id: 42,
        room_id: 6,
        room_size: 32,
        pattern: UniquePattern::Explicit(&[
            &[6, 6, 6, 6, 6, 6, 6],
            &[6, 6, 6, 14, 14, 14, 6],
            &[6, 6, 6, 14, 14, 14, 6],
            &[6, 14, 14, 14, 14, 14, 6],
            &[6, 14, 14, 14, 6, 6, 6],
            &[6, 14, 14, 14, 6, 6, 6],
            &[6, 6, 6, 6, 6, 6, 6],
        ]),
    },
    UniqueLayout {
        creature_id: 43,
        room_id: 7,
        room_size: 24,
        pattern: UniquePattern::Ringed { size: 7, ring: 7, inner: 16 },
    },
    UniqueLayout {
        creature_id: 44,
        room_id: 1,
        room_size: 7,
        pattern: UniquePattern::Explicit(&[
            &[1, 2, 2, 2, 2, 2, 7],
            &[1, 13, 13, 13, 13, 13, 7],
            &[1, 13, 13, 13, 13, 13, 7],
            &[1, 13, 13, 13, 13, 13, 7],
            &[1, 13, 13, 13, 13, 13, 7],
            &[1, 13, 13, 13, 13, 13, 7],
            &[1, 12, 12, 12, 12, 12, 7],
        ]),
    },
];

/// `PortalCreatureChoice.isUniqueLayoutLevel`: схемы секретных комнат
/// вызываются только на скирмиш- и мультиплеер-уровнях.
fn is_unique_layout_level(kwd: &KwdFile) -> bool {
    kwd.level.as_ref().is_some_and(|level| {
        level.lvl_flags
            & (lev_flag::IS_SKIRMISH_LEVEL | lev_flag::IS_MULTIPLAYER_LEVEL)
            != 0
    })
}

/// Состояние входа-генератора (`CreatureGenerator`/`ImpGenerator`).
#[derive(Debug, Clone, Copy)]
struct EntranceState {
    owner_id: u8,
    last_spawn_time: f64,
    generated_count: i32,
    last_preparation_time: f64,
}

/// Состояние `CreatureSpawnSystem` и `PortalCreatureChoice`.
#[derive(Debug, Default)]
pub(super) struct CreatureSpawnState {
    /// Часы входов по индексу комнаты.
    entrances: BTreeMap<u32, EntranceState>,
    /// PlayerRoomControl's LinkedHashSet order for scripted arrivals.
    /// Acquisition is distinct from map/slot order after a capture.
    scripted_portal_acquisitions: Vec<u32>,
    /// `CreatureTypeAttraction`: (игрок, тип существа) → оставшееся
    /// благоволение в поколениях.
    pub(super) favour: BTreeMap<(u8, i16), i32>,
    /// `CreatureTypePenalty`: (игрок, тип существа) → оставшийся штраф
    /// в поколениях (`leaveDungeon` ставит `PENALTY_GENERATIONS`).
    pub(super) penalty: BTreeMap<(u8, i16), i32>,
    /// Уникальные существа, уже вызванные схемой этому хранителю:
    /// каждое приходит не более одного раза за уровень. В Java тот же
    /// факт хранит запись `CreatureTypeAttraction` с благоволением 0.
    unique_claimed: HashSet<(u8, i16)>,
    /// `CreatureSpawnSystem.start()` уже выполнился.
    started: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntranceKind {
    Portal,
    Heart,
}

/// Мебель пола и стен комнаты (тайлы в порядке создания объектов).
type FurnitureTiles = (Vec<(u16, u16)>, Vec<(u16, u16)>);

/// Снапшот входа на такт спавна: индекс комнаты, владелец, вид входа,
/// id существа из KWD и центр комнаты.
type EntranceSnapshot = (u32, u8, EntranceKind, u8, (i32, i32));

impl World {
    /// Порт `CreatureSpawnSystem.processTick`: после спавнов обновить
    /// числа порталов, если множество притянутых изменилось.
    pub(super) fn tick_creature_spawn(&mut self, kwd: &KwdFile, rng: &mut JavaRandom) {
        let now = self.game_time;
        if !self.creature_spawn.started {
            self.creature_spawn.started = true;
            let players: Vec<u8> = self.sorted_players();
            for player in players {
                self.sync_portal_limit(kwd, player);
                if !self.portal_limit_reached(player)
                    && self.free_lair_space(kwd, player) >= 0
                {
                    self.update_attractable_types(kwd, player, false);
                }
            }
        }
        // Снапшот входов: комнаты-контроллеры в порту — просто комнаты
        // с конструкцией 3x3 (порталы) и 5x5 rotated (сердца).
        let mut entrances: Vec<EntranceSnapshot> = Vec::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.destroyed {
                continue;
            }
            let Some(def) = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&room.terrain_id))
            else {
                continue;
            };
            let (kind, coordinate) = match def.tile_construction {
                TileConstruction::ThreeByThree => {
                    let Some(center) = room.center() else { continue };
                    (EntranceKind::Portal, center)
                }
                TileConstruction::FiveByFiveRotated => {
                    let Some(matrix) = room.matrix() else { continue };
                    // `ImpGenerator.start` — начало матрицы комнаты.
                    (EntranceKind::Heart, (matrix.start_x, matrix.start_y))
                }
                _ => continue,
            };
            if self.keeper(room.owner_id).is_none() {
                continue;
            }
            entrances.push((
                index as u32,
                room.owner_id,
                kind,
                room.room_id,
                coordinate,
            ));
        }

        // L17: Java кастит мисковые значения в `int` при загрузке
        // (`(int) gameSettings.get(...).getValue()`); дробная часть
        // отбрасывается до любых расчётов циклов.
        let entrance_speed =
            f64::from(misc_value(kwd, MiscType::EntranceGenerationSpeedSeconds) as i32);
        let free_imp_cooldown =
            f64::from(misc_value(kwd, MiscType::TimeBeforeFreeImpGeneratedSeconds) as i32);
        let minimum_imps = misc_value(kwd, MiscType::MinimumImpThreshold) as i32;
        // `CreatureSpawnSystem.start`: уникальные существа — только
        // скирмиш/мультиплеер (`uniqueLayouts` в Java).
        let unique_layouts = is_unique_layout_level(kwd);

        for (room_index, owner, kind, room_id, coordinate) in entrances {
            // Часы входа (`getOrCreate` + сброс при захвате).
            // L19: Java штампует часы при конструировании входа (загрузка
            // уровня, время 0); первый скан здесь — не загрузка, поэтому
            // начальное время — 0.0, а не `now` первого такта. L18:
            // `last_preparation_time` инициализируется -1.0, чтобы
            // законная подготовка в момент 0.0 не выглядела уже отправленной.
            let state = self
                .creature_spawn
                .entrances
                .entry(room_index)
                .or_insert_with(|| match kind {
                    EntranceKind::Portal => EntranceState {
                        owner_id: owner,
                        last_spawn_time: 0.0,
                        generated_count: 0,
                        last_preparation_time: -1.0,
                    },
                    EntranceKind::Heart => EntranceState {
                        owner_id: owner,
                        // `Double.MIN_VALUE` у сердца ≈ 0.
                        last_spawn_time: 0.0,
                        generated_count: 0,
                        last_preparation_time: -1.0,
                    },
                });
            if state.owner_id != owner {
                // `captured`: портал начинает новый цикл от момента
                // захвата, сердце — с `Double.MIN_VALUE`.
                *state = match kind {
                    EntranceKind::Portal => EntranceState {
                        owner_id: owner,
                        last_spawn_time: now,
                        generated_count: 0,
                        last_preparation_time: -1.0,
                    },
                    EntranceKind::Heart => EntranceState {
                        owner_id: owner,
                        last_spawn_time: 0.0,
                        generated_count: 0,
                        last_preparation_time: -1.0,
                    },
                };
            }
            let last_spawn = state.last_spawn_time;
            let generated = state.generated_count;
            let time_since = now - last_spawn;

            match kind {
                EntranceKind::Heart => {
                    let imp_id = kwd.imp().map(|imp| imp.creature_id);
                    let keeper_destroyed = self
                        .keeper(owner)
                        .is_none_or(|keeper| keeper.is_destroyed());
                    if time_since >= free_imp_cooldown
                        && !keeper_destroyed
                        && imp_id.is_some_and(|imp| {
                            self.creature_type_count(owner, imp) < minimum_imps
                        })
                    {
                        let imp_id = imp_id.expect("checked above");
                        let position = [coordinate.0 as f32, coordinate.1 as f32];
                        // `spawnFreeImp`: `SpawnType.PLACE` — без входа.
                        if self
                            .spawn_creature(kwd, imp_id, owner, position, 1, SpawnKind::Place)
                            .is_some()
                        {
                            // `emit(IMPS_CREATED, vector2fToVector3(spot))`:
                            // y = TILE_HEIGHT / 2.
                            let event = GameEvent::new(GameEventType::ImpsCreated)
                                .at_position([position[0], 0.5, position[1]]);
                            self.emit_game_event(event);
                            if let Some(state) =
                                self.creature_spawn.entrances.get_mut(&room_index)
                            {
                                state.last_spawn_time = now;
                            }
                        }
                    }
                }
                EntranceKind::Portal => {
                    let cooldown = entrance_speed + f64::from(generated).powi(2);
                    if time_since < cooldown {
                        // Подготовка за 3 с до цикла (`preparePortalSpawn`).
                        let preparation = last_spawn + cooldown - 3.0;
                        if now >= preparation
                            && !self.portal_limit_reached(owner)
                            && (self.can_choose_creature(kwd, owner, room_id)
                                || (unique_layouts
                                    && self.can_choose_unique_creature(kwd, owner)))
                        {
                            let state = self
                                .creature_spawn
                                .entrances
                                .entry(room_index)
                                .or_insert(EntranceState {
                                    owner_id: owner,
                                    last_spawn_time: last_spawn,
                                    generated_count: generated,
                                    // L18: sentinel «ещё не готовились».
                                    last_preparation_time: -1.0,
                                });
                            if state.last_preparation_time != preparation {
                                state.last_preparation_time = preparation;
                                let tile = if let Some((c0, c1)) = u16::try_from(coordinate.0)
                                    .ok()
                                    .zip(u16::try_from(coordinate.1).ok())
                                {
                                    Some((c0, c1))
                                } else {
                                    None
                                };
                                let mut event =
                                    GameEvent::new(GameEventType::PortalPreparing)
                                        .about_room(room_index, room_id, tile);
                                // `pointToVector3f`: y = 0.
                                event.position =
                                    Some([coordinate.0 as f32, 0.0, coordinate.1 as f32]);
                                self.emit_game_event(event);
                            }
                        }
                        continue;
                    }
                    // Цикл наступил: часы идут, даже если притянуть некого.
                    if let Some(state) = self.creature_spawn.entrances.get_mut(&room_index) {
                        state.last_spawn_time = now;
                    }
                    let portals_open = self.keeper(owner).is_some_and(|k| k.portals_open());
                    if !portals_open || self.portal_limit_reached(owner) {
                        continue;
                    }
                    // Схема секретной комнаты зовёт своё существо раньше
                    // обычного выбора; без схемы — обычный выбор портала.
                    let unique_id = if unique_layouts {
                        self.choose_unique_creature(kwd, owner)
                    } else {
                        None
                    };
                    let Some(creature_id) = unique_id
                        .or_else(|| self.choose_creature(kwd, owner, room_id, rng))
                    else {
                        continue;
                    };
                    let position = [coordinate.0 as f32, coordinate.1 as f32];
                    // `CreatureSpawnSystem.evaluatePortalSpawn`:
                    // `SpawnType.ENTRANCE` — существо входит в подземелье
                    // на центре портала.
                    if let Some(id) = self
                        .spawn_creature(kwd, creature_id, owner, position, 1, SpawnKind::Entrance)
                    {
                        // `new PortalAttracted()` + `onSpawn`.
                        if let Some(creature) = self.creatures.get_mut(id.0) {
                            creature.portal_attracted = true;
                        }
                        if let Some(state) = self.creature_spawn.entrances.get_mut(&room_index)
                        {
                            state.last_spawn_time = now;
                            state.generated_count += 1;
                        }
                        self.sync_portal_limit(kwd, owner);
                    }
                }
            }
        }

        // После спавнов числа порталов могли измениться (смерти, уход).
        for player in self.sorted_players() {
            self.sync_portal_limit(kwd, player);
        }
    }

    pub(super) fn note_portal_acquisition(&mut self, index: u32, room_id: u8) {
        if room_id == PORTAL_ROOM_ID {
            self.forget_portal_acquisition(index);
            self.creature_spawn.scripted_portal_acquisitions.push(index);
        }
    }

    pub(super) fn forget_portal_acquisition(&mut self, index: u32) {
        self.creature_spawn.scripted_portal_acquisitions.retain(|&existing| existing != index);
    }

    pub(crate) fn first_scripted_portal(&self, player: u8) -> Option<(u32, (i32, i32))> {
        self.creature_spawn.scripted_portal_acquisitions.iter().find_map(|&index| {
            let room = self.rooms.get(index as usize)?;
            if room.destroyed || room.room_id != PORTAL_ROOM_ID || room.owner_id != player {
                return None;
            }
            room.center().map(|center| (index, center))
        })
    }

    /// ThreeByThreeController.captured resets the cadence at capture, not at
    /// the next scan (which may run after GENERATE_CREATURE in the new owner).
    pub(super) fn capture_scriptable_portal(&mut self, index: u32, room_id: u8, owner_id: u8) {
        if room_id == PORTAL_ROOM_ID {
            self.note_portal_acquisition(index, room_id);
            self.creature_spawn.entrances.insert(index, EntranceState {
                owner_id,
                last_spawn_time: self.game_time,
                generated_count: 0,
                last_preparation_time: -1.0,
            });
        }
    }

    /// Record one successful scripted arrival without advancing the portal clock.
    pub(crate) fn note_scripted_spawn(&mut self, room_index: u32) {
        if let Some(state) = self.creature_spawn.entrances.get_mut(&room_index) {
            state.generated_count += 1;
            return;
        }
        // Входа ещё нет (скрипт раньше первого скана): завести часы как
        // при первом скане — время 0 (L19), счётчик — этот спавн.
        let Some(owner_id) = self.rooms.get(room_index as usize).map(|room| room.owner_id)
        else {
            return;
        };
        self.creature_spawn.entrances.insert(
            room_index,
            EntranceState {
                owner_id,
                last_spawn_time: 0.0,
                generated_count: 1,
                last_preparation_time: -1.0,
            },
        );
    }

    fn sorted_players(&self) -> Vec<u8> {
        let mut players: Vec<u8> = self.players.iter().copied().collect();
        players.sort_unstable();
        players
    }

    /// Живые существа игрока заданного типа. Условие как у EntitySet
    /// `PlayerCreatureSystem` (`CreatureComponent + Health + Owner`):
    /// мёртвые (без `Health` после `processDeath`) не считаются.
    fn creature_type_count(&self, player_id: u8, creature_id: i16) -> i32 {
        self.creatures
            .iter()
            .filter(|creature| {
                !creature.removed
                    && creature.health.is_some()
                    && creature.owner_id == player_id
                    && creature.creature_id == creature_id
            })
            .count() as i32
    }

    /// Порт `PlayerCreatureControl.getTypeCount(creature)`
    /// (`PlayerCreatureSystem` ведёт множества; здесь — подсчёт по факту).
    pub fn keeper_creature_type_count(
        &self,
        player_id: u8,
        creature_id: i16,
    ) -> i32 {
        self.creature_type_count(player_id, creature_id)
    }

    /// Порт `PlayerCreatureControl.getImpCount`.
    pub fn keeper_imp_count(&self, kwd: &KwdFile, player_id: u8) -> i32 {
        kwd.imp().map_or(0, |imp| {
            self.creature_type_count(player_id, imp.creature_id)
        })
    }

    /// Порт `PlayerCreatureControl.getTypeCount()`: живые существа
    /// хранителя, исключая бесов.
    pub fn keeper_creature_count(&self, kwd: &KwdFile, player_id: u8) -> i32 {
        let imp_id = kwd.imp().map(|imp| imp.creature_id);
        self.creatures
            .iter()
            .filter(|creature| {
                !creature.removed
                    && creature.health.is_some()
                    && creature.owner_id == player_id
                    && Some(creature.creature_id) != imp_id
            })
            .count() as i32
    }

    /// `CreatureSpawnSystem.getAttractedCreatureCount`: живые притянутые
    /// порталами (без `Death`).
    fn portal_attracted_count(&self, player_id: u8) -> i32 {
        self.creatures
            .iter()
            .filter(|creature| {
                !creature.removed
                    && creature.portal_attracted
                    && creature.owner_id == player_id
                    && creature.condition != CreatureCondition::Dead
            })
            .count() as i32
    }

    /// `CreatureSpawnSystem.getPortalCapacity`:
    /// первый портал + каждый следующий.
    fn portal_capacity(&self, kwd: &KwdFile, player_id: u8) -> i32 {
        let portals = self
            .rooms
            .iter()
            .filter(|room| {
                !room.destroyed
                    && room.owner_id == player_id
                    && (room.room_id == PORTAL_ROOM_ID || room.room_id == HERO_PORTAL_ROOM_ID)
            })
            .count() as i32;
        let first = misc_value(kwd, MiscType::CreaturesSupportedByFirstPortal) as i32;
        let additional =
            misc_value(kwd, MiscType::CreaturesSupportedPerAdditionalPortal) as i32;
        get_portal_capacity(portals, first, additional)
    }

    /// `CreatureSpawnSystem.updatePortalLimit` (только при изменениях).
    fn sync_portal_limit(&mut self, kwd: &KwdFile, player_id: u8) {
        let attracted = self.portal_attracted_count(player_id);
        let capacity = self.portal_capacity(kwd, player_id);
        if let Some(keeper) = self.keeper_mut(player_id) {
            if keeper.attracted_creatures() != attracted
                || keeper.portal_creature_capacity() != capacity
            {
                keeper.set_portal_creatures(attracted, capacity);
            }
        }
    }

    /// `CreatureSpawnSystem.isCreatureLimitReached`.
    fn portal_limit_reached(&self, player_id: u8) -> bool {
        self.keeper(player_id).is_none_or(|keeper| {
            keeper.attracted_creatures() >= keeper.portal_creature_capacity()
        })
    }

    /// `PortalCreatureChoice.getFreeLairSpace`: свободные места логова
    /// минус существа без кровати, которым она ещё нужна.
    fn free_lair_space(&self, kwd: &KwdFile, player_id: u8) -> i32 {
        let mut space: i32 = 0;
        for (&room_index, lair) in &self.lairs {
            let Some(room) = self.rooms.get(room_index as usize) else {
                continue;
            };
            if room.destroyed || room.owner_id != player_id || room.room_id != LAIR_ROOM_ID {
                continue;
            }
            space += lair.max_capacity() as i32 - lair.used_capacity() as i32;
        }
        for (index, creature) in self.creatures.iter().enumerate() {
            // M11: множество существ хранителя — только живые
            // (`CreatureComponent + Health + Owner`); у мёртвых без
            // кровати логово не нужно, место они не занимают.
            if creature.removed || creature.health.is_none() || creature.owner_id != player_id {
                continue;
            }
            let Some(def) = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
            else {
                continue;
            };
            if def.lair_object_id == 0 {
                continue;
            }
            if !self.has_lair(super::WorldCreatureId(index)) {
                space -= 1;
            }
        }
        space
    }
}

/// `CreatureSpawnSystem.getPortalCapacity(portals, first, perAdditional)`.
fn get_portal_capacity(portals: i32, first: i32, per_additional: i32) -> i32 {
    if portals <= 0 {
        0
    } else {
        first + (portals - 1) * per_additional
    }
}

const LAIR_ROOM_ID: u8 = 2;

/// Комната первого притяжения существа (`getFirstAttractionRoomId`):
/// для золота/маны — младший байт суммы, для остальных — комната.
fn first_attraction_room_id(def: &Creature) -> i32 {
    let first = &def.attractions[0];
    match first.r#type {
        AttractionType::Gold | AttractionType::Mana => i32::from(first.amount.unwrap_or(0) & 0xFF),
        _ => i32::from(first.room_id.unwrap_or(0)),
    }
}

impl World {
    /// `PortalCreatureChoice.getWeight` до благоволения и штрафа.
    fn creature_weight(&self, kwd: &KwdFile, def: &Creature, player_id: u8) -> i32 {
        let room_id = first_attraction_room_id(def);
        if room_id == i32::from(LAIR_ROOM_ID) {
            return if def.lair_object_id == GOBLIN_BED_OBJECT_ID {
                3
            } else {
                1
            };
        }
        let mut capacity: i32 = 0;
        for (index, room) in self.rooms.iter().enumerate() {
            if room.destroyed || room.owner_id != player_id || i32::from(room.room_id) != room_id
            {
                continue;
            }
            capacity += self.attraction_capacity(kwd, index, room);
        }
        (capacity - self.creature_type_count(player_id, def.creature_id)).max(0)
    }

    /// `PortalCreatureChoice.getAttractionCapacity`: мебель комнат
    /// (в порту мебель — объекты карты на тайлах комнаты из списков
    /// `Room.objects` определения).
    fn attraction_capacity(
        &self,
        kwd: &KwdFile,
        room_index: usize,
        room: &super::RoomInstance,
    ) -> i32 {
        let (floor, wall) = self.room_furniture_counts(kwd, room);
        let furniture = floor + wall;
        match room.room_id {
            PORTAL_ROOM_ID => 0,
            LIBRARY_ROOM_ID | TRAINING_ROOM_ID | WORKSHOP_ROOM_ID | CASINO_ROOM_ID => {
                if furniture > 0 {
                    furniture + 1
                } else {
                    0
                }
            }
            TORTURE_CHAMBER_ROOM_ID => furniture,
            TEMPLE_ROOM_ID => {
                if floor > 0 {
                    2
                } else {
                    0
                }
            }
            _ => {
                let _ = room_index;
                room.coordinates.len() as i32
            }
        }
    }

    /// Мебель пола (объекты `objects[0..3]`) и стен (`objects[3..6]`)
    /// комнаты: тайлы объектов, чья позиция (с округлением) на её тайлах.
    /// Порядок — порядок создания объектов в мире.
    pub(super) fn room_furniture_tiles(
        &self,
        kwd: &KwdFile,
        room: &super::RoomInstance,
    ) -> FurnitureTiles {
        let Some(def) = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
        else {
            return (Vec::new(), Vec::new());
        };
        let floor_ids: HashSet<u8> = def.objects[0..3].iter().copied().filter(|&id| id != 0).collect();
        let wall_ids: HashSet<u8> = def.objects[3..6].iter().copied().filter(|&id| id != 0).collect();
        if floor_ids.is_empty() && wall_ids.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let tiles: HashSet<(u16, u16)> = room.coordinates.iter().copied().collect();
        let mut floor = Vec::new();
        let mut wall = Vec::new();
        for (_, object) in self.objects() {
            let tile = (
                object.position[0].round() as i32,
                object.position[2].round() as i32,
            );
            let Ok(tx) = u16::try_from(tile.0) else {
                continue;
            };
            let Ok(ty) = u16::try_from(tile.1) else {
                continue;
            };
            let tile = (tx, ty);
            if !tiles.contains(&tile) {
                continue;
            }
            if floor_ids.contains(&object.object_id) {
                floor.push(tile);
            } else if wall_ids.contains(&object.object_id) {
                wall.push(tile);
            }
        }
        (floor, wall)
    }

    fn room_furniture_counts(
        &self,
        kwd: &KwdFile,
        room: &super::RoomInstance,
    ) -> (i32, i32) {
        let (floor, wall) = self.room_furniture_tiles(kwd, room);
        (floor.len() as i32, wall.len() as i32)
    }

    /// Пул игрока: тип есть и ещё не набран (`weight > pool` в Java —
    /// `pool.getValue() > creatures`).
    fn available_from_pool(&self, kwd: &KwdFile, def: &Creature, player_id: u8) -> bool {
        let Some(pool) = kwd
            .vars
            .creature_pools
            .get(&i32::from(player_id))
            .and_then(|pools| pools.get(&i32::from(def.creature_id)))
        else {
            return false;
        };
        pool.value > self.creature_type_count(player_id, def.creature_id)
    }

    /// Доступность типа для притяжения: пул + требования притяжения.
    fn spawn_available(
        &self,
        kwd: &KwdFile,
        def: &Creature,
        player_id: u8,
    ) -> bool {
        self.available_from_pool(kwd, def, player_id)
            && self.creature_attraction_satisfied(def, player_id)
    }

    /// `PortalCreatureChoice.isAttractable`.
    fn is_attractable(&self, kwd: &KwdFile, def: &Creature, player_id: u8) -> bool {
        !def.has_flag(creature_flag::IS_UNIQUE)
            && self.spawn_available(kwd, def, player_id)
            && self.creature_weight(kwd, def, player_id) > 0
    }

    /// Типы, доступные игроку (`getTypesAvailable`): `available_creatures`
    /// хранителя. L21: порядок выбора Java — порядок `getTypesAvailable`,
    /// типы в нём упорядочены `Creature.compareTo` по `orderInEditor`;
    /// сортируем здесь, в точке выбора, а не по id.
    fn available_creature_defs<'a>(&'a self, kwd: &'a KwdFile, player_id: u8) -> Vec<&'a Creature> {
        let Some(keeper) = self.keeper(player_id) else {
            return Vec::new();
        };
        let Some(defs) = kwd.creatures.as_ref() else {
            return Vec::new();
        };
        let mut available: Vec<&Creature> = keeper
            .available_creatures()
            .iter()
            .filter_map(|id| defs.get(id))
            .collect();
        available.sort_by_key(|def| def.order_in_editor);
        available
    }

    /// `PortalCreatureChoice.updateAttractableTypes`.
    fn update_attractable_types(&mut self, kwd: &KwdFile, player_id: u8, favour_new: bool) {
        let defs: Vec<(i16, i32, bool)> = self
            .available_creature_defs(kwd, player_id)
            .iter()
            .map(|def| {
                (
                    def.creature_id,
                    first_attraction_room_id(def),
                    self.is_attractable(kwd, def, player_id),
                )
            })
            .collect();
        for (creature_id, first_room, attractable) in defs {
            if self
                .creature_spawn
                .favour
                .contains_key(&(player_id, creature_id))
                || !attractable
            {
                continue;
            }
            let favoured = favour_new && first_room != i32::from(LAIR_ROOM_ID);
            let favour = if favoured { FAVOURED_GENERATIONS } else { 0 };
            self.creature_spawn
                .favour
                .insert((player_id, creature_id), favour);
        }
    }

    /// `PortalCreatureChoice.canChooseCreature` (без изменения состояния).
    fn can_choose_creature(&self, kwd: &KwdFile, player_id: u8, entrance_room_id: u8) -> bool {
        if self.free_lair_space(kwd, player_id) < 0 {
            return false;
        }
        self.available_creature_defs(kwd, player_id).iter().any(|def| {
            is_available_via(def, entrance_room_id) && self.is_attractable(kwd, def, player_id)
        })
    }

    /// `PortalCreatureChoice.chooseCreature`.
    fn choose_creature(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        entrance_room_id: u8,
        rng: &mut JavaRandom,
    ) -> Option<i16> {
        if self.free_lair_space(kwd, player_id) < 0 {
            return None;
        }
        self.update_attractable_types(kwd, player_id, true);
        // Веса кандидатов в порядке `getTypesAvailable`.
        let mut weights: Vec<(i16, f64)> = Vec::new();
        for def in self.available_creature_defs(kwd, player_id) {
            if !is_available_via(def, entrance_room_id)
                || !self.is_attractable(kwd, def, player_id)
            {
                continue;
            }
            let generations = self
                .creature_spawn
                .favour
                .get(&(player_id, def.creature_id))
                .copied()
                .unwrap_or(0);
            let multiplier = if generations == FAVOURED_GENERATIONS {
                FIRST_GENERATION_FAVOUR
            } else {
                f64::from(generations.max(1))
            };
            let divisor = self.penalty_divisor(player_id, def.creature_id);
            let weight =
                f64::from(self.creature_weight(kwd, def, player_id)) * multiplier / divisor;
            weights.push((def.creature_id, weight));
        }
        if weights.is_empty() {
            return None;
        }
        // Каждое поколение уменьшает благоволение и штраф.
        let player_favour: Vec<(u8, i16)> = self
            .creature_spawn
            .favour
            .iter()
            .filter(|(&(owner, _), &favour)| owner == player_id && favour > 0)
            .map(|(key, _)| *key)
            .collect();
        for key in player_favour {
            if let Some(favour) = self.creature_spawn.favour.get_mut(&key) {
                *favour -= 1;
            }
        }
        let mut to_remove: Vec<(u8, i16)> = Vec::new();
        for (&key, penalty) in self.creature_spawn.penalty.iter_mut() {
            if key.0 != player_id {
                continue;
            }
            if *penalty > 1 {
                *penalty -= 1;
            } else {
                to_remove.push(key);
            }
        }
        for key in to_remove {
            self.creature_spawn.penalty.remove(&key);
        }
        let total: f64 = weights.iter().map(|(_, weight)| weight).sum();
        if total == 0.0 {
            return None;
        }
        let roll = rng.next_double() * total;
        let mut cumulative = 0.0;
        let mut last = weights[weights.len() - 1].0;
        for (creature_id, weight) in &weights {
            cumulative += weight;
            last = *creature_id;
            if roll < cumulative {
                return Some(*creature_id);
            }
        }
        Some(last)
    }

    /// `PortalCreatureChoice.getPenaltyDivisor`: на первом поколении
    /// штрафа тип не приходит совсем (`+inf`).
    fn penalty_divisor(&self, player_id: u8, creature_id: i16) -> f64 {
        match self.creature_spawn.penalty.get(&(player_id, creature_id)) {
            Some(&penalty) if penalty == PENALTY_GENERATIONS => f64::INFINITY,
            Some(&penalty) => f64::from(penalty),
            None => 1.0,
        }
    }

    /// `PortalCreatureChoice.canChooseUniqueCreature`: проверка без
    /// потребления уникального существа (для `PortalPreparing`).
    fn can_choose_unique_creature(&self, kwd: &KwdFile, player_id: u8) -> bool {
        self.find_unique_creature(kwd, player_id).is_some()
    }

    /// `PortalCreatureChoice.chooseUniqueCreature`: вызванное схемой
    /// существо помечается у хранителя и больше за уровень не приходит.
    /// Пул уровня, требования притяжения и благоволение здесь не участвуют.
    fn choose_unique_creature(&mut self, kwd: &KwdFile, player_id: u8) -> Option<i16> {
        let creature_id = self.find_unique_creature(kwd, player_id)?;
        self.creature_spawn
            .unique_claimed
            .insert((player_id, creature_id));
        Some(creature_id)
    }

    /// Поиск первой (в порядке `UNIQUE_LAYOUTS`) построенной схемы,
    /// которую этот хранитель ещё не вызывал.
    fn find_unique_creature(&self, kwd: &KwdFile, player_id: u8) -> Option<i16> {
        if self.free_lair_space(kwd, player_id) < 0 {
            return None;
        }
        let mut room_types: Option<BTreeMap<(u16, u16), u8>> = None;
        for layout in UNIQUE_LAYOUTS {
            if self
                .creature_spawn
                .unique_claimed
                .contains(&(player_id, layout.creature_id))
            {
                continue;
            }
            let room_types = room_types.get_or_insert_with(|| self.all_room_types());
            if self.is_unique_layout_built(layout, player_id, room_types) {
                // `kwdFile.getCreature(id)` в Java — `creatures.get(id)`:
                // типа в каталоге может не быть, тогда схемы дальше в
                // этом вызове уже не проверяются и существо не помечается.
                return kwd
                    .creatures
                    .as_ref()
                    .and_then(|defs| defs.get(&layout.creature_id))
                    .map(|def| def.creature_id);
            }
        }
        None
    }

    /// Типы комнат по тайлам (`getRoomTypes` — комнаты зарегистрированных
    /// игроков, не только этого хранителя; L20: комнаты владельцев вне
    /// `players` в карту не входят, как контроллеров комнат у них нет).
    fn all_room_types(&self) -> BTreeMap<(u16, u16), u8> {
        let mut room_types = BTreeMap::new();
        for room in &self.rooms {
            if room.destroyed || !self.players.contains(&room.owner_id) {
                continue;
            }
            for &coordinate in &room.coordinates {
                room_types.insert(coordinate, room.room_id);
            }
        }
        room_types
    }

    /// `PortalCreatureChoice.isLayoutBuilt`: у хранителя есть комната
    /// типа схемы точного размера, и узор от её левого верхнего угла
    /// совпадает с типами комнат на карте.
    fn is_unique_layout_built(
        &self,
        layout: &UniqueLayout,
        player_id: u8,
        room_types: &BTreeMap<(u16, u16), u8>,
    ) -> bool {
        self.rooms
            .iter()
            .filter(|room| {
                !room.destroyed
                    && room.owner_id == player_id
                    && room.room_id == layout.room_id
                    && room.coordinates.len() == layout.room_size
            })
            .any(|room| is_unique_layout_at(layout, &room.coordinates, room_types))
    }
}

/// `PortalCreatureChoice.isLayoutAt`: узор против типов комнат от
/// левого верхнего угла (минимальные x/y) центральной комнаты.
fn is_unique_layout_at(
    layout: &UniqueLayout,
    coordinates: &[(u16, u16)],
    room_types: &BTreeMap<(u16, u16), u8>,
) -> bool {
    let Some(left) = coordinates.iter().map(|point| point.0).min() else {
        return false;
    };
    let Some(top) = coordinates.iter().map(|point| point.1).min() else {
        return false;
    };
    let (rows, columns) = layout.pattern.dimensions();
    for row in 0..rows {
        for column in 0..columns {
            let (Ok(x), Ok(y)) = (
                u16::try_from(i32::from(left) + column as i32),
                u16::try_from(i32::from(top) + row as i32),
            ) else {
                return false;
            };
            if room_types.get(&(x, y)) != Some(&layout.pattern.at(row, column)) {
                return false;
            }
        }
    }
    true
}



/// `PortalCreatureChoice.isAvailableVia`.
fn is_available_via(def: &Creature, entrance_room_id: u8) -> bool {
    match entrance_room_id {
        PORTAL_ROOM_ID => def.has_flag(creature_flag::AVAILABLE_VIA_PORTAL),
        HERO_PORTAL_ROOM_ID => def
            .flags2
            .is_some_and(|flags| flags & creature_flag2::AVAILABLE_VIA_HERO_PORTAL != 0),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::Room;
    use crate::world::AiState;
    use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
    use ok_assets::kwd::creatures::{animation_type, offset_type, Attraction, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{Availability, CreaturePool, MiscVariable, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;

    fn creature(id: i16, flags: u32, first: Attraction) -> Creature {
        Creature {
            creature_id: id,
            flags,
            lair_object_id: 21,
            attractions: [first, Attraction::default()],
            attributes: CreatureAttributes {
                width: 0.75,
                hp: 100,
                speed: 2.0,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        }
    }

    fn fixture(training: bool) -> (KwdFile, World) {
        let room_attraction = |room_id: u8, room_size: u8| Attraction {
            r#type: AttractionType::Room,
            room_id: Some(room_id),
            room_size: Some(room_size),
            amount: None,
        };
        let mut creatures: BTreeMap<i16, Creature> = BTreeMap::new();
        creatures.insert(
            1,
            creature(1, creature_flag::IS_WORKER | creature_flag::IS_EVIL, Attraction::default()),
        );
        creatures.insert(
            2,
            creature(2, creature_flag::AVAILABLE_VIA_PORTAL, room_attraction(2, 1)),
        );
        creatures.insert(
            3,
            creature(3, creature_flag::AVAILABLE_VIA_PORTAL, room_attraction(7, 2)),
        );
        let mut pool: BTreeMap<i32, CreaturePool> = BTreeMap::new();
        if training {
            pool.insert(3, CreaturePool { creature_id: 3, value: 5, player_id: 3 });
        } else {
            pool.insert(2, CreaturePool { creature_id: 2, value: 5, player_id: 3 });
        }
        let mut availabilities = vec![
            Availability { r#type: 2, player_id: 3, type_id: 1, value: 3 },
            Availability { r#type: 2, player_id: 3, type_id: 2, value: 3 },
        ];
        if training {
            availabilities.push(Availability { r#type: 2, player_id: 3, type_id: 3, value: 3 });
        }
        let misc = |id: i32, value: f32| {
            (
                id,
                MiscVariable { variable_id: id, value, unknown1: 0, unknown2: 0 },
            )
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 9,
                tiles: (0..9)
                    .flat_map(|y| {
                        (0..12).map(move |x| {
                            let terrain_id = if (1..=5).contains(&x) && (1..=5).contains(&y) {
                                5 // сердце 5x5
                            } else if (7..=9).contains(&x) && (1..=3).contains(&y) {
                                3 // портал 3x3
                            } else if (7..=9).contains(&x) && (5..=8).contains(&y) {
                                2 // логово 3x4
                            } else if (1..=3).contains(&x) && (6..=8).contains(&y) {
                                7 // тренировка 3x3
                            } else {
                                1
                            };
                            Tile {
                                terrain_id,
                                player_id: OWNER,
                                bridge: BridgeTerrainType::None,
                                unknown: 0,
                            }
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, 0),
                    (2, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (3, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (5, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (7, terrain_flag::ROOM | terrain_flag::OWNABLE),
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
                    Room { room_id: 2, terrain_id: 2, ..Room::default() },
                    Room {
                        room_id: 3,
                        terrain_id: 3,
                        tile_construction: TileConstruction::ThreeByThree,
                        ..Room::default()
                    },
                    Room {
                        room_id: 5,
                        terrain_id: 5,
                        tile_construction: TileConstruction::FiveByFiveRotated,
                        ..Room::default()
                    },
                    Room {
                        room_id: 7,
                        terrain_id: 7,
                        flags: ok_assets::kwd::catalog::room_flag::SPECIAL_TILES,
                        objects: [30, 0, 0, 0, 0, 0, 0, 0],
                        ..Room::default()
                    },
                ]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(creatures),
            vars: Variables {
                variables: [
                    misc(MiscType::EntranceGenerationSpeedSeconds.value(), 10.0),
                    misc(MiscType::MinimumImpThreshold.value(), 2.0),
                    misc(MiscType::TimeBeforeFreeImpGeneratedSeconds.value(), 30.0),
                    misc(MiscType::CreaturesSupportedByFirstPortal.value(), 5.0),
                    misc(MiscType::CreaturesSupportedPerAdditionalPortal.value(), 5.0),
                ]
                .into_iter()
                .collect(),
                creature_pools: [(3, pool)].into_iter().collect(),
                availabilities,
                ..Variables::default()
            },
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 3,
                    pos_y: 3,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    fn count(world: &World, creature_id: i16) -> usize {
        world
            .creatures
            .iter()
            .filter(|c| !c.removed && c.creature_id == creature_id)
            .count()
    }

    #[test]
    fn free_imp_after_cooldown() {
        let (kwd, mut world) = fixture(false);
        let mut rng = JavaRandom::new(1);
        world.game_time = 29.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 1), 1, "до срока беса нет");
        world.game_time = 30.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 1), 2, "Сердце дало беса на месте (1,1)");
        let imp = world
            .creatures
            .iter()
            .rfind(|c| !c.removed && c.creature_id == 1)
            .expect("imp");
        assert_eq!(imp.pose.position, [1.0, 1.0]);
        // `spawnFreeImp` — `SpawnType.PLACE`: бес Сердца не входит.
        assert_eq!(imp.ai_state, None, "бес Сердца — PLACE, без входа");
    }

    #[test]
    fn portal_spawns_with_growing_cooldown() {
        let (kwd, mut world) = fixture(false);
        let mut rng = JavaRandom::new(1);
        world.game_time = 0.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 0);
        // Цикл 0: скорость 10 + 0².
        world.game_time = 10.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 1);
        let keeper = world.keeper(OWNER).expect("keeper");
        assert_eq!(keeper.attracted_creatures(), 1);
        assert_eq!(keeper.portal_creature_capacity(), 5);
        // Цикл 1: 10 + 1² = 11 → следующий на t=21, не раньше.
        world.game_time = 20.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 1);
        world.game_time = 21.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 2);
    }

    #[test]
    fn portal_spawn_enters_dungeon() {
        let (kwd, mut world) = fixture(false);
        let mut rng = JavaRandom::new(1);
        world.game_time = 0.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        world.game_time = 10.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 1);
        let spawned = world
            .creatures
            .iter()
            .rfind(|c| c.creature_id == 2)
            .expect("портальник");
        // `evaluatePortalSpawn` — `SpawnType.ENTRANCE`: `ENTERING_DUNGEON`
        // (автомат и запись) в центре портала (8, 2) с момента спавна.
        assert_eq!(spawned.ai_state, Some(AiState::EnteringDungeon));
        assert_eq!(spawned.recorded_state, Some(AiState::EnteringDungeon));
        assert_eq!(spawned.state_started_at, 10.0);
        assert_eq!(spawned.pose.position, [8.0, 2.0]);
        assert!(spawned.portal_attracted);
    }

    #[test]
    fn entrance_completes_with_portal_offset_then_idle() {
        let (mut kwd, mut world) = fixture(false);
        // `ENTRANCE`: 30 кадров / 10 fps = 3 с; сдвиг портала (0.5, -0.25).
        {
            let def = kwd
                .creatures
                .as_mut()
                .expect("creatures")
                .get_mut(&2)
                .expect("creature 2");
            def.animations.insert(
                animation_type::ENTRANCE,
                Some(ArtResource {
                    name: "entrance-fixture".into(),
                    flags: 0,
                    type_raw: 0,
                    r#type: Some(ArtResourceType::AnimatingMesh),
                    sometimes_one: 0,
                    start_af: None,
                    end_af: None,
                    unknown_n: None,
                    data: ArtResourceData::AnimatingMesh {
                        frames: 30,
                        fps: 10,
                        start_dist: 0,
                        end_dist: 0,
                    },
                }),
            );
            def.animation_offsets[offset_type::PORTAL_ENTRANCE as usize] = [0.5, -0.25, 0.0];
        }
        world.game_time = 5.0;
        let id = world
            .spawn_creature(&kwd, 2, OWNER, [8.0, 2.0], 1, SpawnKind::Entrance)
            .expect("spawn");
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::EnteringDungeon));
        let mut rng = JavaRandom::new(1);
        // Ровно 3 с: `isStateTimeExceeded` — строго меньше прошедшего.
        world.tick_researcher(&kwd, id, 8.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::EnteringDungeon));
        assert_eq!(world.creatures[id.0].pose.position, [8.0, 2.0]);
        // Срок истёк: сдвиг на `PORTAL_ENTRANCE` применён, состояние ушло.
        world.tick_researcher(&kwd, id, 8.5, 1.0 / 30.0, &mut rng);
        let creature = &world.creatures[id.0];
        assert_ne!(creature.ai_state, Some(AiState::EnteringDungeon));
        assert_eq!(creature.recorded_state, creature.ai_state);
        assert_eq!(creature.pose.position, [8.5, 1.75]);
    }

    #[test]
    fn hunger_counts_from_each_creatures_own_spawn_time() {
        let (mut kwd, _) = fixture(false);
        let def = kwd.creatures.as_mut().unwrap().get_mut(&1).unwrap();
        def.attributes.hunger_fill = 2;
        def.attributes.hunger_rate = 30.0;
        let mut world = World::new(&kwd, &[OWNER]).expect("world");
        let placed = crate::world::WorldCreatureId(0); // The single keeper creature placed by the fixture.
        assert_eq!(world.creatures[placed.0].hunger().unwrap().last_eat_time, 0.0);

        world.game_time = 120.0;
        let recruit = world
            .spawn_creature(&kwd, 1, OWNER, [8.0, 2.0], 1, SpawnKind::Entrance)
            .expect("late recruit");
        // Java CreaturesController.loadCreature starts the clock at creation.
        // CreatureController.isHungry charges only full intervals since that instant.
        assert!(world.is_hungry(&kwd, placed, 120.0));
        assert_eq!(world.creatures[placed.0].hunger().unwrap().amount_needed, 8);
        assert!(!world.is_hungry(&kwd, recruit, 120.0));
        assert_eq!(world.creatures[recruit.0].hunger().unwrap().last_eat_time, 120.0);
        assert!(!world.is_hungry(&kwd, recruit, 149.0));
        assert!(world.is_hungry(&kwd, recruit, 150.0));
        let hunger = world.creatures[recruit.0].hunger().unwrap();
        assert_eq!((hunger.last_eat_time, hunger.amount_needed), (150.0, 2));
    }

    #[test]
    fn place_spawn_has_no_ai_and_conjure_falls() {
        let (kwd, mut world) = fixture(false);
        world.game_time = 0.0;
        let placed = world
            .spawn_creature(&kwd, 2, OWNER, [4.0, 4.0], 1, SpawnKind::Place)
            .expect("spawn");
        assert_eq!(world.creatures[placed.0].ai_state, None);
        assert!(!world.creatures[placed.0].falling);
        let mut rng = JavaRandom::new(1);
        world.tick_researcher(&kwd, placed, 0.0, 1.0 / 30.0, &mut rng);
        assert_ne!(
            world.creatures[placed.0].ai_state,
            Some(AiState::EnteringDungeon),
            "`PLACE` не входит (`IDLE` со следующего такта)"
        );

        // `CONJURE` (`receiveImps`/`CreateCreature`): в Java нет
        // `CreatureAi` — падение `CONJURED` с `DROP_HEIGHT`, не вход.
        let conjured = world
            .spawn_creature(&kwd, 1, OWNER, [4.0, 4.0], 1, SpawnKind::Conjure)
            .expect("spawn");
        let imp = &world.creatures[conjured.0];
        assert_eq!(imp.ai_state, None);
        assert!(imp.falling);
        assert_eq!(
            imp.fall.map(|fall| fall.fall_type),
            Some(super::super::creatures::FallType::Conjured)
        );
        assert_eq!(
            imp.fall.map(|fall| fall.height),
            Some(super::super::creatures::DROP_HEIGHT)
        );
    }

    #[test]
    fn portal_limit_stops_spawns() {
        let (kwd, mut world) = fixture(false);
        let mut rng = JavaRandom::new(7);
        world.game_time = 0.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        // Циклы: 10, +11=21, +14=35, +19=54, +26=80 → пять существ (лимит 5).
        for t in [10.0, 21.0, 35.0, 54.0, 80.0] {
            world.game_time = t;
            world.tick_creature_spawn(&kwd, &mut rng);
        }
        assert_eq!(count(&world, 2), 5);
        // Лимит достигнут: цикл на t=80+35=115 проходит, существо не приходит.
        world.game_time = 115.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 5);
    }

    #[test]
    fn favour_boosts_new_type_and_decays() {
        let (kwd, mut world) = fixture(true);
        world.game_time = 0.0;
        let mut rng = JavaRandom::new(1);
        world.tick_creature_spawn(&kwd, &mut rng);
        // Тип 3 только что стал доступен: благоволение 10 поколений.
        world
            .creature_spawn
            .favour
            .insert((OWNER, 3), FAVOURED_GENERATIONS);
        for _ in 0..20 {
            world
                .creature_spawn
                .favour
                .insert((OWNER, 3), FAVOURED_GENERATIONS);
            let picked = world
                .choose_creature(&kwd, OWNER, PORTAL_ROOM_ID, &mut rng)
                .expect("кандидаты есть");
            assert_eq!(picked, 3, "первое поколение: вес ×200");
            assert_eq!(world.creature_spawn.favour[&(OWNER, 3)], 9);
        }
    }

    #[test]
    fn penalty_blocks_type_for_one_generation() {
        let (kwd, mut world) = fixture(false);
        world.game_time = 0.0;
        let mut rng = JavaRandom::new(1);
        world.tick_creature_spawn(&kwd, &mut rng);
        world
            .creature_spawn
            .penalty
            .insert((OWNER, 2), PENALTY_GENERATIONS);
        assert_eq!(world.choose_creature(&kwd, OWNER, PORTAL_ROOM_ID, &mut rng), None);
        // Штраф уменьшился на поколение, несмотря на отказ.
        assert_eq!(world.creature_spawn.penalty[&(OWNER, 2)], 9);
    }

    /// Комната схемы прямо в мире (вне карты фикстуры, как в Java-тесте).
    fn push_room(
        world: &mut World,
        room_id: u8,
        owner_id: u8,
        coordinates: &[(u16, u16)],
    ) {
        world.rooms.push(crate::world::RoomInstance {
            room_id,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: coordinates.to_vec(),
            owner_id,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
    }

    /// Схема существа 32 (`cornered(3, 2, 4)`) в углу (20, 20):
    /// логова по углам, укладочная — крестом.
    fn build_firefly_layout(world: &mut World, owner_id: u8) {
        for point in [(20, 20), (22, 20), (20, 22), (22, 22)] {
            push_room(world, 2, owner_id, &[point]);
        }
        push_room(
            world,
            4,
            owner_id,
            &[(21, 20), (20, 21), (21, 21), (22, 21), (21, 22)],
        );
    }

    /// Добавить определение уникального существа 32 в каталог фикстуры.
    fn add_unique32(kwd: &mut KwdFile) {
        kwd.creatures.as_mut().expect("creatures").insert(
            32,
            creature(
                32,
                creature_flag::IS_UNIQUE | creature_flag::AVAILABLE_VIA_PORTAL,
                Attraction::default(),
            ),
        );
    }

    #[test]
    fn unique_layout_level_gate_is_skirmish_and_multiplayer_only() {
        let (mut kwd, _world) = fixture(false);
        assert!(!is_unique_layout_level(&kwd), "кампания: без флагов — нет");
        kwd.level.as_mut().expect("level").lvl_flags = lev_flag::IS_SKIRMISH_LEVEL;
        assert!(is_unique_layout_level(&kwd));
        kwd.level.as_mut().expect("level").lvl_flags = lev_flag::IS_MULTIPLAYER_LEVEL;
        assert!(is_unique_layout_level(&kwd));
        kwd.level.as_mut().expect("level").lvl_flags = lev_flag::HEART_MAKES_GEM;
        assert!(!is_unique_layout_level(&kwd), "прочие флаги гейтом не являются");
    }

    #[test]
    fn unique_layout_calls_once_and_can_does_not_consume() {
        let (mut kwd, mut world) = fixture(false);
        add_unique32(&mut kwd);
        build_firefly_layout(&mut world, OWNER);

        assert!(world.can_choose_unique_creature(&kwd, OWNER));
        assert!(world.can_choose_unique_creature(&kwd, OWNER), "подготовка не потребляет");
        assert_eq!(world.choose_unique_creature(&kwd, OWNER), Some(32));
        assert_eq!(world.choose_unique_creature(&kwd, OWNER), None, "один раз за уровень");
        assert!(!world.can_choose_unique_creature(&kwd, OWNER));
        assert!(world
            .creature_spawn
            .unique_claimed
            .contains(&(OWNER, 32)));
    }

    #[test]
    fn unique_layout_incomplete_calls_nobody() {
        let (mut kwd, mut world) = fixture(false);
        add_unique32(&mut kwd);
        // Нет углового логова (22, 22) — схема не построена.
        for point in [(20, 20), (22, 20), (20, 22)] {
            push_room(&mut world, 2, OWNER, &[point]);
        }
        push_room(
            &mut world,
            4,
            OWNER,
            &[(21, 20), (20, 21), (21, 21), (22, 21), (21, 22)],
        );
        assert!(!world.can_choose_unique_creature(&kwd, OWNER));
        assert_eq!(world.choose_unique_creature(&kwd, OWNER), None);
    }

    #[test]
    fn unique_layout_needs_the_keepers_own_central_room() {
        let (mut kwd, mut world) = fixture(false);
        add_unique32(&mut kwd);
        // Вся схема чужая (игрок 9): типы комнат совпадут, но центральные
        // комнаты не свои — хранителю OWNER никто не приходит.
        build_firefly_layout(&mut world, 9);
        assert_eq!(world.choose_unique_creature(&kwd, OWNER), None);
        // L20: карта типов комнат строится только по зарегистрированным
        // игрокам (`players`); игрок 9 в фикстуре не зарегистрирован,
        // поэтому его комнаты в карту не входят и схема не находится.
        assert_eq!(world.choose_unique_creature(&kwd, 9), None);
        world.players.insert(9);
        assert_eq!(world.choose_unique_creature(&kwd, 9), Some(32));
    }

    #[test]
    fn portal_calls_unique_before_ordinary_creature() {
        let (mut kwd, mut world) = fixture(false);
        kwd.level.as_mut().expect("level").lvl_flags |= lev_flag::IS_SKIRMISH_LEVEL;
        add_unique32(&mut kwd);
        build_firefly_layout(&mut world, OWNER);
        let mut rng = JavaRandom::new(1);
        world.game_time = 0.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        // Цикл 0 как в обычном тесте портала: приходит уникальное, не тип 2.
        world.game_time = 10.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 32), 1);
        assert_eq!(count(&world, 2), 0);
        // Следующий цикл (10 + 1²): уникальное уже было, приходит обычное.
        world.game_time = 21.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 32), 1);
        assert_eq!(count(&world, 2), 1);
    }

    /// M10: `note_scripted_spawn` растит счётчик поколений портала
    /// (цикл длиннее на generated²), но часы не сбрасывает.
    #[test]
    fn scripted_spawn_notes_generation_without_resetting_clock() {
        let (kwd, mut world) = fixture(false);
        let portal_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == PORTAL_ROOM_ID)
            .expect("portal room") as u32;
        let mut rng = JavaRandom::new(1);
        world.game_time = 5.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        // Часы портала от создания (0.0); скриптовый спавн счётчик растит.
        world.note_scripted_spawn(portal_index);
        let state = world.creature_spawn.entrances.get(&portal_index).expect("state");
        assert_eq!(state.generated_count, 1);
        assert_eq!(state.last_spawn_time, 0.0, "часы не сброшены на момент спавна");
        // Цикл теперь 10 + 1² = 11 от 0.0: на t=10 существа нет, на t=11 есть.
        world.game_time = 10.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 0);
        world.game_time = 11.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 1);
    }

    // Pinned Java: PortalSpawnCooldownTest.closedPortalMatchesNativeLevelOneGenerationChecks
    // and failedScriptedCreationDoesNotCountOrRestartClock. Use TriggerSystem rather
    // than calling the bookkeeping helper: the old dispatcher silently discarded this event.
    #[test]
    fn mission_generated_creature_updates_only_the_successful_portal_cycle() {
        use crate::triggers_logic::TriggerSystem;
        use ok_assets::kwd::catalog::Player;
        use ok_assets::kwd::triggers::{action_type, Trigger, TriggerAction, TriggerCommon};

        for (creature_id, generated) in [(3u32, true), (99, false)] {
            for initial_scan in [false, true] {
                let (mut kwd, mut world) = fixture(false);
                kwd.players = Some([(OWNER, Player {
                    player_id: OWNER, trigger_id: 1, ..Player::default()
                })].into());
                kwd.triggers = Some(vec![Trigger::Action(TriggerAction {
                    common: TriggerCommon {
                        id: 1,
                        data: [("creatureId".to_owned(), creature_id), ("level".to_owned(), 1)].into(),
                        ..TriggerCommon::default()
                    },
                    action_type: action_type::GENERATE_CREATURE,
                })]);
                let mut rng = JavaRandom::new(1);
                if initial_scan {
                    world.tick_creature_spawn(&kwd, &mut rng);
                }
                world.game_time = 5.0;
                TriggerSystem::new().tick(&kwd, &mut world, 5.0, 1.0);
                assert_eq!(count(&world, 3), usize::from(generated));
                world.game_time = 10.0;
                world.tick_creature_spawn(&kwd, &mut rng);
                assert_eq!(count(&world, 2), usize::from(!generated), "tick at original deadline");
                world.game_time = 11.0;
                world.tick_creature_spawn(&kwd, &mut rng);
                assert_eq!(count(&world, 2), 1, "success adds one second, not a clock reset");
            }
        }
    }

    #[test]
    fn scripted_arrivals_follow_portal_acquisition_order_after_capture() {
        use crate::triggers_logic::TriggerSystem;
        use ok_assets::kwd::catalog::Player;
        use ok_assets::kwd::triggers::{action_type, Trigger, TriggerAction, TriggerCommon};

        let (mut kwd, _) = fixture(false);
        let terrain = kwd.rooms_by_terrain_id.as_ref().unwrap().iter()
            .find_map(|(&terrain, room)| (room.room_id == PORTAL_ROOM_ID).then_some(terrain)).unwrap();
        // Keep initial room creation ordered from left to right. The left
        // portal starts with another keeper and is the last capture.
        let map = kwd.map.as_mut().unwrap();
        let portal_cells: Vec<_> = map.tiles.iter().enumerate()
            .filter_map(|(i, cell)| (cell.terrain_id == terrain).then_some(i))
            .collect();
        assert!(!portal_cells.is_empty());
        let first_tile = portal_cells[0];
        let x1 = (first_tile % (map.width as usize)) as u16;
        let y1 = (first_tile / (map.width as usize)) as u16;
        for i in portal_cells { map.tiles[i].player_id = 4; }
        let x2 = map.width as u16 - 3;
        let y2 = map.height as u16 - 3;
        for y in y2..y2 + 3 {
            for x in x2..x2 + 3 {
                let tile = &mut map.tiles[usize::from(y) * (map.width as usize) + usize::from(x)];
                tile.terrain_id = terrain;
                tile.player_id = OWNER;
            }
        }
        kwd.players = Some([(OWNER, Player { player_id: OWNER, trigger_id: 1, ..Player::default() })].into());
        kwd.triggers = Some(vec![Trigger::Action(TriggerAction {
            common: TriggerCommon {
                id: 1, data: [("creatureId".to_owned(), 3), ("level".to_owned(), 1)].into(),
                ..TriggerCommon::default()
            },
            action_type: action_type::GENERATE_CREATURE,
        })]);
        let mut world = World::new(&kwd, &[OWNER, 4]).unwrap();
        let earlier_slot = world.tile(x1, y1).unwrap().room_id.unwrap();
        let owned_first = world.tile(x2, y2).unwrap().room_id.unwrap();
        assert!(earlier_slot < owned_first);
        assert_eq!(world.first_scripted_portal(OWNER).unwrap().0, owned_first);
        world.transfer_room(&kwd, earlier_slot, OWNER);
        assert_eq!(world.first_scripted_portal(OWNER).unwrap().0, owned_first);
        TriggerSystem::new().tick(&kwd, &mut world, 5.0, 1.0);
        assert!(world.creatures().any(|(_, creature)|
            creature.creature_id == 3 && creature.pose.position == [f32::from(x2 + 1), f32::from(y2 + 1)]));
        assert_eq!(world.creature_spawn.entrances.get(&owned_first).unwrap().generated_count, 1);
        assert_eq!(world.creature_spawn.entrances.get(&earlier_slot).unwrap().generated_count, 0);

        world.transfer_room(&kwd, owned_first, 4);
        assert_eq!(world.first_scripted_portal(OWNER).unwrap().0, earlier_slot);
    }

    #[test]
    fn recapture_between_scans_restarts_only_that_portal_clock() {
        let (kwd, mut world) = fixture(false);
        let portal = world.rooms.iter().position(|room| room.room_id == PORTAL_ROOM_ID).unwrap() as u32;
        let mut rng = JavaRandom::new(1);
        world.tick_creature_spawn(&kwd, &mut rng);
        world.game_time = 4.0;
        world.transfer_room(&kwd, portal, 4);
        world.game_time = 5.0;
        world.transfer_room(&kwd, portal, OWNER);
        world.game_time = 14.75;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 0);
        world.game_time = 15.0;
        world.tick_creature_spawn(&kwd, &mut rng);
        assert_eq!(count(&world, 2), 1);
    }

    #[test]
    fn no_lair_space_blocks_choice() {
        let (kwd, mut world) = fixture(false);
        // Помечаем всех существ без кроватей и убираем логово из мира:
        // свободного места нет (0 логова − существа без кровати).
        for room in &mut world.rooms {
            if room.room_id == LAIR_ROOM_ID {
                room.destroyed = true;
            }
        }
        world.game_time = 0.0;
        let mut rng = JavaRandom::new(1);
        world.tick_creature_spawn(&kwd, &mut rng);
        assert!(world.free_lair_space(&kwd, OWNER) < 0);
        assert_eq!(world.choose_creature(&kwd, OWNER, PORTAL_ROOM_ID, &mut rng), None);
    }
}
