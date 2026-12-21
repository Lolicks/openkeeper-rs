//! Инкубатор и куры: `HatcheryController`, `ChickenGenerator`,
//! `ChickenSpawnSystem` и появление яиц через `ObjectsController.spawnChicken`/
//! `spawnFreerangeChicken` (OpenKeeper, GPL-3.0-or-later).
//!
//! Перенесено как в Java, включая странности оригинала:
//! - часы системы — сумма `tpf` (float) в double, а `ChickenGenerator` комнаты
//!   на старте получает время таймера игры (0): часы разные, но на старте уровня
//!   совпадают;
//! - яйцо в комнате записывается в `RoomFoodControl` по точке начала матрицы
//!   комнаты, а не по своему тайлу (на ёмкость это не влияет);
//! - вольное яйцо не еда (`Food` есть только у курицы), поэтому до вылупления
//!   не входит в счёт `MAX_FREE_RANGE_CHICKENS_PER_PLAYER`;
//! - `break` в обходе начальных комнат безвреден: комнаты сгруппированы по типу;
//! - при захвате инкубатора новый `ChickenGenerator` сбрасывает таймер
//!   (`HatcheryController.captured`): в Rust смена владельца комнаты
//!   замечается на ближайшем `tick_chicken_spawn`, результат тот же;
//! - вольные куры умирают через `OBJECT_TIME_TO_LIVE` (60 с) от `DecaySystem`;
//!   объект без `Health` удаляется сразу, с `Health` — тоже (в Java урон
//!   `maxHealth * 2` обрабатывается `HealthSystem` в том же такте).
//!
//! Расхождения порядка: Java обходит инкубаторы в порядке `HashMap`/`HashSet`
//! контроллеров, а курятники — в порядке `HashSet<EntityId>`; здесь — по
//! владельцу и номеру комнаты, курятники — в порядке создания. Это совпадает
//! с Java, пока номера сущностей курятников меньше ёмкости `HashSet` (16).
//!
//! ИИ кур — `ChickenAiSystem`, `ChickenController` и `ChickenState`: яйцо
//! вылупляется за время анимаций `Egg-Hatch_Start` и `Egg-Hatch_End`, при выходе
//! из `HATCHING_END` становится курицей (`transformToChicken`: та же сущность,
//! объект 9), затем курица бродит до случайного тайла в радиусе 3 (в комнате,
//! если она в инвентаре инкубатора) и клюёт два круга анимации `Chicken-Eat`.
//! Руление — общий `MovementSystem` (`Steering`), как у существ.
//! Состояние вида (`ObjectViewState.animState`) не переносится: на логику
//! оно не влияет.

use std::collections::BTreeMap;

use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use ok_assets::kwd::art::{ArtResource, ArtResourceData};
use ok_assets::kwd::catalog::object_flag;
use ok_assets::kwd::terrain::terrain_flag;

use super::{HandObject, World, WorldObject, WorldObjectId};
use crate::movement::{max_speed, position_tile, Ground, Pose, Route, Steering};
use crate::navigation::{JavaRandom, Navigable, PathFinder};

/// `ObjectsController.OBJECT_TIME_TO_LIVE`: срок жизни вольной курицы.
pub const OBJECT_TIME_TO_LIVE: f64 = 60.0;
/// room id Инкубатора (`HatcheryController`).
pub const HATCHERY_ROOM_ID: u8 = 4;
/// `ObjectsController.OBJECT_EGG_ID`.
pub const OBJECT_EGG_ID: u8 = 47;
/// `ObjectsController.OBJECT_CHICKEN_ID`.
pub const OBJECT_CHICKEN_ID: u8 = 9;
/// Радиус `ChickenController.navigateToRandomPoint`.
const WANDER_RADIUS: u16 = 3;
/// `ChickenSpawnSystem.SMALL_TILE_VALUES`.
const SMALL_TILE_VALUES: [i32; 3] = [15, 13, 12];

/// Компонент `ChickenGenerator` комнаты и её `RoomFoodControl`.
#[derive(Debug, Clone)]
pub struct Hatchery {
    /// `ChickenGenerator.lastSpawnTime`.
    pub last_spawn_time: f64,
    /// `ChickenGenerator.spawned`.
    pub spawned: bool,
    /// Владелец комнаты на прошлом такте: смена означает захват и сброс
    /// `ChickenGenerator` (`HatcheryController.captured`).
    pub owner_id: u8,
    /// `RoomFoodControl.getCurrentCapacity`.
    pub used_capacity: i32,
    /// Вместимость на момент регистрации (`Storage.maxCapacity` в Java
    /// считается конструктором контроллера и не пересчитывается каждый
    /// такт): число тайлов комнаты при постройке. Ставится
    /// `init_hatcheries`/`register_hatchery_room`; 0 — ещё не замёрзла
    /// (запись создана мебелью свежепостроенной комнаты в `keeper_ai.rs`).
    pub max_capacity: i32,
    /// Курятники (мебель пола с `ChickenGenerator`) в порядке создания.
    pub coops: Vec<WorldObjectId>,
}

/// `ChickenState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChickenState {
    HatchingStart,
    HatchingEnd,
    Wandering,
    Pecking,
}

/// Компоненты яйца/курицы: `ChickenAi`, `Stored`, `Decay`, `Navigation`
/// и состояние `ChickenController`/`MovementSystem`.
#[derive(Debug)]
pub struct Chicken {
    /// `ChickenAi.chickenState`.
    pub state: ChickenState,
    /// `ChickenAi.stateStartTime`.
    pub state_start: f64,
    /// Номер комнаты из `Stored`, если яйцо/курица в инвентаре инкубатора.
    pub stored_in: Option<u32>,
    /// `Decay.startTime` вольной курицы.
    pub decay_start: Option<f64>,
    /// Компонент `Navigation`.
    pub navigation: Option<Route>,
    /// `stateMachine.getCurrentState() != null`: контроллер уже вошёл в состояние.
    started: bool,
    steering: Option<Steering>,
}

/// Java keeps ChickenAi and Decay but removes Navigation and Position in hand.
#[derive(Clone, Copy, Debug)]
pub(super) struct ChickenInHand {
    state: ChickenState,
    state_start: f64,
    decay_start: Option<f64>,
}

