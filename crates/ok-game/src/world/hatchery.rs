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
//! - `break` в обходе начальных комнат безвреден: комнаты сгруппированы по типу.
//!
//! Расхождения порядка: Java обходит инкубаторы в порядке `HashMap`/`HashSet`
//! контроллеров, а курятники — в порядке `HashSet<EntityId>`; здесь — по
//! владельцу и номеру комнаты, курятники — в порядке создания. Это совпадает
//! с Java, пока номера сущностей курятников меньше ёмкости `HashSet` (16).
//! Гибель вольных кур (`DecaySystem`/`HealthSystem`) не перенесена.

use std::collections::BTreeMap;

use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{World, WorldObject, WorldObjectId};
use crate::navigation::JavaRandom;

/// room id Инкубатора (`HatcheryController`).
pub const HATCHERY_ROOM_ID: u8 = 4;
/// `ObjectsController.OBJECT_EGG_ID`.
pub const OBJECT_EGG_ID: u8 = 47;
/// `ChickenSpawnSystem.SMALL_TILE_VALUES`.
const SMALL_TILE_VALUES: [i32; 3] = [15, 13, 12];

/// Компонент `ChickenGenerator` комнаты и её `RoomFoodControl`.
#[derive(Debug, Clone)]
pub struct Hatchery {
    /// `ChickenGenerator.lastSpawnTime`.
    pub last_spawn_time: f64,
    /// `ChickenGenerator.spawned`.
    pub spawned: bool,
    /// `RoomFoodControl.getCurrentCapacity`.
    pub used_capacity: i32,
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

/// Компоненты яйца/курицы: `ChickenAi`, `Stored`, `Decay`.
#[derive(Debug, Clone)]
pub struct Chicken {
    /// `ChickenAi.chickenState`.
    pub state: ChickenState,
    /// `ChickenAi.stateStartTime`.
    pub state_start: f64,
    /// Номер комнаты из `Stored`, если яйцо/курица в инвентаре инкубатора.
    pub stored_in: Option<u32>,
    /// `Decay.startTime` вольной курицы.
    pub decay_start: Option<f64>,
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
                    used_capacity: 0,
                    coops: coops.get(&index).cloned().unwrap_or_default(),
                },
            );
        }
    }

    /// `ChickenSpawnSystem.processTick`: часы системы, счёт вольных кур
    /// по владельцам, затем `evaluateAndSpawnCreature` для каждого инкубатора
    /// игроков уровня.
    pub fn tick_chicken_spawn(&mut self, kwd: &KwdFile, game_time: f64, tpf: f32, rng: &mut JavaRandom) {
        if self.hatcheries.is_empty() {
            return;
        }
        self.chicken_spawn_time += f64::from(tpf);
        let elapsed = self.chicken_spawn_time;
        let first_delay = self.level_variable(MiscType::ChickenGenerationTimePerHatchery.value());
        let max_free_range = self.level_variable(MiscType::MaxFreeRangeChickensPerPlayer.value());

        // Сущности с Food + Decay + Owner
        let mut free_range: BTreeMap<u8, i32> = BTreeMap::new();
        for (&id, chicken) in &self.chickens {
            if chicken.decay_start.is_some() && self.is_food(kwd, id) {
                if let Some(object) = self.object(id) {
                    *free_range.entry(object.owner_id).or_default() += 1;
                }
            }
        }

        let mut order: Vec<(u8, u32)> = self
            .hatcheries
            .keys()
            .map(|&index| (self.rooms[index as usize].owner_id, index))
            .filter(|(owner, _)| self.players.contains(owner))
            .collect();
        order.sort_unstable();
        for (owner, index) in order {
            let hatchery = &self.hatcheries[&index];
            let room = &self.rooms[index as usize];
            let cooldown = if hatchery.spawned { cooldown_by_hatchery_size(room.coordinates.len()) } else { first_delay };
            if elapsed - hatchery.last_spawn_time < f64::from(cooldown) {
                continue;
            }
            let max_capacity = room.coordinates.len() as i32;
            if hatchery.used_capacity < max_capacity {
                // getEntranceCoordinate: Utils.getRandomItem(List)
                let coordinates = &room.coordinates;
                let tile = if coordinates.len() == 1 {
                    coordinates[0]
                } else {
                    coordinates[rng.next_int(coordinates.len() as u32) as usize]
                };
                let position = [f32::from(tile.0), 0.0, f32::from(tile.1)];
                let egg = self.spawn_chicken(owner, position, game_time);
                // onSpawn: RoomFoodControl.addItem — Stored, ёмкость +1
                self.chickens.get_mut(&egg).expect("яйцо только что создано").stored_in = Some(index);
                let hatchery = self.hatcheries.get_mut(&index).expect("инкубатор");
                hatchery.used_capacity += 1;
                hatchery.last_spawn_time = elapsed;
                hatchery.spawned = true;
            } else if free_range.get(&owner).copied().unwrap_or(0) < max_free_range && !hatchery.coops.is_empty() {
                // Utils.getRandomItem(Collection) всегда тянет nextInt
                let coop = hatchery.coops[rng.next_int(hatchery.coops.len() as u32) as usize];
                let Some(position) = self.object(coop).map(|object| object.position) else { continue };
                let egg = self.spawn_chicken(owner, position, game_time);
                self.chickens.get_mut(&egg).expect("яйцо только что создано").decay_start = Some(elapsed);
                let hatchery = self.hatcheries.get_mut(&index).expect("инкубатор");
                hatchery.last_spawn_time = elapsed;
                hatchery.spawned = true;
            }
        }
    }

    /// `ObjectsController.spawnChicken`: яйцо и `ChickenAi(gameTime, HATCHING_START)`.
    fn spawn_chicken(&mut self, owner_id: u8, position: [f32; 3], game_time: f64) -> WorldObjectId {
        let id = self.push_object(WorldObject {
            object_id: OBJECT_EGG_ID,
            owner_id,
            position,
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
        });
        self.chickens.insert(
            id,
            Chicken { state: ChickenState::HatchingStart, state_start: game_time, stored_in: None, decay_start: None },
        );
        id
    }
}

#[cfg(test)]
mod tests {
    use super::cooldown_by_hatchery_size;

    #[test]
    fn cooldown_follows_hatchery_size() {
        let expected = [(0, 3), (1, 15), (3, 15), (4, 13), (6, 13), (7, 12), (9, 12), (10, 11), (17, 4), (19, 4), (20, 3), (40, 3)];
        for (tiles, cooldown) in expected {
            assert_eq!(cooldown_by_hatchery_size(tiles), cooldown, "{tiles} тайлов");
        }
    }
}