/// `ChickenSpawnSystem.getCooldownByHatcherySize`.
pub fn cooldown_by_hatchery_size(tiles: usize) -> i32 {
    let tiles = i32::try_from(tiles).unwrap_or(i32::MAX);
    if !(1..20).contains(&tiles) {
        return 3;
    }
    if tiles <= 9 {
        return SMALL_TILE_VALUES[((tiles - 1) / 3) as usize];
    }
    (21 - tiles).max(4)
}

impl World {
    /// Инкубатор комнаты с данным номером.
    pub fn hatchery(&self, room_index: u32) -> Option<&Hatchery> {
        self.hatcheries.get(&room_index)
    }

    /// Яйца и куры с `ChickenAi` в порядке создания.
    pub fn chickens(&self) -> impl Iterator<Item = (WorldObjectId, &Chicken)> {
        self.chickens.iter().map(|(id, chicken)| (*id, chicken))
    }

    /// `HatcheryController` для каждой комнаты-инкубатора: `ChickenGenerator`
    /// с временем таймера на старте (0) и курятники из мебели пола.
    pub(super) fn init_hatcheries(&mut self, coops: BTreeMap<u32, Vec<WorldObjectId>>) {
        for (index, room) in self.rooms.iter().enumerate() {
            if room.room_id != HATCHERY_ROOM_ID {
                continue;
            }
            let index = index as u32;
            self.hatcheries.insert(
                index,
                Hatchery {
                    last_spawn_time: 0.0,
                    spawned: false,
                    owner_id: room.owner_id,
                    used_capacity: 0,
                    max_capacity: room.coordinates.len() as i32,
                    coops: coops.get(&index).cloned().unwrap_or_default(),
                },
            );
        }
    }

    /// Регистрация свежепостроенной (или перестроенной после частичного
    /// разрушения, `loadRoom` в Java) комнаты-инкубатора: запись
    /// `ChickenGenerator(gameTime)` создаётся, даже если мебель пола ещё
    /// не построена, а у уже существующей сбрасывается таймер и
    /// замораживается вместимость по текущим тайлам комнаты.
    /// Курятники не трогает: их добавляет построение мебели.
    pub(super) fn register_hatchery_room(&mut self, room_index: u32) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        if room.room_id != HATCHERY_ROOM_ID {
            return;
        }
        let now = self.game_time;
        let owner_id = room.owner_id;
        let hatchery = self.hatcheries.entry(room_index).or_insert_with(|| Hatchery {
            last_spawn_time: now,
            spawned: false,
            owner_id,
            used_capacity: 0,
            max_capacity: 0,
            coops: Vec::new(),
        });
        hatchery.last_spawn_time = now;
        hatchery.spawned = false;
        hatchery.owner_id = room.owner_id;
        hatchery.max_capacity = room.coordinates.len() as i32;
    }

    /// Remove Stored from a non-ChickenAi food without accidentally granting it chicken AI.
    pub(super) fn release_plain_food(&mut self, id: WorldObjectId) -> bool {
        let Some(room) = self.stored_plain_food.remove(&id) else { return false };
        if let Some(storage) = self.hatcheries.get_mut(&room) {
            storage.used_capacity -= 1;
        }
        true
    }

    /// `RoomFoodControl.destroy`: хранимые куры выпускаются — `Stored`
    /// снимается, и если у объекта есть флаг DIE_OVER_TIME_IF_NOT_IN_ROOM
    /// (`AbstractRoomObjectControl.addNoRoomDecay`), ставится распад от
    /// текущего времени игры. Сама запись хранилища снимает вызывающий.
    pub(super) fn free_hatchery_chickens(&mut self, kwd: &KwdFile, room_index: u32) {
        let now = self.game_time;
        let generic: Vec<_> = self.stored_plain_food.iter()
            .filter_map(|(&id, &room)| (room == room_index).then_some(id)).collect();
        for id in generic {
            self.release_plain_food(id);
            if self.object(id).and_then(|o| kwd.objects.as_ref()?.get(&o.object_id))
                .is_some_and(|d| d.has_flag(ok_assets::kwd::catalog::object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM)) {
                self.add_decay(id, now, OBJECT_TIME_TO_LIVE);
            }
        }
        let freed: Vec<WorldObjectId> = self
            .chickens
            .iter()
            .filter(|(_, chicken)| chicken.stored_in == Some(room_index))
            .map(|(id, _)| *id)
            .collect();
        for id in freed {
            let dies_over_time = self.object(id).is_some_and(|object| {
                kwd.objects
                    .as_ref()
                    .and_then(|objects| objects.get(&object.object_id))
                    .is_some_and(|def| {
                        def.flags & ok_assets::kwd::catalog::object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM != 0
                    })
            });
            if let Some(chicken) = self.chickens.get_mut(&id) {
                chicken.stored_in = None;
                if dies_over_time {
                    chicken.decay_start = Some(now);
                }
            }
        }
    }

    /// `ChickenSpawnSystem.processTick`: часы системы, счёт вольных кур
    /// по владельцам, затем `evaluateAndSpawnCreature` для каждого инкубатора
    /// игроков уровня.
    pub fn tick_chicken_spawn(&mut self, kwd: &KwdFile, game_time: f64, tpf: f32, rng: &mut JavaRandom) {
        self.tick_chicken_spawn_with_hand(kwd, game_time, tpf, rng, std::iter::empty());
    }

    pub(super) fn tick_chicken_spawn_with_hand<'a>(
        &mut self,
        kwd: &KwdFile,
        game_time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
        mut held_objects: impl Iterator<Item = &'a HandObject>,
    ) {
        // `DecaySystem` идёт раньше `ChickenSpawnSystem`: вольные куры
        // умирают до подсчёта лимита `MAX_FREE_RANGE_CHICKENS_PER_PLAYER`.
        self.tick_chicken_decay(kwd, game_time);
        // The Java ChickenSpawnSystem clock runs even before the first
        // hatchery is built. Its room clock is stamped at construction time.
        // `timeElapsed` системы: сумма `tpf` с её старта, отдельно от
        // `GameTimeController` (в Java это два разных счётчика, и
        // `lastSpawnTime` хранит именно этот).
        self.chicken_spawn_time += f64::from(tpf);
        if self.hatcheries.is_empty() {
            return;
        }
        let elapsed = self.chicken_spawn_time;
        let first_delay = self.level_variable(MiscType::ChickenGenerationTimePerHatchery.value());
        let max_free_range = self.level_variable(MiscType::MaxFreeRangeChickensPerPlayer.value());

        // Like Java's entity set, take one census for this pass. It is only
        // needed when a full hatchery is ready to spawn from a coop.
        let mut free_range = None;

        let mut order: Vec<(u8, u32)> = self
            .hatcheries
            .keys()
            .map(|&index| (self.rooms[index as usize].owner_id, index))
            .filter(|(owner, _)| self.players.contains(owner))
            .collect();
        order.sort_unstable();
        for (owner, index) in order {
            // `HatcheryController.captured`: новый владелец получает свежий
            // `ChickenGenerator` без задержки предыдущего хозяина.
            if self.hatcheries[&index].owner_id != owner {
                self.capture_hatchery(index, owner, elapsed);
            }
            let hatchery = &self.hatcheries[&index];
            let room = &self.rooms[index as usize];
            let cooldown = if hatchery.spawned { cooldown_by_hatchery_size(room.coordinates.len()) } else { first_delay };
            if elapsed - hatchery.last_spawn_time < f64::from(cooldown) {
                continue;
            }
            // `Storage.maxCapacity` контроллера: заморожена при регистрации
            // (`init_hatcheries`/`register_hatchery_room`), не по тайлам сейчас.
            let max_capacity = if hatchery.max_capacity > 0 {
                hatchery.max_capacity
            } else {
                room.coordinates.len() as i32
            };
            if hatchery.used_capacity < max_capacity {
                // getEntranceCoordinate: Utils.getRandomItem(List)
                let coordinates = &room.coordinates;
                let tile = if coordinates.len() == 1 {
                    coordinates[0]
                } else {
                    coordinates[rng.next_int(coordinates.len() as u32) as usize]
                };
                let position = [f32::from(tile.0), 0.0, f32::from(tile.1)];
                let egg = self.spawn_chicken(kwd, owner, position, game_time);
                // onSpawn: RoomFoodControl.addItem — Stored, ёмкость +1
                self.chickens.get_mut(&egg).expect("яйцо только что создано").stored_in = Some(index);
                let hatchery = self.hatcheries.get_mut(&index).expect("инкубатор");
                hatchery.used_capacity += 1;
                hatchery.last_spawn_time = elapsed;
                hatchery.spawned = true;
            } else if !hatchery.coops.is_empty()
                && max_free_range > 0
                && free_range
                    .get_or_insert_with(|| self.free_range_food_by_owner(kwd, &mut held_objects))
                    .get(&owner).copied().unwrap_or(0) < max_free_range
            {
                // Utils.getRandomItem(Collection) всегда тянет nextInt
                let coop = hatchery.coops[rng.next_int(hatchery.coops.len() as u32) as usize];
                let Some(position) = self.object(coop).map(|object| object.position) else { continue };
                let egg = self.spawn_chicken(kwd, owner, position, game_time);
                self.chickens.get_mut(&egg).expect("яйцо только что создано").decay_start = Some(game_time);
                let hatchery = self.hatcheries.get_mut(&index).expect("инкубатор");
                hatchery.last_spawn_time = elapsed;
                hatchery.spawned = true;
            }
        }
    }

    fn free_range_food_by_owner<'a>(
        &self,
        kwd: &KwdFile,
        held_objects: impl Iterator<Item = &'a HandObject>,
    ) -> BTreeMap<u8, i32> {
        let mut counts = BTreeMap::new();
        let Some(objects) = kwd.objects.as_ref() else { return counts };
        // Java's Food + Decay + Owner query does not require Position.
        // World objects and hand entries are disjoint; a held object's
        // owner is not necessarily the owner of the hand.
        let generic = self.objects().filter_map(|(_, object)| object.decay.is_some().then_some(object));
        let chicken = self.chickens.iter().filter_map(|(&id, state)| {
            if state.decay_start.is_none() {
                return None;
            }
            self.object(id).filter(|object| object.decay.is_none())
        });
        let held = held_objects.filter_map(|held| {
            (held.decay.is_some()
                || held.chicken.as_ref().is_some_and(|(_, state)| state.decay_start.is_some()))
                .then_some(&held.object)
        });
        for object in generic.chain(chicken).chain(held) {
            if objects.get(&object.object_id).is_some_and(|def| def.has_flag(object_flag::OBJECT_TYPE_FOOD)) {
                *counts.entry(object.owner_id).or_default() += 1;
            }
        }
        counts
    }

    /// `HatcheryController.captured`: `ChickenGenerator(gameTime)` —
    /// таймер нового владельца начинается заново, `spawned` сброшен.
    pub fn capture_hatchery(&mut self, room_index: u32, owner_id: u8, game_time: f64) -> bool {
        let Some(hatchery) = self.hatcheries.get_mut(&room_index) else {
            return false;
        };
        hatchery.last_spawn_time = game_time;
        hatchery.spawned = false;
        hatchery.owner_id = owner_id;
        true
    }

    /// `DecaySystem.processTick` для вольных кур: через `OBJECT_TIME_TO_LIVE`
    /// после `Decay(gameTime, OBJECT_TIME_TO_LIVE)` объект исчезает.
    ///
    /// TODO(decay): общий механизм теперь есть (`World::tick_decay` +
    /// `World::add_decay`), но у вольной курицы в Java ещё есть `Stored`, а
    /// `setRoomStorageToItem` снимает `Decay` при помещении в комнату
    /// (`AbstractRoomObjectControl.java:235-237`). Для переноса нужно
    /// отвязать `decay_start` от `stored_in` (поле `RoomFoodControl`); пока
    /// поведение (и тесты `hatchery_parity`) сохраняются этим отдельным путём.
    pub fn tick_chicken_decay(&mut self, kwd: &KwdFile, game_time: f64) {
        let decayed: Vec<WorldObjectId> = self
            .chickens
            .iter()
            .filter_map(|(&id, chicken)| {
                let start = chicken.decay_start?;
                (game_time - start >= OBJECT_TIME_TO_LIVE).then_some(id)
            })
            .collect();
        for id in decayed {
            self.decay_chicken(kwd, id);
        }
    }

    /// `DecaySystem.decay`: при наличии `Health` Java ставит урон
    /// `maxHealth * 2` и `HealthSystem` удаляет объект в том же такте; без
    /// `Health` — `removeEntity` сразу. Итог одинаков, поэтому объект
    /// удаляется здесь же.
    fn decay_chicken(&mut self, kwd: &KwdFile, id: WorldObjectId) {
        self.remove_chicken(id);
        if let Some(object) = self.objects.get_mut(id.0).and_then(Option::take) {
            if let Some(point) = position_tile([object.position[0], object.position[2]]) {
                self.mark_dirty(kwd, point.0, point.1);
            }
        }
        self.invalidate_reachability();
    }

    /// `ObjectsController.spawnChicken`: яйцо и `ChickenAi(gameTime, HATCHING_START)`.
    fn spawn_chicken(
        &mut self,
        kwd: &KwdFile,
        owner_id: u8,
        position: [f32; 3],
        game_time: f64,
    ) -> WorldObjectId {
        let id = self.push_object(WorldObject {
            object_id: OBJECT_EGG_ID,
            owner_id,
            position,
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: super::object_health(kwd, OBJECT_EGG_ID),
            damage: 0,
            regeneration: super::object_regeneration(kwd, OBJECT_EGG_ID),
            regeneration_time: None,
            decay: None,
        });
        self.chickens.insert(
            id,
            Chicken {
                state: ChickenState::HatchingStart,
                state_start: game_time,
                stored_in: None,
                decay_start: None,
                navigation: None,
                started: false,
                steering: None,
            },
        );
        id
    }
}

/// `ChickenController.getAnimationTime`: кадры / частота одного круга.
fn animation_time(resource: Option<&ArtResource>) -> f64 {
    match resource.map(|resource| &resource.data) {
        Some(ArtResourceData::AnimatingMesh { frames, fps, .. }) => f64::from(*frames) / f64::from(*fps),
        _ => 0.0,
    }
}

impl World {
    /// `ChickenAiSystem.processTick`: контроллеры по возрастанию номера сущности,
    /// включая яйца, созданные в этом такте.
    pub(super) fn tick_chicken_ai(&mut self, kwd: &KwdFile, time: f64, rng: &mut JavaRandom) {
        let ids: Vec<WorldObjectId> = self.chickens.keys().copied().collect();
        for id in ids {
            self.tick_chicken(kwd, id, time, rng);
        }
    }

    /// `ChickenController.processTick`: `initState`, `stateMachine.update` и
    /// запись `ChickenAi` с временем входа, если состояние сменилось.
    fn tick_chicken(&mut self, kwd: &KwdFile, id: WorldObjectId, time: f64, rng: &mut JavaRandom) {
        let Some(chicken) = self.chickens.get_mut(&id) else { return };
        let recorded = chicken.state;
        if !chicken.started {
            chicken.started = true;
            self.enter_chicken_state(kwd, id, recorded, rng);
        }
        let chicken = &self.chickens[&id];
        let next = match chicken.state {
            ChickenState::HatchingStart if self.chicken_state_time_exceeded(kwd, chicken, time) => {
                Some(ChickenState::HatchingEnd)
            }
            ChickenState::HatchingEnd if self.chicken_state_time_exceeded(kwd, chicken, time) => {
                Some(ChickenState::Wandering)
            }
            ChickenState::Wandering if chicken.navigation.is_none() => Some(ChickenState::Pecking),
            ChickenState::Pecking if self.chicken_state_time_exceeded(kwd, chicken, time) => {
                Some(ChickenState::Wandering)
            }
            _ => None,
        };
        if let Some(next) = next {
            // DefaultStateMachine.changeState: exit старого, enter нового
            if recorded == ChickenState::HatchingEnd {
                self.grow_into_chicken(kwd, id);
            }
            let chicken = self.chickens.get_mut(&id).expect("курица");
            chicken.state = next;
            chicken.state_start = time;
            self.enter_chicken_state(kwd, id, next, rng);
        }
    }

    fn enter_chicken_state(&mut self, kwd: &KwdFile, id: WorldObjectId, state: ChickenState, rng: &mut JavaRandom) {
        if state == ChickenState::Wandering {
            self.navigate_chicken_to_random_point(kwd, id, rng);
        }
    }

    pub(super) fn take_chicken_for_hand(&mut self, id: WorldObjectId, decay_on_storage_release: bool) -> Option<ChickenInHand> {
        let chicken = self.chickens.remove(&id)?;
        if let Some(hatchery) = chicken.stored_in.and_then(|index| self.hatcheries.get_mut(&index)) {
            hatchery.used_capacity -= 1;
        }
        let decay_start = if chicken.stored_in.is_some() && decay_on_storage_release {
            Some(self.game_time)
        } else {
            chicken.decay_start
        };
        Some(ChickenInHand { state: chicken.state, state_start: chicken.state_start, decay_start })
    }

    pub(super) fn restore_chicken_from_hand(&mut self, id: WorldObjectId, saved: ChickenInHand) {
        self.chickens.insert(id, Chicken {
            state: saved.state,
            state_start: saved.state_start,
            stored_in: None,
            decay_start: saved.decay_start,
            navigation: None,
            started: false,
            steering: None,
        });
    }

    /// Курица исчезла (съедена): `removeFromRoomStrorage` — `RoomFoodControl.removeItem`
    /// уменьшает ёмкость инкубатора, в котором курица хранится, даже если
    /// она ушла с его тайлов. Контроллер ИИ снимается вместе с сущностью.
    pub(super) fn remove_chicken(&mut self, id: WorldObjectId) {
        self.release_plain_food(id);
        let Some(chicken) = self.chickens.remove(&id) else { return };
        if let Some(hatchery) = chicken.stored_in.and_then(|index| self.hatcheries.get_mut(&index)) {
            hatchery.used_capacity -= 1;
        }
    }

    /// `ChickenController.isStateTimeExceeded`: клевание длится два круга.
    fn chicken_state_time_exceeded(&self, kwd: &KwdFile, chicken: &Chicken, time: f64) -> bool {
        let objects = kwd.objects.as_ref();
        let egg = objects.and_then(|objects| objects.get(&OBJECT_EGG_ID));
        let hen = objects.and_then(|objects| objects.get(&OBJECT_CHICKEN_ID));
        let spent = time - chicken.state_start;
        match chicken.state {
            ChickenState::HatchingStart => spent >= animation_time(egg.and_then(|egg| egg.mesh_resource.as_ref())),
            ChickenState::HatchingEnd => spent >= animation_time(egg.and_then(|egg| egg.additional_resources.first())),
            ChickenState::Pecking => {
                spent >= animation_time(hen.and_then(|hen| hen.additional_resources.first())) * 2.0
            }
            ChickenState::Wandering => false,
        }
    }

    /// `ObjectsController.transformToChicken`: `loadObject` на той же сущности
    /// с объектом 9, тем же владельцем, позицией и поворотом. `Stored` и
    /// `Decay` остаются.
    fn grow_into_chicken(&mut self, _kwd: &KwdFile, id: WorldObjectId) {
        if let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) {
            object.object_id = OBJECT_CHICKEN_ID;
            object.additional_mesh = None;
        }
    }

    /// `ChickenController.navigateToRandomPoint` и `createNavigation`.
    /// Пути нет — Java только пишет предупреждение.
    fn navigate_chicken_to_random_point(&mut self, kwd: &KwdFile, id: WorldObjectId, rng: &mut JavaRandom) {
        let Some(object) = self.object(id) else { return };
        // Position, Mobile и Owner есть у яйца и у курицы
        let Some(start) = position_tile([object.position[0], object.position[2]]) else { return };
        let agent = Navigable { owner_id: object.owner_id, can_move_diagonally: true, ..Navigable::default() };
        let finder = PathFinder::new(self, kwd, agent);
        let destination = if self.chickens[&id].stored_in.is_some() {
            finder.find_random_tile_in_room(start, WANDER_RADIUS, rng)
        } else {
            finder.find_random_accessible_tile(start, WANDER_RADIUS, rng)
        };
        let Some(destination) = destination else { return };
        let Some(path) = finder.find_path(start, destination) else { return };
        let route = Route {
            target: destination,
            face: None,
            waypoints: path.points.iter().map(|&(x, y)| [f32::from(x), f32::from(y)]).collect(),
        };
        self.chickens.get_mut(&id).expect("курица").navigation = Some(route);
    }

    /// `MovementSystem` для кур: то же руление, что у существ, без замедления
    /// по здоровью (у кур нет `CreatureComponent`).
    pub fn tick_chicken_steering(&mut self, kwd: &KwdFile, tpf: f32) {
        for (&id, chicken) in &mut self.chickens {
            let Some(route) = chicken.navigation.as_ref() else {
                chicken.steering = None;
                continue;
            };
            let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) else { continue };
            let base_speed = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object.object_id))
                .map_or(0.0, |def| def.speed);
            if chicken.steering.as_ref().is_none_or(|s| s.target() != route.target) {
                chicken.steering = Steering::new(route, base_speed);
            }
            let mut pose = Pose { position: [object.position[0], object.position[2]], rotation: object.rotation };
            let ground = position_tile(pose.position)
                .filter(|&(x, z)| x < self.width && z < self.height)
                .and_then(|(x, z)| self.tiles.get(usize::from(z) * usize::from(self.width) + usize::from(x)))
                .map_or(Ground::Land, |tile| {
                    if Self::has_flag(kwd, tile.terrain_id, terrain_flag::WATER) {
                        Ground::Water
                    } else if Self::has_flag(kwd, tile.terrain_id, terrain_flag::LAVA) {
                        Ground::Lava
                    } else {
                        Ground::Land
                    }
                });
            let speed = max_speed(base_speed, None, false, false, ground);
            let moving = chicken.steering.as_mut().is_some_and(|s| s.step(&mut pose, speed, tpf));
            object.position[0] = pose.position[0];
            object.position[2] = pose.position[1];
            object.rotation = pose.rotation;
            if !moving {
                chicken.navigation = None;
                chicken.steering = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, Player, Room, TileConstruction};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;

    const ROCK: u8 = 1;
    const HATCH: u8 = 2;
    const COOP: u8 = 200;
    const PLAYER: u8 = 3;
    const OTHER: u8 = 4;

    #[test]
    fn cooldown_follows_hatchery_size() {
        let expected = [(0, 3), (1, 15), (3, 15), (4, 13), (6, 13), (7, 12), (9, 12), (10, 11), (17, 4), (19, 4), (20, 3), (40, 3)];
        for (tiles, cooldown) in expected {
            assert_eq!(cooldown_by_hatchery_size(tiles), cooldown, "{tiles} тайлов");
        }
    }

    fn bare_world() -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: ROCK,
                    player_id: PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(BTreeMap::from([(
                ROCK,
                Terrain {
                    terrain_id: ROCK,
                    flags: terrain_flag::SOLID,
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let world = World::new(&kwd, &[PLAYER]).unwrap();
        (kwd, world)
    }

    #[test]
    fn freely_dropped_chicken_keeps_its_identity_ai_and_original_decay() {
        use ok_assets::kwd::catalog::{object_flag, GameObject};

        let (mut kwd, _) = bare_world();
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&ROCK).unwrap().flags = terrain_flag::OWNABLE;
        kwd.objects = Some(BTreeMap::from([(
            OBJECT_CHICKEN_ID,
            GameObject {
                object_id: OBJECT_CHICKEN_ID,
                flags: object_flag::CAN_BE_PICKED_UP | object_flag::OBJECT_TYPE_FOOD
                    | object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM,
                hp: 10,
                ..GameObject::default()
            },
        )]));
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let chicken = world.spawn_chicken(&kwd, PLAYER, [0.0, 1.0, 0.0], 1.0);
        world.objects[chicken.0].as_mut().unwrap().object_id = OBJECT_CHICKEN_ID;
        let saved = world.chickens.get_mut(&chicken).unwrap();
        saved.state = ChickenState::Pecking;
        saved.state_start = 8.0;
        saved.decay_start = Some(2.0);

        world.game_time = 10.0;
        let held = world.take_hand_object_by_id(PLAYER, chicken).expect("pick up chicken");
        assert!(world.object(chicken).is_none());
        assert!(!world.chickens.contains_key(&chicken));
        let point = [0.25, 0.125];
        world.game_time = 12.0;
        assert!(world.drop_hand_object_at_position_for_player(&kwd, held, (0, 0), point, None, PLAYER));
        assert_eq!(world.object(chicken).unwrap().position, [point[0], super::super::FLOOR_HEIGHT, point[1]]);
        let restored = &world.chickens[&chicken];
        assert_eq!(restored.state, ChickenState::Pecking);
        assert_eq!(restored.state_start, 8.0);
        assert_eq!(restored.decay_start, Some(2.0));
        assert!(restored.navigation.is_none());
        world.game_time = 61.99;
        world.tick_chicken_decay(&kwd, 61.99);
        assert!(world.object(chicken).is_some());
        let held = world.take_hand_object_by_id(PLAYER, chicken).expect("pick up before deadline");
        // Java DecaySystem requires Position. Time elapses, but a held bird
        // is not in that system; restoring Position makes it eligible again.
        world.game_time = 62.1;
        world.tick_chicken_decay(&kwd, 62.1);
        assert!(world.drop_hand_object_at_position_for_player(&kwd, held, (0, 0), point, None, PLAYER));
        assert!(world.object(chicken).is_some());
        world.tick_chicken_decay(&kwd, 62.1);
        assert!(world.object(chicken).is_none());
    }

    #[test]
    fn placeable_chicken_returns_to_open_hatchery_storage() {
        use ok_assets::kwd::catalog::{object_flag, GameObject};

        let (mut kwd, mut world) = hatchery_world();
        kwd.objects.get_or_insert_with(BTreeMap::new).insert(OBJECT_CHICKEN_ID, GameObject {
            object_id: OBJECT_CHICKEN_ID,
            flags: object_flag::PLACEABLE | object_flag::OBJECT_TYPE_FOOD | object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM,
            ..GameObject::default()
        });
        let (&room, _) = world.hatcheries.iter().next().unwrap();
        let tile = world.rooms[room as usize].coordinates[0];
        let chicken = world.spawn_chicken(&kwd, PLAYER, [f32::from(tile.0), 1.0, f32::from(tile.1)], 1.0);
        world.objects[chicken.0].as_mut().unwrap().object_id = OBJECT_CHICKEN_ID;
        world.chickens.get_mut(&chicken).unwrap().decay_start = Some(2.0);
        let before = world.hatcheries[&room].used_capacity;
        world.tick_loose_objects(&kwd);
        world.tick_loose_objects(&kwd);
        assert_eq!(world.chickens[&chicken].stored_in, Some(room));
        assert_eq!(world.chickens[&chicken].decay_start, None);
        assert_eq!(world.hatcheries[&room].used_capacity, before + 1);
    }

    #[test]
    fn plain_placeable_food_counts_once_transfers_and_releases_without_chicken_ai() {
        use ok_assets::kwd::catalog::{object_flag, GameObject};
        const FOOD: u8 = 181;
        let (mut kwd, _) = hatchery_world();
        let flags = object_flag::PLACEABLE | object_flag::OBJECT_TYPE_FOOD
            | object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM | object_flag::CAN_BE_PICKED_UP;
        kwd.objects.get_or_insert_with(BTreeMap::new).insert(FOOD, GameObject {
            object_id: FOOD, flags, ..GameObject::default()
        });
        let mut world = World::new(&kwd, &[PLAYER, OTHER]).unwrap();
        let (&room, _) = world.hatcheries.iter().next().unwrap();
        let tile = world.rooms[room as usize].coordinates[0];
        let start = world.hatcheries[&room].used_capacity;
        let id = world.push_object(WorldObject {
            object_id: FOOD, owner_id: super::super::NEUTRAL_PLAYER_ID,
            position: [f32::from(tile.0), 1.0, f32::from(tile.1)], rotation: 0.0,
            additional_mesh: None, library_item: None, loose_gold: None, loose_gold_max: None,
            health: None, damage: 0, regeneration: 0, regeneration_time: None, decay: None,
        });
        world.add_decay(id, 0.0, 60.0);
        world.tick_loose_objects(&kwd);
        world.tick_loose_objects(&kwd);
        assert_eq!(world.stored_plain_food.get(&id), Some(&room));
        assert!(!world.chickens.contains_key(&id));
        assert_eq!(world.hatcheries[&room].used_capacity, start + 1);
        assert_eq!(world.object(id).unwrap().owner_id, PLAYER);
        assert!(!world.has_decay(id));
        world.capture_room_object_owners(room, OTHER);
        assert_eq!(world.object(id).unwrap().owner_id, OTHER);
        world.capture_room_object_owners(room, PLAYER);
        let held = world.take_hand_object_by_id(PLAYER, id).unwrap();
        assert!(held.decay.is_some());
        assert_eq!(world.hatcheries[&room].used_capacity, start);
        assert!(world.drop_hand_object_at_for_player(held, tile, PLAYER));
        world.tick_loose_objects(&kwd);
        let restored = world.stored_plain_food.iter().find_map(|(&id, &r)| (r == room).then_some(id)).unwrap();
        world.remove_room_instance(&kwd, room, &[]);
        assert!(world.has_decay(restored));
        assert!(world.stored_plain_food.is_empty());
    }

    /// E14: вольная курица/яйцо исчезает через `OBJECT_TIME_TO_LIVE` (60 с).
    #[test]
    fn free_range_chicken_dies_after_time_to_live() {
        let (kwd, mut world) = bare_world();
        let id = world.push_object(WorldObject {
            object_id: OBJECT_EGG_ID,
            owner_id: PLAYER,
            position: [0.0, 0.0, 0.0],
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
        world.chickens.insert(
            id,
            Chicken {
                state: ChickenState::HatchingStart,
                state_start: 0.0,
                stored_in: None,
                decay_start: Some(10.0),
                navigation: None,
                started: false,
                steering: None,
            },
        );

        world.tick_chicken_decay(&kwd, 69.9);
        assert!(world.object(id).is_some());
        world.tick_chicken_decay(&kwd, 70.0);
        assert!(world.object(id).is_none());
        assert_eq!(world.chickens().count(), 0);
    }

    fn hatchery_world() -> (KwdFile, World) {
        let room = Room {
            room_id: HATCHERY_ROOM_ID,
            name: "Hatchery".into(),
            terrain_id: HATCH,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND
                | room_flag::SPECIAL_TILES
                | room_flag::BUILDABLE,
            objects: [COOP, 0, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        let mut tiles = Vec::new();
        for y in 0..5 {
            for x in 0..5 {
                let terrain_id = if x == 0 || y == 0 || x == 4 || y == 4 { ROCK } else { HATCH };
                tiles.push(Tile {
                    terrain_id,
                    player_id: PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 5,
                height: 5,
                tiles,
            }),
            terrain_tiles: Some(BTreeMap::from([
                (
                    ROCK,
                    Terrain {
                        terrain_id: ROCK,
                        flags: terrain_flag::SOLID,
                        ..Default::default()
                    },
                ),
                (
                    HATCH,
                    Terrain {
                        terrain_id: HATCH,
                        flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                        ..Default::default()
                    },
                ),
            ])),
            rooms: Some(BTreeMap::from([(HATCHERY_ROOM_ID, room.clone())])),
            rooms_by_terrain_id: Some(BTreeMap::from([(HATCH, room)])),
            players: Some(BTreeMap::from([
                (
                    PLAYER,
                    Player {
                        player_id: PLAYER,
                        ..Default::default()
                    },
                ),
                (
                    OTHER,
                    Player {
                        player_id: OTHER,
                        ..Default::default()
                    },
                ),
            ])),
            ..Default::default()
        };
        let variable_id = MiscType::ChickenGenerationTimePerHatchery.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value: 100.0,
                ..Default::default()
            },
        );
        let world = World::new(&kwd, &[PLAYER, OTHER]).unwrap();
        (kwd, world)
    }

    fn full_hatchery_with_food() -> (KwdFile, World, u32) {
        use ok_assets::kwd::catalog::{object_flag, GameObject};
        use ok_assets::kwd::things::{ObjectThing, Thing};

        let (mut kwd, _) = hatchery_world();
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&ROCK).unwrap().flags = terrain_flag::OWNABLE;
        kwd.objects = Some(BTreeMap::from([
            (OBJECT_CHICKEN_ID, GameObject {
                object_id: OBJECT_CHICKEN_ID,
                flags: object_flag::OBJECT_TYPE_FOOD | object_flag::CAN_BE_PICKED_UP,
                ..GameObject::default()
            }),
            (PLAIN_FOOD, GameObject {
                object_id: PLAIN_FOOD,
                flags: object_flag::OBJECT_TYPE_FOOD | object_flag::CAN_BE_PICKED_UP,
                ..GameObject::default()
            }),
        ]));
        kwd.things = Some(vec![Thing::Object(ObjectThing {
            object_id: PLAIN_FOOD, player_id: PLAYER, pos_x: 0, pos_y: 1,
            ..ObjectThing::default()
        })]);
        for (variable, value) in [
            (MiscType::ChickenGenerationTimePerHatchery, 1.0),
            (MiscType::MaxFreeRangeChickensPerPlayer, 1.0),
        ] {
            let variable_id = variable.value();
            kwd.vars.variables.insert(variable_id, MiscVariable { variable_id, value, ..Default::default() });
        }
        let mut world = World::new(&kwd, &[PLAYER, OTHER]).unwrap();
        let room = world.tile(2, 2).unwrap().room_id.unwrap();
        let hatchery = world.hatcheries.get_mut(&room).unwrap();
        hatchery.used_capacity = hatchery.max_capacity;
        assert!(!hatchery.coops.is_empty());
        (kwd, world, room)
    }

    const PLAIN_FOOD: u8 = 181;

    #[test]
    fn held_free_range_chicken_occupies_spawn_cap_until_returned_to_decay() {
        use crate::level_simulation::{LevelSimulation, PlayerWorldAction};
        use crate::player_hand_input::{HandInput, PickTarget};
        use std::time::Duration;

        let (kwd, mut world, room) = full_hatchery_with_food();
        let chicken = world.spawn_chicken(&kwd, PLAYER, [0.0, 0.0, 0.0], 0.0);
        world.grow_into_chicken(&kwd, chicken);
        world.chickens.get_mut(&chicken).unwrap().decay_start = Some(0.0);
        let mut simulation = LevelSimulation::new(&world, 11);
        let hand = |input| PlayerWorldAction::Hand { player: PLAYER, input };
        simulation.queue_player_action(hand(HandInput::Pick(PickTarget::Object(chicken))));
        simulation.advance_to(&mut world, &kwd, Duration::from_secs(2), |_, _| {});
        let serial = simulation.hand_entries(PLAYER)[0].serial;
        assert!(world.object(chicken).is_none());
        assert!(!world.hatchery(room).unwrap().spawned, "held Food with Decay still fills the cap");

        simulation.advance_to(&mut world, &kwd, Duration::from_secs(61), |_, _| {});
        assert_eq!(simulation.hand_entries(PLAYER)[0].serial, serial, "no Position: no decay in hand");
        assert!(!world.hatchery(room).unwrap().spawned, "elapsed decay cannot free the cap while held");

        simulation.queue_player_action(hand(HandInput::Drop {
            serial, tile: (0, 0), point: [0.0, 0.0], on: None,
        }));
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(61_100), |_, _| {});
        assert!(simulation.hand_entries(PLAYER).is_empty());
        assert!(world.object(chicken).is_none(), "the previous decay timestamp still applies after drop");
        assert!(world.hatchery(room).unwrap().spawned, "the coop can now spawn a free-range egg");
        assert_eq!(world.chickens().count(), 1);
    }

    #[test]
    fn ordinary_food_with_decay_counts_on_map_and_in_hand_but_without_decay_does_not() {
        use crate::level_simulation::{LevelSimulation, PlayerWorldAction};
        use crate::player_hand_input::{HandInput, PickTarget};
        use std::time::Duration;

        let (kwd, mut world, room) = full_hatchery_with_food();
        let food = world.objects().find(|(_, o)| o.object_id == PLAIN_FOOD).unwrap().0;
        assert!(!world.chickens.contains_key(&food), "authored Food has no ChickenAi");
        world.add_decay(food, 0.0, 60.0);
        let mut simulation = LevelSimulation::new(&world, 13);
        simulation.advance_to(&mut world, &kwd, Duration::from_secs(2), |_, _| {});
        assert!(!world.hatchery(room).unwrap().spawned, "Food + Decay on the map fills the cap");

        simulation.queue_player_action(PlayerWorldAction::Hand {
            player: PLAYER, input: HandInput::Pick(PickTarget::Object(food)),
        });
        simulation.advance_to(&mut world, &kwd, Duration::from_secs(3), |_, _| {});
        assert_eq!(simulation.hand_entries(PLAYER).len(), 1);
        assert!(!world.hatchery(room).unwrap().spawned, "ordinary Food + Decay in hand fills it too");

        let (kwd, mut world, room) = full_hatchery_with_food();
        let food = world.objects().find(|(_, o)| o.object_id == PLAIN_FOOD).unwrap().0;
        let mut simulation = LevelSimulation::new(&world, 13);
        simulation.queue_player_action(PlayerWorldAction::Hand {
            player: PLAYER, input: HandInput::Pick(PickTarget::Object(food)),
        });
        simulation.advance_to(&mut world, &kwd, Duration::from_secs(2), |_, _| {});
        assert_eq!(simulation.hand_entries(PLAYER).len(), 1);
        assert!(world.hatchery(room).unwrap().spawned, "Food without Decay never fills the cap");
    }

    #[test]
    fn late_hatcheries_get_their_own_first_delay_not_the_time_before_construction() {
        let (mut kwd, _) = hatchery_world();
        const FLOOR: u8 = 42;
        kwd.terrain_tiles.as_mut().unwrap().insert(FLOOR, Terrain {
            terrain_id: FLOOR, flags: terrain_flag::OWNABLE, ..Terrain::default()
        });
        for tile in &mut kwd.map.as_mut().unwrap().tiles {
            if tile.terrain_id == HATCH { tile.terrain_id = FLOOR; }
        }
        kwd.vars.variables.get_mut(&MiscType::ChickenGenerationTimePerHatchery.value()).unwrap().value = 5.0;
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let mut rng = JavaRandom::new(21);
        let tick = |world: &mut World, rng: &mut JavaRandom| {
            world.game_time += 1.0;
            world.tick_chicken_spawn(&kwd, world.game_time, 1.0, rng);
        };
        let build = |world: &mut World, tile: (u16, u16)| {
            let def = &kwd.rooms.as_ref().unwrap()[&HATCHERY_ROOM_ID];
            world.build_room_tile(&kwd, tile.0, tile.1, def, PLAYER);
            world.tile(tile.0, tile.1).unwrap().room_id.unwrap()
        };
        assert!(world.hatcheries.is_empty());
        for _ in 0..120 { tick(&mut world, &mut rng); }
        let first = build(&mut world, (1, 1));
        for _ in 0..4 { tick(&mut world, &mut rng); }
        let second = build(&mut world, (3, 3));
        assert_ne!(first, second);
        assert_eq!(world.hatcheries[&first].used_capacity, 0);
        tick(&mut world, &mut rng);
        assert_eq!(world.hatcheries[&first].used_capacity, 1, "first hatchery: first egg at t=125");
        assert_eq!(world.hatcheries[&second].used_capacity, 0);
        for _ in 0..3 { tick(&mut world, &mut rng); }
        assert_eq!(world.hatcheries[&second].used_capacity, 0, "new room does not backfill old eggs");
        tick(&mut world, &mut rng);
        assert_eq!(world.hatcheries[&second].used_capacity, 1);
        assert_eq!(world.chickens().count(), 2);
    }

    /// E15: захват инкубатора сбрасывает `ChickenGenerator` нового владельца.
    #[test]
    fn captured_hatchery_resets_chicken_generator() {
        let (kwd, mut world) = hatchery_world();
        let room = world.tile(2, 2).unwrap().room_id.expect("инкубатор");
        {
            let hatchery = world.hatcheries.get_mut(&room).expect("инкубатор");
            hatchery.spawned = true;
            hatchery.last_spawn_time = 100.0;
        }

        world.transfer_room(&kwd, room, OTHER);
        world.tick_chicken_spawn(&kwd, 5.0, 0.0, &mut JavaRandom::new(0));

        let hatchery = world.hatchery(room).expect("инкубатор");
        assert_eq!(hatchery.owner_id, OTHER);
        assert!(!hatchery.spawned);
        // `captured` ставит `lastSpawnTime = gameTime`; часы спавна на старте 0.
        assert_eq!(hatchery.last_spawn_time, world.chicken_spawn_time);
    }

    /// M5: регистрация создаёт запись инкубатора даже без курятников и
    /// замораживает вместимость по числу тайлов комнаты.
    #[test]
    fn register_hatchery_room_creates_entry_and_freezes_capacity() {
        let (_kwd, mut world) = hatchery_world();
        let room = world.tile(2, 2).unwrap().room_id.expect("инкубатор");
        world.hatcheries.remove(&room);
        world.game_time = 12.5;

        world.register_hatchery_room(room);

        let hatchery = world.hatchery(room).expect("запись создана");
        assert_eq!(hatchery.last_spawn_time, 12.5);
        assert_eq!(hatchery.max_capacity, 9);
        assert!(hatchery.coops.is_empty());
        assert!(!hatchery.spawned);
    }

    /// M5: продажа инкубатора выпускает хранимых кур (`RoomFoodControl.destroy`):
    /// `Stored` снят, распад идёт от времени продажи.
    #[test]
    fn selling_hatchery_frees_stored_chickens_with_decay() {
        use ok_assets::kwd::catalog::{object_flag, GameObject};

        let (mut kwd, mut world) = hatchery_world();
        kwd.objects = Some(
            [(
                OBJECT_EGG_ID,
                GameObject {
                    object_id: OBJECT_EGG_ID,
                    flags: object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM,
                    ..GameObject::default()
                },
            )]
            .into(),
        );
        let room = world.tile(2, 2).unwrap().room_id.expect("инкубатор");
        let egg = world.push_object(WorldObject {
            object_id: OBJECT_EGG_ID,
            owner_id: PLAYER,
            position: [2.0, 0.0, 2.0],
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
        world.chickens.insert(
            egg,
            Chicken {
                state: ChickenState::HatchingStart,
                state_start: 0.0,
                stored_in: Some(room),
                decay_start: None,
                navigation: None,
                started: false,
                steering: None,
            },
        );
        world.game_time = 30.0;

        let sold = {
            let tiles: Vec<(i32, i32)> = world.rooms[room as usize]
                .coordinates
                .iter()
                .map(|&(x, y)| (i32::from(x), i32::from(y)))
                .collect();
            world.sell_tiles(&kwd, &tiles, PLAYER)
        };
        assert_eq!(sold.len(), 9, "инкубатор 3×3 продаётся целиком");

        assert!(world.hatchery(room).is_none());
        let chicken = &world.chickens[&egg];
        assert_eq!(chicken.stored_in, None);
        assert_eq!(chicken.decay_start, Some(30.0));
    }
}
