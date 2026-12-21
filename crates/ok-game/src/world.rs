//! Порт игрового мира: `MapData`, `MapTileController`, `MapController`,
//! `TileWork`, `RoomInstance`, `WallSection`
//! (`toniarts.openkeeper.game.map`, `game.controller`, `game.controller.map`).
//!
//! Этап 1: чистая логика без ECS (унификация с ECS — отдельный этап,
//! как и сетевые слушатели; события пока колбэки-замыкания).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use ok_assets::kwd::catalog::{object_flag, room_flag, Room, TileConstruction};
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::{BridgeTerrainType, KwdFile};

use crate::keeper::KEEPER1_ID;
use crate::movement::Health;
use crate::navigation::ReachabilityCache;
use crate::researchable::ResearchableType;

mod creatures;
mod hero_parties;
pub use creatures::{
    CreatureCondition, CreatureOrder, SpawnKind, Turncoat, WorldCreature, WorldCreatureId,
};
mod effects_tick;
mod events;
mod room_build;
pub use room_build::{RoomSelection, RoomSelectionKind};
mod text_parser;
pub use text_parser::{
    creature_activity_text_id, creature_activity_text_id_for_fields, creature_task_text_id,
    creature_tooltip_text_id, door_tooltip_text, map_tile_tooltip_text_id, object_tooltip_text_id,
    parse_map_tile_text, parse_room_text, trap_tooltip_text, CreatureTaskKind, DoorIconText,
    RoomCapacities, RoomIconText, RoomText, SpellIconText, TaskTooltip, TooltipText, TrapIconText,
};
pub use events::{
    GameEvent, GameEventEntity, GameEventType, GameEventListener, GameEventListenerRef,
    GeneratedEffect, PresentationEvents, ThingFlag,
};
mod graveyard;
mod defeat;
mod portal_gem;
pub use defeat::KeeperDefeated;
mod result;
pub use result::GameResult;
mod dig_work;
pub use dig_work::{DigWork, HaulWork};
mod disturbance;
mod doors;
pub use doors::{DoorViewState, WorldDoor, WorldDoorId};
mod experience;
mod hatchery;
mod health;
mod battles;
pub use battles::{Battle, BattleMember};
mod casino;
pub use casino::{CasinoBigWinner, CollectWork, GambleWork, PayOut};
mod creature_spawn;
mod manufacture;
pub use manufacture::{
    CrateComponent, ManufactureOrder, ManufactureWork, PlayerManufactureControl, WorkshopCrate,
    WorkshopStorage,
};
mod training;
pub use training::TrainWork;
mod decay;
pub use decay::{FlashControl, OBJECT_TIME_TO_LIVE};
mod slap;
pub use health::CreatureRecuperating;
pub use hatchery::{Chicken, ChickenState, Hatchery};
mod call_to_arms;
pub use call_to_arms::{WorldBanner, WorldBannerId, OBJECT_CALL_TO_ARMS_ID};
mod hunger;
pub use hunger::{CreatureHunger, EatWork};
mod lair;
pub use lair::{CreatureSleep, Lair, LairWork, LAIR_ROOM_ID};
pub mod fog;
mod spells;
pub use spells::{KeeperSpellCastFailure, KeeperSpellCursorInfo, KeeperSpellTarget, SpellEntity};
mod loose_gold;
mod mana;
pub(crate) mod map_info;
mod traps;
pub use traps::WorldTrap;
pub use specials::SPECIAL_LOCATE_HIDDEN_LAND;
mod shots;
pub use shots::{ShotSource, WorldShot, WorldShotVisual};
mod mood;
pub use mood::{
    CreatureMood, REASON_GENERAL, REASON_NO_FOOD, REASON_NO_LAIR, REASON_NO_PAY, REASON_NO_WORK,
    REASON_OTHER,
};
mod mood_work;
pub use mood_work::{MoodTask, MoodWork};
mod pay;
mod keeper_ai;
pub use keeper_ai::{KeeperAiState, KeeperAiTask};
mod keeper_ai_battles;
pub use keeper_ai_battles::KeeperAiEnemyState;
mod keeper_ai_creatures;
mod keeper_ai_traps;
mod pray;
pub use pray::PrayWork;
mod sacrifice;
mod specials;
mod prison;
pub use prison::PrisonStorage;
mod torture;
pub use torture::{CreatureTorturedInfo, KeeperInfo, TortureStorage, TortureWork};
mod treasury;
pub use treasury::Treasury;
pub use pay::{CreaturePay, PayWork, MAX_COLLECTION_ATTEMPTS};
use pay::TILE_WIDTH;

pub mod library;
mod research;
mod research_work;
mod combat;
pub use combat::{BackOff, MeleeAttack, MeleeHit, Senses};
mod surroundings;

use library::{LibraryItem, LibraryStorage, LIBRARY_ROOM_ID, OBJECT_BOOKCASE_ID};
pub use research::ResearchTick;
use research::WorldResearch;
pub use research_work::{AiState, ResearchWork};

/// Порт `Player.NEUTRAL_PLAYER_ID`.
pub const NEUTRAL_PLAYER_ID: u8 = 2;

/// Порт `WorldUtils.FLOOR_HEIGHT` (тайл = 1 юнит).
pub const FLOOR_HEIGHT: f32 = 1.0;
/// Порт `WorldUtils.TOP_HEIGHT`.
pub const TOP_HEIGHT: f32 = 2.0;
/// Порт `WorldUtils.UNDERFLOOR_HEIGHT`.
pub const UNDERFLOOR_HEIGHT: f32 = 0.0;
/// Порт `AbstractRoomController.WALL_OBJECT_DISTANCE = 0x700 / 4096f`.
pub const WALL_OBJECT_DISTANCE: f32 = 0x700 as f32 / 4096.0;
/// Порт `TortureChamberController.OBJECT_TORTURE_WHEEL_ID`.
pub const OBJECT_TORTURE_WHEEL_ID: u8 = 8;
/// Порт `TortureChamberController.WALL_WHEEL_DISTANCE = 0x7C0 / 4096f`.
pub const WALL_WHEEL_DISTANCE: f32 = 0x7C0 as f32 / 4096.0;
/// Порт `TortureChamberController.WALL_WHEEL_HEIGHT = 0x800 / 4096f`.
pub const WALL_WHEEL_HEIGHT: f32 = 0x800 as f32 / 4096.0;
/// Порт `TortureChamberController.TROUGH_DISTANCE = 0x480 / 4096f`.
pub const TROUGH_DISTANCE: f32 = 0x480 as f32 / 4096.0;
/// Порт `TortureChamberController.OBJECT_TORTURE_COALS_ID` /
/// `OBJECT_TORTURE_WATER_ID`: подставки под стенными колёсами.
pub const OBJECT_TORTURE_COALS_ID: u8 = 62;
pub const OBJECT_TORTURE_WATER_ID: u8 = 63;

/// Порт `TortureWheelSpinControl.getAngle`: колесо крутится на 4..7
/// 2048-х оборота за такт в зависимости от тайла, каждое второе колесо —
/// в обратную сторону. Угол в радианах на момент `clock_seconds`.
pub fn torture_wheel_angle(
    tile: crate::navigation::Point,
    clock_seconds: f64,
    ticks_per_second: f32,
) -> f32 {
    let sum = i32::from(tile.0) + i32::from(tile.1);
    let speed = f64::from(4 + (sum & 3) as u32)
        * if sum & 1 != 0 { 1.0 } else { -1.0 }
        * f64::from(ticks_per_second)
        * std::f64::consts::TAU
        / 2048.0;
    ((clock_seconds * speed) % std::f64::consts::TAU) as f32
}

/// Сектор колеса, в котором жертва висит вверх ногами (`turn 0x3A0..0x45F`
/// из 0x800): подставка брызгает, жертва кричит.
pub fn torture_wheel_upside_down(
    tile: crate::navigation::Point,
    clock_seconds: f64,
    ticks_per_second: f32,
) -> bool {
    let angle = torture_wheel_angle(tile, clock_seconds, ticks_per_second);
    let turn = (angle / std::f32::consts::TAU * 2048.0) as i32;
    (0x3A0..=0x45F).contains(&turn.rem_euclid(2048))
}

/// Порт `FiveByFiveRotatedController` — объекты сердца.
pub const OBJECT_HEART_ID: u8 = 13;
pub const OBJECT_ARCHES_ID: u8 = 86;
pub const OBJECT_BIG_STEPS_ID: u8 = 88;
pub const OBJECT_PLUG_ID: u8 = 96;
/// Порт `TempleController.OBJECT_TEMPLE_HAND_ID`.
pub const OBJECT_TEMPLE_HAND_ID: u8 = 66;
/// Порт `PrisonController` — дверь и засов.
pub const OBJECT_PRISON_DOOR_ID: u8 = 109;
pub const OBJECT_PRISON_DOORBAR_ID: u8 = 116;

/// Порт `TileWork.FULL_EFFICIENCY`.
pub const FULL_EFFICIENCY: i32 = 100;

/// Порт `TileWork` — расчёты работы по тайлам.
pub mod tile_work {
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};

    /// Порт `TileWork.perApplication(ratePerSecond, efficiency)`.
    pub fn per_application(rate_per_second: f32, efficiency_percentage: i32) -> i32 {
        (rate_per_second.abs() * efficiency_percentage as f32 / 100.0).round() as i32
    }

    /// Порт `TileWork.perSwing(ratePerTick, efficiency)`.
    pub fn per_swing(rate_per_tick: i32, efficiency_percentage: i32) -> i32 {
        (rate_per_tick.abs() * efficiency_percentage + 99) / 100
    }

    /// Порт `TileWork.perTick(ratePerTick, efficiency)`.
    pub fn per_tick(rate_per_tick: i32, efficiency_percentage: i32) -> i32 {
        (rate_per_tick.abs() * (efficiency_percentage * 4096 / 100)) >> 12
    }

    /// Порт `TileWork.goldReleased(totalGold, maxHealth, health)`.
    pub fn gold_released(total_gold: i32, max_health: i32, health: i32) -> i32 {
        if max_health <= 0 {
            return total_gold;
        }
        ((total_gold as i64) * (max_health - health) as i64 / max_health as i64) as i32
    }

    /// Порт `TileWork.Mining`.
    #[derive(Debug, Clone, Copy)]
    pub struct Mining {
        pub health: i32,
        pub gold: i32,
        pub released: i32,
    }

    impl Mining {
        pub fn is_exhausted(&self) -> bool {
            self.health == 0
        }
    }

    /// Порт `TileWork.mine(totalGold, maxHealth, health, gold, damage)`.
    pub fn mine(total_gold: i32, max_health: i32, health: i32, gold: i32, damage: i32) -> Mining {
        let new_health = (health - damage).max(0);
        let new_gold = gold.min(total_gold - gold_released(total_gold, max_health, new_health));
        Mining {
            health: new_health,
            gold: new_gold,
            released: gold - new_gold,
        }
    }

    /// Порт `TileWork.canDamageTile(terrain, ownerId, playerId)`.
    pub fn can_damage_tile(terrain: Option<&Terrain>, owner_id: u8, player_id: u8) -> bool {
        let Some(t) = terrain else {
            return false;
        };
        t.has_flag(terrain_flag::SOLID)
            || (t.has_flag(terrain_flag::OWNABLE) && owner_id != player_id)
    }

    /// Порт `TileWork.convertsAtFullHealth(terrain)`.
    pub fn converts_at_full_health(terrain: &Terrain) -> bool {
        !terrain.has_flag(terrain_flag::OWNABLE)
            && terrain.max_health_type_terrain_id != 0
            && terrain.max_health_type_terrain_id != terrain.terrain_id
    }
}

/// Порт состояния тайла карты (MapTile + MapTileController).
#[derive(Debug, Clone)]
pub struct TileState {
    /// Порт `MapTile.p`.
    pub x: u16,
    pub y: u16,
    pub index: usize,
    pub terrain_id: u8,
    pub owner_id: u8,
    pub bridge: BridgeTerrainType,
    pub health: i32,
    pub max_health: i32,
    /// Золото в жиле (Gold.value / capacity).
    pub gold: i32,
    pub mana_gain: i16,
    /// Порт `MapTile.randomTextureIndex`: случайный кадр текстуры для
    /// террейна с флагом `RANDOM_TEXTURE`.
    pub random_texture_index: i32,
    /// Порт `MapTile.roomId` (id инстанса комнаты).
    pub room_id: Option<u32>,
    /// Выделение тайлов игроками (порты setSelected): бит = игрок.
    pub selected_by: u16,
    /// Мигание тайлов игроками (порты setFlashed): бит = игрок.
    pub flashed_by: u16,
}

impl TileState {
    pub fn is_selected(&self, player_id: u8) -> bool {
        (self.selected_by & 1u16.checked_shl(u32::from(player_id)).unwrap_or(0)) != 0
    }

    /// Порт `MapTileController.setSelected`.
    pub fn set_selected(&mut self, selected: bool, player_id: u8) {
        let Some(bit) = 1u16.checked_shl(u32::from(player_id)) else {
            return;
        };
        if selected {
            self.selected_by |= bit;
        } else {
            self.selected_by &= !bit;
        }
    }

    /// Порт `MapTileController.setFlashed` (геттер `isFlashed`).
    pub fn is_flashed(&self, player_id: u8) -> bool {
        (self.flashed_by & 1u16.checked_shl(u32::from(player_id)).unwrap_or(0)) != 0
    }

    /// Порт `MapTileController.setFlashed`.
    pub fn set_flashed(&mut self, flashed: bool, player_id: u8) {
        let Some(bit) = 1u16.checked_shl(u32::from(player_id)) else {
            return;
        };
        if flashed {
            self.flashed_by |= bit;
        } else {
            self.flashed_by &= !bit;
        }
    }

    /// Порт `MapTileController.setOwnerId`.
    pub fn set_owner_id(&mut self, owner_id: u8) {
        self.owner_id = owner_id;
    }

    /// Порт `MapTileController.setTerrainId`.
    pub fn set_terrain_id(&mut self, terrain_id: u8) {
        self.terrain_id = terrain_id;
    }

    /// Порт `MapTileController.setBridgeTerrainType`.
    pub fn set_bridge_terrain_type(&mut self, bridge: BridgeTerrainType) {
        self.bridge = bridge;
    }

    /// Порт `MapTileController.setRandomTextureIndex`.
    pub fn set_random_texture_index(&mut self, random_texture_index: i32) {
        self.random_texture_index = random_texture_index;
    }

    /// Порт `MapTileController.setHealth`.
    pub fn set_health(&mut self, health: i32) {
        self.health = health;
    }

    /// Порт `MapTileController.setMaxHealth`.
    pub fn set_max_health(&mut self, max_health: i32) {
        self.max_health = max_health;
    }

    /// Порт `MapTileController.setGold`.
    pub fn set_gold(&mut self, gold: i32) {
        self.gold = gold;
    }

    /// Порт `MapTileController.setRoomId`.
    pub fn set_room_id(&mut self, room_id: Option<u32>) {
        self.room_id = room_id;
    }

    pub fn is_at_full_health(&self) -> bool {
        self.max_health <= 0 || self.health >= self.max_health
    }
}

impl RoomInstance {
    /// `IRoomInformation.getHealthPercent`: `Math.round(health / maxHealth * 100)`.
    pub fn health_percent(&self) -> i32 {
        if self.max_health <= 0 {
            return 0;
        }
        (self.health as f32 / self.max_health as f32 * 100.0).round() as i32
    }
}

/// Вид поста работы для занятости комнаты в подсказке.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskRoom {
    Guard,
    Pray,
    Manufacture,
    Train,
}

/// `PlayerInteractionState.ROOM_STATUS_TEXT_IDS`: статусные тексты DK II
/// для этих типов комнат вместо подсказки из данных комнаты (по room id).
pub fn room_status_text_id(room_id: u8) -> Option<u16> {
    Some(match room_id {
        1 => 2581,  // Treasury
        4 => 2580,  // Hatchery
        6 => 2582,  // Library
        7 => 2583,  // Training Room
        9 => 2585,  // Guard Room
        10 => 2584, // Workshop
        11 => 2586, // Prison
        14 => 2587, // Graveyard
        15 => 2781, // Casino
        _ => return None,
    })
}

/// Порт `RoomInstance`.
#[derive(Debug, Clone)]
pub struct RoomInstance {
    /// room id из каталога (Room.roomId).
    pub room_id: u8,
    pub terrain_id: u8,
    /// Thing.Room если комната расставлена редактором.
    pub has_thing: bool,
    /// Порт `RoomInstance.direction` (`Thing.Room.getDirection()`).
    pub direction: Option<ok_assets::kwd::things::RoomDirection>,
    /// Порт `RoomInstance.initialHealth`: у комнаты из редактора — из Thing.Room,
    /// иначе 100.
    pub initial_health: u16,
    pub coordinates: Vec<(u16, u16)>,
    pub owner_id: u8,
    pub health: i32,
    pub max_health: i32,
    pub destroyed: bool,
    /// Порт `RoomInstance.wallSections`.
    pub wall_sections: Vec<WallSection>,
}

/// Стабильная ссылка на объект внутри одного мира. Удалённые номера не переиспользуются.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorldObjectId(pub(crate) usize);

/// Порт `Position` + `ObjectComponent`: объект карты.
#[derive(Debug, Clone)]
pub struct WorldObject {
    pub object_id: u8,
    pub owner_id: u8,
    /// jME-координаты: x, y (высота), z = координата карты y.
    pub position: [f32; 3],
    pub rotation: f32,
    /// Индекс в `GameObject.additional_resources`, если задан `ObjectViewState`.
    pub additional_mesh: Option<u8>,
    pub library_item: Option<LibraryItem>,
    /// Золото вне хранилища (`Gold` без `Stored`).
    pub loose_gold: Option<i32>,
    /// `Gold.maxGold` кучи — предел вместимости (для вида и насыпания).
    pub loose_gold_max: Option<i32>,
    /// Порт компонента `Health`: объекты с `hp > 0` в каталоге. У Сердца
    /// Подземелья значение берётся из `DUNGEON_HEART_OBJECT_HEALTH`.
    pub health: Option<Health>,
    /// Порт компонента `Damage`: урон, который применит `HealthSystem`
    /// (`world::health::tick_object_health`) в ближайшем такте.
    pub(crate) damage: i32,
    /// Порт `Regeneration.ownLandHealthIncrease`.
    pub(crate) regeneration: i32,
    /// Порт `Regeneration.timeOnOwnLand`: последняя целая секунда на своей
    /// земле; `None` — счётчик сброшен.
    pub(crate) regeneration_time: Option<f64>,
    /// Порт компонента `Decay`: через `duration` после `start` объект
    /// распадается (`DecaySystem`, см. `World::tick_decay`).
    pub decay: Option<Decay>,
}

/// A map object held outside Position/ChickenAi queries until the hand drops it.
#[derive(Debug, Clone)]
pub struct HandObject {
    object: WorldObject,
    chicken: Option<(WorldObjectId, hatchery::ChickenInHand)>,
    banner: Option<WorldObjectId>,
    /// Crates and library items keep their entity ID across pickup and drop.
    restore_id: Option<WorldObjectId>,
}

impl From<WorldObject> for HandObject {
    fn from(object: WorldObject) -> Self {
        Self { object, chicken: None, banner: None, restore_id: None }
    }
}

impl std::ops::Deref for HandObject {
    type Target = WorldObject;

    fn deref(&self) -> &Self::Target {
        &self.object
    }
}

/// Порт компонента `Decay` (`game.component.Decay`): время начала и срок.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decay {
    pub start_time: f64,
    pub duration: f64,
}

/// Порт `Thing.ActionPoint`: waypoint'ы и цели скриптов.
///
/// Java `ActionPointTriggerControl` читает `start`/`end` (включительно) и
/// `triggerId`; здесь те же данные хранятся в мире, чтобы экземплярное
/// условие `AP_*` вычислялось по тайлам без повторного разбора KWD.
#[derive(Debug, Clone, Default)]
pub struct WorldActionPoint {
    /// 0-based координаты, как `Thing.ActionPoint`.
    pub start_x: i32,
    pub start_y: i32,
    pub end_x: i32,
    pub end_y: i32,
    pub wait_delay: u16,
    pub flags: ok_assets::kwd::things::ActionPointFlag,
    /// Корень триггера экземпляра (`Thing.ActionPoint.trigger_id`).
    pub trigger_id: u16,
    pub id: u8,
    pub next_waypoint_id: u8,
    pub name: String,
}

/// Порт `Thing.HeroParty`: партия героев уровня.
///
/// В мир существа партии пока не превращаются (`CREATE_HERO_PARTY` не
/// Party conditions bind the first spawned party and preserve its member IDs.
#[derive(Debug, Clone, Default)]
pub struct WorldHeroParty {
    pub trigger_id: u16,
    pub party_id: u8,
    pub name: String,
    /// Число записей `hero_party_members` в KWD.
    pub member_count: usize,
    /// `PartyController.isCreated`; без спавна партии всегда `false`.
    pub created: bool,
    /// PartyTriggerControl retains the first instance and its members.
    pub(crate) first_members: Vec<WorldCreatureId>,
}

/// Порт `EntityInstance.getCoordinatesAsMatrix()`.
#[derive(Debug, Clone)]
pub struct RoomMatrix {
    /// `EntityInstance.getMatrixStartPoint()`: (minX, minY).
    pub start_x: i32,
    pub start_y: i32,
    /// `map[x][y]`, true = тайл комнаты.
    pub map: Vec<Vec<bool>>,
}

impl RoomMatrix {
    pub fn width(&self) -> usize {
        self.map.len()
    }

    pub fn height(&self) -> usize {
        self.map.first().map(Vec::len).unwrap_or(0)
    }

    /// Порт `AbstractRoomController.hasSameTile`.
    pub fn at(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 {
            return false;
        }
        self.map
            .get(x as usize)
            .and_then(|column| column.get(y as usize))
            .copied()
            .unwrap_or(false)
    }

    /// Все 8 соседей — тайлы комнаты.
    pub fn all_neighbours(&self, x: usize, y: usize) -> bool {
        let (x, y) = (x as i32, y as i32);
        self.at(x, y - 1)
            && self.at(x + 1, y - 1)
            && self.at(x + 1, y)
            && self.at(x + 1, y + 1)
            && self.at(x, y + 1)
            && self.at(x - 1, y + 1)
            && self.at(x - 1, y)
            && self.at(x - 1, y - 1)
    }
}

impl RoomInstance {
    /// Порт `EntityInstance` min/max полей.
    pub fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
        let mut iter = self.coordinates.iter();
        let &(first_x, first_y) = iter.next()?;
        let (mut min_x, mut max_x) = (first_x as i32, first_x as i32);
        let (mut min_y, mut max_y) = (first_y as i32, first_y as i32);
        for &(x, y) in iter {
            let (x, y) = (x as i32, y as i32);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        Some((min_x, max_x, min_y, max_y))
    }

    /// Порт `EntityInstance.getCenter()` (целочисленное деление).
    pub fn center(&self) -> Option<(i32, i32)> {
        let (min_x, max_x, min_y, max_y) = self.bounds()?;
        Some(((min_x + max_x) / 2, (min_y + max_y) / 2))
    }

    /// Порт `RoomInstance.getReferenceTile`: тайл, которым DK2 меряет
    /// комнату. Порталы — на диагональ от первого тайла, Сердце — на три,
    /// ворота героев — первый тайл; остальные комнаты берут среднее
    /// координат, а если его нет среди тайлов — первый тайл по спирали:
    /// восток, юг, запад, север, каждая вторая сторона на тайл длиннее.
    /// Первый тайл — верхний левый (координаты отсортированы по y, затем x).
    pub fn reference_tile(&self) -> Option<(u16, u16)> {
        // Java держит координаты в `TreeSet` с порядком (y, x): первый тайл
        // и проверка наличия не зависят от порядка добавления.
        let first = *self.coordinates.iter().min_by_key(|&&(x, y)| (y, x))?;
        match self.room_id {
            3 | 25 => {
                return Some((first.0.checked_add(1)?, first.1.checked_add(1)?));
            }
            5 => {
                return Some((first.0.checked_add(3)?, first.1.checked_add(3)?));
            }
            18..=24 => return Some(first),
            _ => {}
        }
        let count = self.coordinates.len() as i64;
        let sum_x: i64 = self.coordinates.iter().map(|c| i64::from(c.0)).sum();
        let sum_y: i64 = self.coordinates.iter().map(|c| i64::from(c.1)).sum();
        let (mut x, mut y) = ((sum_x / count) as i32, (sum_y / count) as i32);
        let has = |x: i32, y: i32| {
            u16::try_from(x)
                .ok()
                .zip(u16::try_from(y).ok())
                .is_some_and(|p| self.coordinates.contains(&p))
        };
        let (mut dx, mut dy) = (1, 0);
        let (mut side, mut step) = (2, 1);
        while !has(x, y) {
            x += dx;
            y += dy;
            if step == side / 2 {
                step = 0;
                side += 1;
                let turn = dx;
                dx = -dy;
                dy = turn;
            }
            step += 1;
        }
        Some((x as u16, y as u16))
    }

    /// Порт `EntityInstance.getCoordinatesAsMatrix()`.
    pub fn matrix(&self) -> Option<RoomMatrix> {
        let (min_x, max_x, min_y, max_y) = self.bounds()?;
        let width = (max_x - min_x + 1) as usize;
        let height = (max_y - min_y + 1) as usize;
        let mut map = vec![vec![false; height]; width];
        for &(x, y) in &self.coordinates {
            map[(x as i32 - min_x) as usize][(y as i32 - min_y) as usize] = true;
        }
        Some(RoomMatrix {
            start_x: min_x,
            start_y: min_y,
            map,
        })
    }

    /// Порт `DoubleQuadController.getInsideCoordinates()`.
    pub fn inside_coordinates(&self) -> HashSet<(u16, u16)> {
        let Some(matrix) = self.matrix() else {
            return HashSet::new();
        };
        let mut coordinates = HashSet::new();
        let width = matrix.width();
        let height = matrix.height();
        if width < 3 || height < 3 {
            return coordinates;
        }
        for x in 1..width - 1 {
            for y in 1..height - 1 {
                if !matrix.map[x][y] {
                    continue;
                }
                if matrix.all_neighbours(x, y) {
                    coordinates.insert((
                        (matrix.start_x + x as i32) as u16,
                        (matrix.start_y + y as i32) as u16,
                    ));
                }
            }
        }
        coordinates
    }
}

/// Порт `RoomControllerFactory`: раскладка мебели по комнате.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomObjectLayout {
    AllowNeighbour,
    AllowDiagonalNeighbourOnly,
    Isolated,
}

/// Порт `AbstractRoomController.getRoomObjectLayout()`.
pub fn room_object_layout(room_id: u8) -> RoomObjectLayout {
    match room_id {
        4 => RoomObjectLayout::Isolated,                         // Hatchery
        10 | 15 => RoomObjectLayout::AllowDiagonalNeighbourOnly, // Workshop, Casino
        _ => RoomObjectLayout::AllowNeighbour,
    }
}

/// Порт `WallSection.findWallFurnitureTiles`.
pub fn find_wall_furniture_tiles(
    room: &RoomInstance,
    room_def: &Room,
) -> Vec<((u16, u16), WallDirection)> {
    let mut tiles = Vec::new();
    if room_def.objects[3] == 0
        || room_def.flags & room_flag::SPECIAL_WALLS == 0
        || room.wall_sections.is_empty()
    {
        return tiles;
    }

    // Внутренние тайлы каждой секции (без концов).
    let mut inner: HashMap<(u16, u16), Vec<WallDirection>> = HashMap::new();
    for section in &room.wall_sections {
        let coordinates = &section.coordinates;
        if coordinates.len() < 3 {
            continue;
        }
        for &p in &coordinates[1..coordinates.len() - 1] {
            inner.entry(p).or_default().push(section.direction);
        }
    }

    // DK II: чётность x для стен север/юг и чётность y для запад/восток.
    // Порядок обхода WALL_FURNITURE_DIRECTIONS: SOUTH, WEST, NORTH, EAST.
    let mut x_parity: Option<u16> = None;
    let mut y_parity: Option<u16> = None;
    for &p in &room.coordinates {
        let Some(walls) = inner.get(&p) else {
            continue;
        };
        for direction in [
            WallDirection::South,
            WallDirection::West,
            WallDirection::North,
            WallDirection::East,
        ] {
            if !walls.contains(&direction) {
                continue;
            }
            if matches!(direction, WallDirection::North | WallDirection::South) {
                let parity = *x_parity.get_or_insert(p.0 & 1);
                if p.0 & 1 != parity {
                    continue;
                }
            } else {
                let parity = *y_parity.get_or_insert(p.1 & 1);
                if p.1 & 1 != parity {
                    continue;
                }
            }
            tiles.push((p, direction));
            break;
        }
    }
    tiles
}

/// Порт `AbstractRoomController.nextSeed` (32-битное переполнение).
fn next_seed(seed: i32) -> i32 {
    seed.wrapping_mul(0x19660D).wrapping_add(0x3C6EF35F)
}

/// Порт `AbstractRoomController.random`: rotateRight + remainderUnsigned.
fn tile_random(seed: i32, bound: i32) -> i32 {
    if bound <= 0 {
        return 0;
    }
    (seed.rotate_right(13) as u32 % bound as u32) as i32
}

/// Порт `AbstractRoomController.getTileRandom`.
pub fn get_tile_random(p: (i32, i32), bound: i32) -> i32 {
    let seed = tile_random(next_seed(p.1), 0x2286) ^ tile_random(next_seed(p.0), 0x16F2);
    tile_random(next_seed(seed), bound)
}

/// Порт `ObjectsController.loadObject`: высота зависит от objectId.
pub(crate) fn object_position_y(object_id: u8) -> f32 {
    match object_id {
        OBJECT_HEART_ID | OBJECT_BIG_STEPS_ID | OBJECT_ARCHES_ID | OBJECT_TEMPLE_HAND_ID => UNDERFLOOR_HEIGHT,
        _ => FLOOR_HEIGHT,
    }
}

/// Порт `ObjectsController.loadObject`: `Health` объекта из каталога
/// (`obj.getHp() > 0`). У Сердца Подземелья здоровье задаётся переменной
/// `DUNGEON_HEART_OBJECT_HEALTH`, а не каталогом.
fn object_health(kwd: &KwdFile, object_id: u8) -> Option<Health> {
    let hp = kwd
        .objects
        .as_ref()
        .and_then(|objects| objects.get(&object_id))
        .map_or(0, |definition| definition.hp);
    if hp == 0 {
        return None;
    }
    let value = if object_id == OBJECT_HEART_ID {
        pay::misc_value(kwd, MiscType::DungeonHeartObjectHealth) as i32
    } else {
        i32::from(hp)
    };
    Some(Health {
        current: value,
        maximum: value,
    })
}

/// Порт `ObjectsController.loadObject`: `Regeneration` (`healthGain`) есть
/// только у Сердца Подземелья (`DUNGEON_HEART_HEALTH_REGENERATION_PER_SECOND`).
fn object_regeneration(kwd: &KwdFile, object_id: u8) -> i32 {
    if object_id != OBJECT_HEART_ID {
        return 0;
    }
    pay::misc_value(kwd, MiscType::DungeonHeartHealthRegenerationPerSecond) as i32
}

/// Порт `WallSection.WallDirection` — сторона света, в которую смотрит
/// стена комнаты (не путать с `WallDirection` из `MapViewController`,
/// где NORTH — соседний тайл сверху).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WallDirection {
    East,
    North,
    West,
    South,
}

impl WallDirection {
    /// Порт `WallDirection.getAngle()`.
    pub fn angle(self) -> f32 {
        match self {
            Self::East => -std::f32::consts::FRAC_PI_2,
            Self::North => 0.0,
            Self::West => std::f32::consts::FRAC_PI_2,
            Self::South => std::f32::consts::PI,
        }
    }
}

/// Порт `WallSection` — непрерывная секция стен комнаты, смотрящая в одну
/// сторону. `coordinates` — тайлы комнаты в порядке обхода (важен: концы
/// секции и чередование моделей 7/8 считаются по индексу).
#[derive(Debug, Clone)]
pub struct WallSection {
    pub direction: WallDirection,
    pub coordinates: Vec<(u16, u16)>,
}

/// Порт `MapViewController.hasRoomWalls(Room)`.
pub fn has_room_walls(room: &Room) -> bool {
    room.has_flag(room_flag::HAS_WALLS)
        || room.tile_construction == TileConstruction::HeroGateFrontEnd
        || room.tile_construction == TileConstruction::HeroGateThreeByOne
}

/// Порт `WallSection.getWallNeighbour`: тайл со стороны, в которую смотрит
/// стена. Учитывая, что стена смотрит на тайл комнаты, это сосед с
/// противоположной стороны (NORTH → y + 1).
fn wall_neighbour(p: (u16, u16), direction: WallDirection) -> (i32, i32) {
    let (x, y) = (p.0 as i32, p.1 as i32);
    match direction {
        WallDirection::North => (x, y + 1),
        WallDirection::East => (x - 1, y),
        WallDirection::South => (x, y - 1),
        WallDirection::West => (x + 1, y),
    }
}

/// Порт `WallSection.getNextWallPoint`: следующий тайл вдоль стены
/// («вправо» от направления).
fn next_wall_point(p: (u16, u16), direction: WallDirection) -> (i32, i32) {
    let (x, y) = (p.0 as i32, p.1 as i32);
    match direction {
        WallDirection::North | WallDirection::South => (x + 1, y),
        WallDirection::East | WallDirection::West => (x, y + 1),
    }
}

/// Событие изменения тайлов (порт notifyTileChange — для рендера/звука).
pub type TileChangeCallback<'a> = Box<dyn FnMut(&[(u16, u16)]) + 'a>;

/// Кэш правил «руки» (`EntityPickupValidator`/`DropValidator`). Рендер
/// вызывает `take_hand_*`/`drop_hand_*` без `KwdFile`, поэтому нужные флаги
/// каталога сохраняются на загрузке мира.
#[derive(Default)]
struct HandCatalog {
    terrain_flags: BTreeMap<u8, u32>,
    object_flags: BTreeMap<u8, u32>,
    room_defs_by_terrain: BTreeMap<u8, Room>,
    /// `ObjectsController.addLooseGold` создаёт объект золота с `Health` и
    /// `Regeneration` из каталога (у золота их обычно нет).
    gold_health: Option<Health>,
    gold_regeneration: i32,
    /// `Creature.creatureId` беса (`kwdFile.getImp()`), нужен правилам
    /// сброса в Портал/Пытки без `KwdFile` в сигнатуре.
    imp_creature_id: Option<i16>,
    electrocutable_creatures: HashSet<i16>,
    /// Флаги определений ловушек (`Trap.getFlags()`): нужны счётчику постов
    /// охраны (`GuardPostCounter`).
    trap_flags: BTreeMap<u8, u32>,
}

impl HandCatalog {
    fn from_kwd(kwd: &KwdFile) -> Self {
        Self {
            terrain_flags: kwd
                .terrain_tiles
                .as_ref()
                .map(|terrains| terrains.iter().map(|(&id, terrain)| (id, terrain.flags)).collect())
                .unwrap_or_default(),
            object_flags: kwd
                .objects
                .as_ref()
                .map(|objects| objects.iter().map(|(&id, object)| (id, object.flags)).collect())
                .unwrap_or_default(),
            room_defs_by_terrain: kwd.rooms_by_terrain_id.clone().unwrap_or_default(),
            gold_health: object_health(kwd, OBJECT_GOLD_ID),
            gold_regeneration: object_regeneration(kwd, OBJECT_GOLD_ID),
            imp_creature_id: kwd.imp().map(|imp| imp.creature_id),
            electrocutable_creatures: kwd.creatures.as_ref().map(|definitions| {
                definitions.iter().filter_map(|(&id, creature)| {
                    creature.has_flag(ok_assets::kwd::creatures::creature_flag::CAN_BE_ELECTROCUTED)
                        .then_some(id)
                }).collect()
            }).unwrap_or_default(),
            trap_flags: kwd
                .traps
                .as_ref()
                .map(|traps| traps.iter().map(|(&id, trap)| (id, trap.flags)).collect())
                .unwrap_or_default(),
        }
    }

    /// `None` — объект не описан в каталоге (синтетика/тесты).
    fn object_flags(&self, object_id: u8) -> Option<u32> {
        self.object_flags.get(&object_id).copied()
    }
}

/// Порт `ObjectsController.OBJECT_GOLD_ID`.
const OBJECT_GOLD_ID: u8 = 1;
/// Java ObjectsController.OBJECT_GOLD_PILE_ID: a pile in a room.
pub const STORED_GOLD_OBJECT_ID: u8 = 3;

/// Порт `MapData` + `MapController` (мир уровня).
pub struct World {
    pub width: u16,
    pub height: u16,
    pub tiles: Vec<TileState>,
    /// Игроки, участвующие в уровне (id из Players.kld).
    pub players: HashSet<u8>,
    /// Порт `Keeper.isDestroyed` для правил захвата (`MapInformation`).
    /// Заполняется при удалении Сердца Подземелья (`KeeperDefeatSystem`).
    destroyed_players: HashSet<u8>,
    /// Порт компонента `KeeperDefeated` по игроку: время поражения и
    /// признак, что существ больше нет (`creaturesGone`).
    defeats: BTreeMap<u8, defeat::KeeperDefeated>,
    /// Порт параметра `lastKeeperWins` конструктора `KeeperDefeatSystem`:
    /// `GameLoopManager` передаёт `true` для сетевой/скирмиш-игры.
    last_keeper_wins: bool,
    /// Порт `KeeperDefeatSystem.getKiller`: последний внешний игрок,
    /// ранивший объект. В Java убийца ищется по `AttackTarget` в момент
    /// разрушения Сердца; в порте объекты не являются целью существ, поэтому
    /// владелец запоминается при нанесении урона (`damage_object_by`).
    object_attackers: BTreeMap<WorldObjectId, u8>,
    /// Комнаты по id инстанса.
    pub rooms: Vec<RoomInstance>,
    objects: Vec<Option<WorldObject>>,
    /// Порт `ObjectViewState.visible == false`: объект есть в мире, но не
    /// рисуется (кровать скрыта, пока на ней спит её существо,
    /// `CreatureController.setLairVisible`).
    hidden_objects: std::collections::HashSet<WorldObjectId>,
    loose_gold: BTreeMap<crate::navigation::Point, Vec<WorldObjectId>>,
    gold_lookup_limit: usize,
    libraries: BTreeMap<u32, LibraryStorage>,
    doors: doors::WorldDoors,
    creatures: Vec<WorldCreature>,
    dig_tasks: dig_work::DigTasks,
    /// Очередь заявок стройки/продажи игрока (`RoomActionQueue`).
    room_actions: room_build::RoomActionQueue,
    /// Инкубаторы по номеру комнаты.
    hatcheries: BTreeMap<u32, hatchery::Hatchery>,
    /// Яйца и куры с `ChickenAi`.
    chickens: BTreeMap<WorldObjectId, hatchery::Chicken>,
    /// FOOD may be placed by a map or a shot without ChickenAi.
    stored_plain_food: BTreeMap<WorldObjectId, u32>,
    /// `ChickenSpawnSystem.timeElapsed`: собственный счётчик системы (Java
    /// `GameTimeCounter`), от него считается `lastSpawnTime` инкубатора.
    chicken_spawn_time: f64,
    /// Порт `GameTimeController.getGameTime`: единое время такта логики.
    /// Растёт в `advance_logic_time` до систем, как `GameController
    /// .processTick` с `GameTimeController` в списке систем.
    game_time: f64,
    /// Порт счётчика `GameTimeController.ticks`: номер такта логики.
    logic_tick: u64,
    /// Логова по номеру комнаты.
    lairs: BTreeMap<u32, lair::Lair>,
    /// `PayDaySystem` и статистика дней выплаты хранителей.
    pay_days: pay::PayDays,
    /// Сокровищницы и золото игроков.
    treasuries: treasury::Treasuries,
    /// Задача `CarryGoldToTreasuryTask`: рабочий несёт золото в Сокровищницу.
    gold_work: HashMap<WorldCreatureId, dig_work::GoldWork>,
    /// Загруженные ловушки (`TrapsController`) в порядке `Thing.Trap`.
    traps: Vec<traps::WorldTrap>,
    blueprints: Vec<manufacture::Blueprint>,
    trigger_waves: Vec<traps::TriggerWave>,
    /// `triggerId` из `Thing.Object` по стабильному id объекта.
    object_trigger_ids: BTreeMap<WorldObjectId, u16>,
    /// `triggerId` из `Thing.Door`; порядок — порядок `Thing.Door` в KWD.
    door_trigger_ids: Vec<(WorldDoorId, u16)>,
    /// `Thing.ActionPoint` уровня (условия `AP_*`, `CREATE_HERO_PARTY`).
    action_points: Vec<WorldActionPoint>,
    /// `Thing.HeroParty` уровня (условия `PARTY_*`).
    hero_parties: Vec<WorldHeroParty>,
    /// Летящие выстрелы (`ShotSystem`/`ShotsController`).
    shots: Vec<shots::WorldShot>,
    shot_visuals: Vec<WorldShotVisual>,
    next_shot_render_id: u64,
    /// Поднятые тревоги (`Alarm`, `DecaySystem` снимает по сроку).
    alarms: Vec<shots::WorldAlarm>,
    /// Дрожания земли (`TremorSystem`).
    tremors: Vec<shots::WorldTremor>,
    /// Горящий Инферно (`InfernoSystem`).
    infernos: Vec<shots::WorldInferno>,
    /// Знамена Призыва к оружию (`CallToArmsSystem`).
    banners: Vec<Option<call_to_arms::WorldBanner>>,
    banner_objects: BTreeMap<WorldObjectId, call_to_arms::BannerObject>,
    /// `ManaCalculatorLogic` и контроллеры маны хранителей.
    mana: mana::WorldMana,
    /// Игровое время последнего сотворения заклинания `KeeperSpellCast`
    /// (для перезарядки, `PlayerScreenController.spellRechargeLeft`).
    pub spell_casts: std::collections::BTreeMap<(u8, i16), f64>,
    /// Такт только исследователей (`tick_research_logic`): как у
    /// InstalledResearchProbe, задач логова и сна нет.
    research_only: bool,
    /// Порт статического `FastMath.rand` для логики существ (`chooseOnWeight`,
    /// броски работ настроения, `Sulk`). В Java он засеян временем; здесь —
    /// нулём, засев задаёт `set_fast_math_seed`.
    fast_math: crate::navigation::JavaRandom,
    /// Порт статического `Utils.RANDOM` (`Utils.java:47`): общий статический
    /// генератор систем без собственного поля — смерть при конверсии пыток
    /// (`CreatureTorturingSystem.java:155`), броски ИИ хранителей
    /// (`KeeperAiSystem`/`KeeperAiCreatures`). В Java засеян временем;
    /// в игре — временем; тесты могут задать `set_utils_random_seed`.
    utils_random: crate::navigation::JavaRandom,
    /// Порт собственного `Random random` `CreatureTorturingSystem`
    /// (`CreatureTorturingSystem.java:87`): выбор выдаваемой тайны (:309).
    torture_random: crate::navigation::JavaRandom,
    /// Замена незасеянного `ThreadLocalRandom` из `FleeDestinationFinder`:
    /// отдельный генератор, чтобы бегство не сдвигало общие.
    flee_random: crate::navigation::JavaRandom,
    pub(crate) reachability: RefCell<ReachabilityCache>,
    research: WorldResearch,
    ticks_per_sec: u16,
    /// Переменные уровня (MiscVariable по id).
    level_variables: std::collections::BTreeMap<i32, i32>,
    /// Слушатель breach'ей подземелья (владелец).
    on_dungeon_breach: Option<Box<dyn FnMut(u8) + 'static>>,
    /// Слушатель breach'ей врага (работник).
    on_enemy_breach: Option<Box<dyn FnMut(u8) + 'static>>,
    /// Существа с PortalGem (порт компонента `PortalGem` /
    /// `ICreatureController.attachPortalGem`): ставит действие триггера
    /// `ATTACH_PORTAL_GEM`, читает условие `CREATURE_PICKS_UP_PORTAL_GEM`.
    /// В `WorldCreature` такого поля нет (см. `creatures.rs`), поэтому
    /// состояние живёт в мире — отклонение, видимое координатору.
    pub(crate) portal_gem_creatures: HashSet<WorldCreatureId>,
    /// First winner's in-world ritual, retained while the end screen watches.
    portal_gem_fetch: Option<portal_gem::GemFetch>,
    pub(crate) battle_losses: BTreeMap<u8, i32>,
    pub(crate) battle_kills: BTreeMap<u8, i32>,
    creature_attackers: HashMap<WorldCreatureId, u8>,
    /// Общий мастер-выключатель генераторов эффектов (действие
    /// `TOGGLE_EFFECT_GENERATOR` в порте; в Java общего флага нет, только
    /// per-id `EffectGeneratorsController.setEnabled`). По умолчанию включён;
    /// потребляет `tick_effect_generators` (`effects_tick.rs`).
    pub(crate) effect_generators_enabled: bool,
    /// Реестр генераторов эффектов уровня (порт
    /// `EffectGeneratorsController`): по одному состоянию на `id` из
    /// KWD-вещей `EffectGenerator`, регистрируются в `World::new`.
    pub(crate) effect_generators: Vec<effects_tick::EffectGeneratorState>,
    /// Изменённые тайлы с прошлого слива уведомлений.
    dirty_tiles: Vec<(u16, u16)>,
    map_snapshot_writes: Option<Vec<(u16, u16)>>,
    /// Правила руки без `KwdFile` в сигнатурах `take_hand_*`/`drop_hand_*`.
    hand_catalog: HandCatalog,
    /// Шина `GameEventType`: очередь для клиентов и подписчики.
    events: events::GameEventBus,
    /// Очередь `emitEffect` для клиента (`ok-render`): эффекты пламени
    /// `OnFire` и искр спецпредметов, накопленные до `take_generated_effects`.
    pending_generated_effects: Vec<events::GeneratedEffect>,
    /// Порт `GraveyardSystem.corpses`: тело, лежащее в Кладбище.
    stored_corpses: HashMap<WorldCreatureId, graveyard::StoredCorpse>,
    /// Порт компонента `GraveyardDecompose`: накопленное по номеру комнаты.
    graveyard_decompose: BTreeMap<u32, i32>,
    /// Активный туман войны локального наблюдателя
    /// (`FogOfWarController`). `None` — туман не включён, всё видимо.
    fog: Option<fog::FogOfWar>,
    /// Порт `WoodenBridgeDecaySystem.decayingTiles`: конец срока моста по тайлу.
    wooden_bridge_decay: BTreeMap<(u16, u16), f64>,
    /// Порт контролов `FlashTileControl` карты: тайлы, игрок и остаток
    /// времени мигания. По истечении тайлы гаснут (`unFlashTiles`).
    flash_controls: Vec<FlashControl>,
    /// Состояние `CreatureSpawnSystem` и выбора порталов
    /// (`PortalCreatureChoice`): часы входов, благоволение и штрафы типов.
    creature_spawn: creature_spawn::CreatureSpawnState,
    /// Порт `TrainingDummySystem`: конец отката (`DummyRecoil`) по объекту.
    dummy_recoils: BTreeMap<WorldObjectId, f64>,
    /// Порты `PlayerManufactureControl` по хранителям.
    manufactures: BTreeMap<u8, manufacture::PlayerManufactureControl>,
    /// Хранилища ящиков мастерских по номеру комнаты.
    workshops: BTreeMap<u32, manufacture::WorkshopStorage>,
    /// Порт компонента `Crate` (`ObjectsController.addRoomCrate`):
    /// вид и тип изделия ящика по объекту. Записи живут до конца игры —
    /// id объектов не переиспользуются.
    crate_components: BTreeMap<usize, manufacture::CrateComponent>,
    /// Position disappears in hand, but its Crate and Owner still count for orders.
    held_crate_owners: BTreeMap<WorldObjectId, u8>,
    /// Порт `BattleSystem`: битвы (`Battle` — сущности оригинала).
    battles: Vec<battles::Battle>,
    /// Состояния Казино по номеру комнаты (`Casino` на комнате).
    casinos: BTreeMap<u32, casino::CasinoRoom>,
    /// Порт `RoomPrisonerControl`: пленники по комнатам тюрем.
    prisons: BTreeMap<u32, prison::PrisonStorage>,
    /// Порт `RoomTortureeControl`: жертвы по Пыточным.
    tortures: BTreeMap<u32, torture::TortureStorage>,
    /// Состояния компьютерных хранителей (`KeeperAi`).
    keeper_ai: BTreeMap<u8, keeper_ai::KeeperAiState>,
    ai_creature_hands: BTreeMap<u8, Vec<WorldCreatureId>>,
    /// Параметры компьютерных хранителей (`AI` по игроку).
    keeper_ai_attrs: BTreeMap<u8, ok_assets::kwd::catalog::Ai>,
    /// Очередь просьб комнат от существ по хранителям (`RoomWanted`).
    room_wanted: BTreeMap<u8, Vec<u8>>,
    /// Состояния вторжений по парам (хранитель, враг) (`KeeperAiEnemy`).
    keeper_ai_enemies: BTreeMap<(u8, u8), keeper_ai_battles::KeeperAiEnemyState>,
    /// История жертв по Храмам (`SacrificeHistory`).
    sacrifice_histories: sacrifice::SacrificeHistories,
    /// Порт `KeeperInformation`: что палач знает о хранителе.
    keeper_info: BTreeMap<(u8, u8), torture::KeeperInfo>,
    /// Порт `CasinoDisco`: начало дискотеки по номеру комнаты.
    casino_discos: BTreeMap<u32, f64>,
    /// Порт `Spin`: конец вращения объекта (`SpinSystem`).
    spinning: BTreeMap<WorldObjectId, f64>,
    next_battle_id: u64,
}

/// Итог клика-перехвата по объекту (`GameWorldController.pickUp`:
/// спецпредмет, мебель-переключатель и индикатор уровня обрабатываются
/// до подъёма в руку).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectInteractOutcome {
    /// Мебель-переключатель или индикатор уровня сработал, объект
    /// остался на карте; в руку не поднимается.
    Activated,
    /// Спецпредмет активирован на своей земле и расходуется
    /// (`activateSpecialOnOwnLand`); в руку не поднимается.
    Consumed,
    /// Перехвата нет — объект можно поднять обычным путём.
    None,
}

/// `GameWorldController.turnLevelIndicator`: индикатор уровня My Pet
/// Dungeon опознаётся по `start_state` определения объекта.
pub(super) const MPD_LEVEL_INDICATOR_START_STATE: u8 = 51;
/// `Utils.MAX_CREATURE_LEVEL`.
const MAX_CREATURE_LEVEL: u8 = 10;

impl World {
    /// Порт `new MapData(kwdFile, entityData, players)` + `loadRooms()`.
    pub fn new(kwd: &KwdFile, player_ids: &[u8]) -> Option<World> {
        Self::new_with_keeper_ai(kwd, player_ids, true)
    }

    /// Start a level using the profile's `ComputerPlayer` setting.
    pub fn new_with_keeper_ai(kwd: &KwdFile, player_ids: &[u8], enabled: bool) -> Option<World> {
        Self::create(kwd, player_ids, None, enabled)
    }

    /// Слоты лобби заменяют игроков карты. Добро и нейтральные остаются.
    pub fn skirmish(kwd: &KwdFile, opponents: &str) -> Option<World> {
        Self::skirmish_with_keeper_ai(kwd, opponents, true)
    }

    pub fn skirmish_with_keeper_ai(kwd: &KwdFile, opponents: &str, enabled: bool) -> Option<World> {
        let local = crate::keeper::KEEPER1_ID as u8;
        let mut ids: Vec<_> = kwd.players.as_ref()?.keys().copied().filter(|id| *id < local).collect();
        ids.push(local);
        let mut ai = Vec::new();
        for entry in opponents.split_terminator(',') {
            let (id, kind) = entry.split_once(':')?;
            let id = id.parse::<u8>().ok()?;
            if id <= local || ids.contains(&id) || !kwd.players.as_ref()?.contains_key(&id) {
                return None;
            }
            ids.push(id);
            ai.push((id, ok_assets::kwd::catalog::AiType::from_value(kind.parse().ok()?)?));
        }
        Self::create(kwd, &ids, Some(&ai), enabled)
    }

    fn create(kwd: &KwdFile, player_ids: &[u8],
        opponents: Option<&[(u8, ok_assets::kwd::catalog::AiType)]>,
        keeper_ai_enabled: bool,
    ) -> Option<World> {
        let map = kwd.map.as_ref()?;
        let width = map.width as u16;
        let height = map.height as u16;
        let mut tiles = Vec::with_capacity(map.tiles.len());
        let players: HashSet<u8> = player_ids.iter().copied().collect();

        // Порт createMapTile/setupTerrainOwner
        for (index, tile) in map.tiles.iter().enumerate() {
            let x = (index % map.width as usize) as u16;
            let y = (index / map.width as usize) as u16;
            let terrain = kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id)?;

            let mut terrain_id = tile.terrain_id;
            let mut owner_id = tile.player_id;

            // Если игрок не участвует в игре:
            // - комнаты будут нейтральными (кроме Сердца Подземелья)
            // - ownable terrain будет уничтожен (не принадлежит никому)
            if !players.contains(&owner_id) {
                if terrain.has_flag(terrain_flag::ROOM) {
                    // Сердце Подземелья определяется roomId 5 (Dungeon Heart).
                    // Порт `kwdFile.getRoomByTerrain(terrain.getTerrainId())`.
                    let is_dungeon_heart = kwd
                        .rooms_by_terrain_id
                        .as_ref()
                        .and_then(|rooms| rooms.get(&terrain.terrain_id))
                        .map(|r| r.room_id == 5);
                    if is_dungeon_heart != Some(true) {
                        owner_id = NEUTRAL_PLAYER_ID;
                    }
                } else if terrain.has_flag(terrain_flag::OWNABLE) {
                    owner_id = 0;
                    terrain_id = terrain.destroyed_type_terrain_id;
                }
            }
            // Не-ownable terrain (скала, золото, вода...) — нейтральный
            if let Some(t) = kwd.terrain_tiles.as_ref()?.get(&terrain_id) {
                if !t.has_flag(terrain_flag::OWNABLE) {
                    owner_id = NEUTRAL_PLAYER_ID;
                }
            }

            // Мосты: вода/лава под мостом
            let mut bridge = tile.bridge;
            let t_final = kwd.terrain_tiles.as_ref()?.get(&terrain_id)?;
            if t_final.has_flag(terrain_flag::LAVA) {
                bridge = BridgeTerrainType::Lava;
            } else if t_final.has_flag(terrain_flag::WATER) {
                bridge = BridgeTerrainType::Water;
            }

            tiles.push(TileState {
                x,
                y,
                index,
                terrain_id,
                owner_id,
                bridge,
                health: t_final.starting_health as i32,
                max_health: t_final.max_health as i32,
                gold: t_final.gold_value as i32,
                mana_gain: mana::tile_mana_gain(kwd, t_final) as i16,
                // Порт `setAttributesFromTerrain`: случайный кадр текстуры
                // выбирается только у террейна с `RANDOM_TEXTURE`.
                random_texture_index: Self::random_texture_index(t_final),
                room_id: None,
                selected_by: 0,
                flashed_by: 0,
            });
        }

        let mut world = World {
            width,
            height,
            tiles,
            players,
            destroyed_players: HashSet::new(),
            defeats: BTreeMap::new(),
            // Java GameLoopManager chooses the victory mode by whether the
            // session has lobby players, not by the KWD catalogue flags.
            last_keeper_wins: opponents.is_some(),
            object_attackers: BTreeMap::new(),
            rooms: Vec::new(),
            objects: Vec::new(),
            hidden_objects: std::collections::HashSet::new(),
            loose_gold: BTreeMap::new(),
            gold_lookup_limit: 0,
            libraries: BTreeMap::new(),
            doors: doors::WorldDoors::default(),
            creatures: Vec::new(),
            dig_tasks: dig_work::DigTasks::default(),
            room_actions: room_build::RoomActionQueue::default(),
            hatcheries: BTreeMap::new(),
            chickens: BTreeMap::new(),
            stored_plain_food: BTreeMap::new(),
            chicken_spawn_time: 0.0,
            game_time: 0.0,
            logic_tick: 0,
            lairs: BTreeMap::new(),
            pay_days: pay::PayDays::default(),
            treasuries: treasury::Treasuries::default(),
            gold_work: HashMap::new(),
            traps: Vec::new(),
            blueprints: Vec::new(),
            trigger_waves: Vec::new(),
            object_trigger_ids: BTreeMap::new(),
            door_trigger_ids: Vec::new(),
            action_points: Vec::new(),
            hero_parties: Vec::new(),
            shots: Vec::new(),
            shot_visuals: Vec::new(),
            next_shot_render_id: 0,
            alarms: Vec::new(),
            tremors: Vec::new(),
            infernos: Vec::new(),
            banners: Vec::new(),
            banner_objects: BTreeMap::new(),
            mana: mana::WorldMana::default(),
            spell_casts: std::collections::BTreeMap::new(),
            research_only: false,
            fast_math: crate::navigation::JavaRandom::new(0),
            utils_random: crate::navigation::JavaRandom::new(
                if cfg!(test) { 0 } else { crate::map_data::time_seed() },
            ),
            torture_random: crate::navigation::JavaRandom::new(0),
            flee_random: crate::navigation::JavaRandom::new(0),
            reachability: RefCell::default(),
            research: WorldResearch::new(kwd, player_ids),
            ticks_per_sec: kwd.level.as_ref().map(|l| l.ticks_per_sec).unwrap_or(30),
            level_variables: kwd
                .vars
                .variables
                .iter()
                .map(|(id, v)| (*id, v.value as i32))
                .collect(),
            on_dungeon_breach: None,
            on_enemy_breach: None,
            portal_gem_creatures: HashSet::new(),
            portal_gem_fetch: None,
            battle_losses: BTreeMap::new(),
            battle_kills: BTreeMap::new(),
            creature_attackers: HashMap::new(),
            effect_generators_enabled: true,
            effect_generators: Vec::new(),
            dirty_tiles: Vec::new(),
            map_snapshot_writes: None,
            hand_catalog: HandCatalog::from_kwd(kwd),
            events: events::GameEventBus::default(),
            pending_generated_effects: Vec::new(),
            stored_corpses: HashMap::new(),
            graveyard_decompose: BTreeMap::new(),
            fog: None,
            wooden_bridge_decay: BTreeMap::new(),
            flash_controls: Vec::new(),
            creature_spawn: creature_spawn::CreatureSpawnState::default(),
            dummy_recoils: BTreeMap::new(),
            manufactures: BTreeMap::new(),
            workshops: BTreeMap::new(),
            crate_components: BTreeMap::new(),
            held_crate_owners: BTreeMap::new(),
            battles: Vec::new(),
            next_battle_id: 1,
            casinos: BTreeMap::new(),
            prisons: BTreeMap::new(),
            tortures: BTreeMap::new(),
            keeper_ai: BTreeMap::new(),
            ai_creature_hands: BTreeMap::new(),
            keeper_ai_attrs: BTreeMap::new(),
            room_wanted: BTreeMap::new(),
            keeper_ai_enemies: BTreeMap::new(),
            sacrifice_histories: BTreeMap::new(),
            keeper_info: BTreeMap::new(),
            casino_discos: BTreeMap::new(),
            spinning: BTreeMap::new(),
        };

        // Порт loadRooms(): сначала комнаты из редактора, затем все тайлы.
        // Как в Java, второй проход не пропускает координаты редактора:
        // уже загруженные тайлы отсекаются по `tile.room_id`.
        if let Some(things) = &kwd.things {
            for thing in things {
                if let ok_assets::kwd::things::Thing::Room(room_thing) = thing {
                    world.load_room(
                        kwd,
                        room_thing.pos_x as u16,
                        room_thing.pos_y as u16,
                        Some(room_thing),
                    );
                }
            }
        }
        for y in 0..height {
            for x in 0..width {
                world.load_room(kwd, x, y, None);
            }
        }
        // GameController выбирает цель до GameWorldController.initPlayerRooms.
        for room in &world.rooms {
            world
                .research
                .set_room_owned(room.owner_id, room.room_id, true);
        }

        // Порт `ObjectsController.loadObjects` + `constructObjects` комнат.
        world.load_things_objects(kwd);
        world.construct_room_objects(kwd);
        world.load_doors(kwd);
        world.load_door_trigger_ids(kwd);
        world.load_traps(kwd);
        world.load_action_points(kwd);
        world.load_hero_parties(kwd);
        world.load_creatures(kwd);
        // GameController:173-175: EffectGeneratorsController строится из
        // Thing.EffectGenerator уровня рядом с остальными контроллерами.
        world.load_effect_generators(kwd);
        // GameLoopManager: WoodenBridgeDecaySystem строит компоненты
        // WoodenBridgeDecay для существующих мостов над лавой при создании.
        world.init_wooden_bridge_decay(kwd);
        // GameLoopManager: ManaCalculatorLogic создаётся после загрузки
        // объектов и существ и сразу видит все источники маны.
        world.init_mana(kwd);
        // KeeperAiSystem создаётся после загрузки мира (пресеты и
        // стартовая мана компьютерных хранителей).
        if let Some(roster) = opponents {
            for &(id, kind) in roster {
                world.keeper_mut(id)?.assign_lobby_ai(kind);
            }
        }
        if keeper_ai_enabled {
            world.init_keeper_ai(kwd, opponents.is_some());
        }
        world.init_dig_tasks(kwd);

        Some(world)
    }

    pub fn objects(&self) -> impl Iterator<Item = (WorldObjectId, &WorldObject)> {
        self.objects
            .iter()
            .enumerate()
            .filter_map(|(index, object)| Some((WorldObjectId(index), object.as_ref()?)))
    }

    pub fn object(&self, id: WorldObjectId) -> Option<&WorldObject> {
        self.objects.get(id.0)?.as_ref()
    }

    /// True for objects tracked by the workshop/hauling systems as crates.
    pub fn has_crate_component(&self, id: WorldObjectId) -> bool {
        self.crate_components.contains_key(&id.0)
    }

    /// Порт `EntityPickupValidator.isValidOwner`: `controlId` пока = `owner_id`.
    /// Свои предметы и предметы нейтрального игрока (например, свободное
    /// золото) поднимать можно; чужие — нет.
    fn object_owner_allows_pickup(&self, object: &WorldObject, player_id: u8) -> bool {
        object.owner_id == player_id || object.owner_id == NEUTRAL_PLAYER_ID
    }

    /// Порт `EntityPickupValidator.isValidLocation`: золото, SPECIAL и
    /// нейтральные предметы — только со своей земли. Остальные — везде.
    fn object_location_allows_pickup(
        &self,
        object: &WorldObject,
        position: (u16, u16),
        player_id: u8,
    ) -> bool {
        let special = matches!(object.library_item, Some(LibraryItem::Special));
        let restricted = object.object_id == OBJECT_GOLD_ID
            || special
            || object.owner_id == NEUTRAL_PLAYER_ID;
        if !restricted {
            return true;
        }
        self.tile(position.0, position.1)
            .is_some_and(|tile| tile.owner_id == player_id)
    }

    /// Порт `Interaction.pickUppable`: флаг каталога `CAN_BE_PICKED_UP`.
    /// Если каталога нет (синтетика), золото/SPECIAL/книги считаются
    /// поднимаемыми, как в Java.
    fn object_is_pick_uppable(&self, object: &WorldObject) -> bool {
        match self.hand_catalog.object_flags(object.object_id) {
            Some(flags) => flags & object_flag::CAN_BE_PICKED_UP != 0,
            None => object.loose_gold.is_some() || object.library_item.is_some(),
        }
    }

    /// Снять с карты предмет, который может быть поднят рукой хранителя.
    /// Владелец — `Player.KEEPER1_ID`, как у локального игрока в рендере.
    pub fn take_hand_object_at(
        &mut self,
        kwd: &KwdFile,
        tile: (u16, u16),
    ) -> Option<HandObject> {
        self.take_hand_object_at_for_player(kwd, tile, KEEPER1_ID as u8)
    }

    /// Порт `GameWorldController.canPickUpEntity` для предмета.
    /// Спецпредмет на своей земле вместо подъёма активируется
    /// (`activateSpecialOnOwnLand`).
    pub fn take_hand_object_at_for_player(
        &mut self,
        kwd: &KwdFile,
        tile: (u16, u16),
        player_id: u8,
    ) -> Option<HandObject> {
        // U23: то, что скрыто туманом, нельзя поднять с карты.
        if !self.is_visible_for(player_id, tile.0, tile.1) {
            return None;
        }
        // Сначала перехваты клика по объектам тайла (спецпредмет,
        // мебель-переключатель, индикатор уровня) — как
        // `GameWorldController.pickUp`; затем подъём первого
        // подходящего. Сканирование сохранено для ИИ-вызывающих.
        let at_tile: Vec<WorldObjectId> = self
            .objects()
            .filter_map(|(id, object)| {
                let point =
                    crate::movement::position_tile([object.position[0], object.position[2]])?;
                (point == tile).then_some(id)
            })
            .collect();
        for id in &at_tile {
            // Спецпредмет на своей земле обрабатывает слой активации
            // (`activateSpecialOnOwnLand` в pickUp), а не interact;
            // switchFurniture/индикатор уровня перехватывает клик и здесь.
            if self.object_is_activatable_special(*id) && self.activate_special_object(kwd, player_id, *id) {
                return None;
            }
            if self.interact_object_by_id(kwd, player_id, *id) != ObjectInteractOutcome::None {
                return None;
            }
        }
        for id in at_tile {
            if let Some(object) = self.take_hand_object_by_id(player_id, id) {
                return Some(object);
            }
        }
        None
    }

    /// Индикатор уровня My Pet Dungeon (`start_state == 51`)?
    pub(super) fn is_level_indicator_object(&self, kwd: &KwdFile, object_id: u8) -> bool {
        kwd.objects
            .as_ref()
            .and_then(|objects| objects.get(&object_id))
            .is_some_and(|definition| {
                definition.start_state == MPD_LEVEL_INDICATOR_START_STATE
            })
    }

    /// Порт `GameWorldController.turnLevelIndicator`: повернуть
    /// индикатор на `levels` (клик — вверх, шлёпок — вниз, цикл
    /// 10 → 1 и обратно) и выровнять tool-героев
    /// (`CreaturesController.levelUpTools`). Поля компонента в порте
    /// нет: уровень держится в `additional_mesh` (level − 1;
    /// `None` — начальный 1), `rotation` шагает на 1/10 оборота.
    /// Владельца тайла не проверяем — как в Java, поворачивает любой
    /// кликнувший игрок.
    pub(super) fn turn_level_indicator(
        &mut self,
        kwd: &KwdFile,
        indicator_id: WorldObjectId,
        levels: i32,
    ) -> bool {
        let mut new_level = None;
        if let Some(object) = self
            .objects
            .get_mut(indicator_id.0)
            .and_then(Option::as_mut)
        {
            let level = object
                .additional_mesh
                .map_or(1, |mesh| mesh.saturating_add(1))
                .clamp(1, MAX_CREATURE_LEVEL);
            let next = (i32::from(level) - 1 + levels)
                .rem_euclid(i32::from(MAX_CREATURE_LEVEL))
                + 1;
            object.additional_mesh = Some((next - 1) as u8);
            object.rotation +=
                levels.signum() as f32 * std::f32::consts::TAU / f32::from(MAX_CREATURE_LEVEL);
            new_level = Some(next);
        }
        if let Some(level) = new_level {
            self.level_up_tools(kwd, level);
            true
        } else {
            false
        }
    }

    /// Перехват клика по конкретному объекту (`GameWorldController
    /// .pickUp`): спецпредмет на своей земле активируется и
    /// расходуется, мебель-переключатель своей комнаты переключается,
    /// индикатор уровня поворачивается вверх. Порядок — как в Java.
    pub fn interact_object_by_id(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        id: WorldObjectId,
    ) -> ObjectInteractOutcome {
        let Some(object) = self.objects.get(id.0).and_then(Option::as_ref) else {
            return ObjectInteractOutcome::None;
        };
        let (object_id, position) = (object.object_id, object.position);
        if let Some(tile) = crate::movement::position_tile([position[0], position[2]]) {
            if !self.is_visible_for(player_id, tile.0, tile.1) {
                return ObjectInteractOutcome::None;
            }
        }
        // Спецпредмет на своей земле активируется, а не поднимается.
        if self.activate_special_object(kwd, player_id, id) {
            return ObjectInteractOutcome::Consumed;
        }
        // `GameWorldController.switchRoomFurniture`: клик по переключателю
        // мебели своей комнаты (засов тюрьмы, регулятор выплат Казино)
        // переключает комнату, а не поднимает предмет в руку.
        if object_id == OBJECT_PRISON_DOORBAR_ID
            || object_id == casino::PAY_OUT_ADJUSTER_OBJECT_ID
        {
            let room_owner = crate::movement::position_tile([position[0], position[2]])
                .and_then(|tile| self.tile(tile.0, tile.1))
                .and_then(|state| state.room_id)
                .and_then(|room_index| self.rooms.get(room_index as usize))
                .map(|room| room.owner_id);
            if room_owner == Some(player_id) {
                let switched = if object_id == OBJECT_PRISON_DOORBAR_ID {
                    self.switch_prison_furniture(id)
                } else {
                    self.switch_casino_pay_out(id)
                };
                if switched {
                    return ObjectInteractOutcome::Activated;
                }
            }
        }
        // Индикатор уровня: клик поворачивает вверх, в руку не уходит.
        if self.is_level_indicator_object(kwd, object_id)
            && self.turn_level_indicator(kwd, id, 1)
        {
            return ObjectInteractOutcome::Activated;
        }
        ObjectInteractOutcome::None
    }

    /// The Java view (ObjectViewControl.isPickable) checks pickup flags and
    /// location but deliberately does not check entity ownership. Some specials
    /// and furniture intercept the click before the world ownership check.
    pub fn hand_object_view_pickable(&self, player_id: u8, id: WorldObjectId) -> bool {
        self.hand_object_pickup_tile(player_id, id).is_some()
    }

    fn hand_object_pickup_tile(&self, player_id: u8, id: WorldObjectId) -> Option<(u16,u16)> {
        let object = self.object(id)?;
        let tile = crate::movement::position_tile([object.position[0], object.position[2]])?;
        (self.is_visible_for(player_id, tile.0, tile.1)
            && self.object_is_pick_uppable(object)
            && self.object_location_allows_pickup(object, tile, player_id)).then_some(tile)
    }

    /// Поднять конкретный объект в руку (`GameWorldController
    /// .canPickUpEntity` для предмета): туман, флаг подъёма, владелец
    /// и место — те же проверки, что у тайловой версии.
    pub fn take_hand_object_by_id(
        &mut self,
        player_id: u8,
        id: WorldObjectId,
    ) -> Option<HandObject> {
        let tile = self.hand_object_pickup_tile(player_id,id)?;
        if !self.object_owner_allows_pickup(self.object(id)?, player_id) {
            return None;
        }
        let mut object = self.objects.get_mut(id.0)?.take()?;
        let decay_on_storage_release = self.hand_catalog.object_flags(object.object_id)
            .is_some_and(|flags| flags & object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM != 0);
        if self.release_plain_food(id) && decay_on_storage_release {
            object.decay = Some(Decay { start_time: self.game_time, duration: OBJECT_TIME_TO_LIVE });
        }
        let chicken = self.take_chicken_for_hand(id, decay_on_storage_release);
        if object.loose_gold.is_some() {
            if let Some(piles) = self.loose_gold.get_mut(&tile) {
                piles.retain(|candidate| *candidate != id);
                if piles.is_empty() {
                    self.loose_gold.remove(&tile);
                }
            }
        }
        // `GameWorldController.putToKeeperHand`: предмет покинул карту.
        self.emit_game_event(
            GameEvent::new(GameEventType::PickedUp)
                .about_object(id, object.object_id, object.position),
        );
        let banner = self.pause_held_banner(id).then_some(id);
        let crate_id = self.crate_components.contains_key(&id.0).then_some(id);
        if crate_id.is_some() {
            for storage in self.workshops.values_mut() {
                storage.crates.retain(|entry| entry.object != id);
            }
            self.held_crate_owners.insert(id, object.owner_id);
        }
        let library_item = object.library_item.is_some();
        if library_item {
            // GameWorldController.putToKeeperHand notifies the original room
            // after removing Position. On pickup the shelf must not keep this ID.
            for storage in self.libraries.values_mut() {
                if storage.detach(id) {
                    break;
                }
            }
        }
        let restore_id = crate_id.or_else(|| library_item.then_some(id));
        Some(HandObject { object, chicken: chicken.map(|chicken| (id, chicken)), banner, restore_id })
    }

    /// Порт `DropValidator.canDrop` для предмета: не SOLID, только своя
    /// `OWNABLE`-земля (либо ничейная для `CAN_BE_DROPPED_ON_ANY_LAND`).
    /// PlayerInteractionState.getDropColor and the actual right-click must
    /// consult the same land ownership, terrain and blocking-door rules.
    pub fn hand_object_drop_valid(&self, object: &WorldObject, tile: (u16,u16), player_id: u8) -> bool {
        self.object_can_be_dropped(object, tile, player_id) && !self.drop_is_blocked(tile, false)
    }

    fn object_can_be_dropped(
        &self,
        object: &WorldObject,
        tile: (u16, u16),
        player_id: u8,
    ) -> bool {
        let Some(state) = self.tile(tile.0, tile.1) else {
            return false;
        };
        let flags = self
            .hand_catalog
            .terrain_flags
            .get(&state.terrain_id)
            .copied()
            .unwrap_or(0);
        if flags & terrain_flag::SOLID != 0 {
            return false;
        }
        if state.owner_id == player_id && flags & terrain_flag::OWNABLE != 0 {
            return true;
        }
        if self
            .hand_catalog
            .object_flags(object.object_id)
            .is_some_and(|flags| flags & object_flag::CAN_BE_DROPPED_ON_ANY_LAND != 0)
        {
            let unclaimed = flags & terrain_flag::OWNABLE == 0
                || state.owner_id == NEUTRAL_PLAYER_ID;
            return unclaimed
                && flags & terrain_flag::WATER == 0
                && flags & terrain_flag::LAVA == 0;
        }
        false
    }

    /// Порт `GameWorldController.isDropBlocked`: дверь запрещает сброс
    /// любому, центральные 3×3 Сердца — только не-рабочему существу.
    fn drop_is_blocked(&self, tile: (u16, u16), fighter: bool) -> bool {
        if self.doors_at(tile).any(|(_, door)| !door.blueprint) {
            return true;
        }
        if !fighter {
            return false;
        }
        let Some(state) = self.tile(tile.0, tile.1) else {
            return false;
        };
        let Some(definition) = self
            .hand_catalog
            .room_defs_by_terrain
            .get(&state.terrain_id)
        else {
            return false;
        };
        if definition.tile_construction != TileConstruction::FiveByFiveRotated {
            return false;
        }
        let (terrain_id, owner_id) = (state.terrain_id, state.owner_id);
        for dx in -1i32..=1 {
            for dy in -1i32..=1 {
                let (Ok(x), Ok(y)) = (
                    u16::try_from(i32::from(tile.0) + dx),
                    u16::try_from(i32::from(tile.1) + dy),
                ) else {
                    return false;
                };
                let Some(neighbour) = self.tile(x, y) else {
                    return false;
                };
                if neighbour.terrain_id != terrain_id || neighbour.owner_id != owner_id {
                    return false;
                }
            }
        }
        true
    }

    /// Мини-`KwdFile` для `add_gold`: ему нужны только определения комнат.
    fn hand_kwd(&self) -> KwdFile {
        KwdFile {
            rooms_by_terrain_id: Some(self.hand_catalog.room_defs_by_terrain.clone()),
            ..KwdFile::default()
        }
    }

    /// Порт `GameWorldController.dropGold`: золото, брошенное на существо
    /// с жалованьем (`pay > 0`), — его жалованье из рук (`takePay`:
    /// существо удерживает половину, долг и гнев без жалованья сняты);
    /// иначе Сокровищница получает через `addGold` (владелец комнаты — в
    /// счёт хранителя), остаток — кучей.
    fn drop_gold_object(
        &mut self,
        tile: (u16, u16),
        position: [f32; 2],
        drop_on: Option<WorldCreatureId>,
        player_id: u8,
        amount: i32,
    ) {
        let payee = drop_on.and_then(|id| self.creatures.get_mut(id.0)).filter(|creature| {
            !creature.removed && !creature.hand_carried && creature.pay > 0
        });
        if let Some(creature) = payee {
            // `takePay`: половина суммы в золото существа (Java ограничивает
            // `maxGold`; нуль там у синтетических существ — не ограничиваем).
            let kept = creature.gold.saturating_add(amount / 2);
            creature.gold = if creature.max_gold > 0 { kept.min(creature.max_gold) } else { kept };
            if creature.creature_pay.is_some_and(|pay| pay.unpaid > 0) {
                creature.creature_pay = None;
            }
            if let Some(mood) = creature.mood.as_mut() {
                mood.clear(mood::REASON_NO_PAY);
            }
            return;
        }
        let mut left = amount;
        let mut loose_position = Some(position);
        if let Some(room) = self.tile(tile.0, tile.1).and_then(|state| state.room_id) {
            if self.treasuries.has_gold_control(room) {
                let kwd = self.hand_kwd();
                left = self.add_gold(&kwd, player_id, Some(tile), amount);
                loose_position = None; // Treasury overflow spills anywhere on its tile.
            }
        }
        if left > 0 {
            self.drop_loose_gold_at(tile, left, loose_position);
        }
    }

    /// Порт `GameWorldController.dropLooseGold`: слияние с кучей на тайле,
    /// иначе новая нейтральная куча.
    fn drop_loose_gold_at(&mut self, tile: (u16, u16), amount: i32, position: Option<[f32; 2]>) {
        let pile = self
            .loose_gold
            .get(&tile)
            .and_then(|piles| piles.first().copied());
        if let Some(pile) = pile {
            if let Some(object) = self.objects.get_mut(pile.0).and_then(Option::as_mut) {
                let current = object.loose_gold.unwrap_or(0);
                object.loose_gold = Some(current + amount);
                object.owner_id = NEUTRAL_PLAYER_ID;
                return;
            }
        }
        // `ObjectsController.addLooseGold` сдвигает кучу внутри тайла
        // (`nextFloat(TILE_WIDTH) - TILE_WIDTH / 2`), чтобы кучи не слипались:
        // поиск кучи идёт по позиции сущности, и две кучи на одном тайле
        // должны быть в разных местах.
        let offset = |value: u16| {
            let jitter = crate::map_data::fast_math_next_random_float() - 0.5;
            f32::from(value) + jitter * TILE_WIDTH
        };

        let random_position = [offset(tile.0), offset(tile.1)];
        let [x, z] = position.unwrap_or(random_position);
        self.push_object(WorldObject {
            object_id: OBJECT_GOLD_ID,
            owner_id: NEUTRAL_PLAYER_ID,
            position: [x, FLOOR_HEIGHT, z],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: Some(amount),
            loose_gold_max: None,
            health: self.hand_catalog.gold_health,
            damage: 0,
            regeneration: self.hand_catalog.gold_regeneration,
            regeneration_time: None,
            decay: None,
        });
    }

    /// `GameWorldController.getGold`: куча золота для руки игрока, как её
    /// создаёт `objectsController.addLooseGold(0, 0, amount, maxGold)`
    /// (нейтральная, тайл 0,0, вместимость `maxGold`).
    pub fn hand_gold_object(&self, amount: i32, max_gold: i32) -> WorldObject {
        WorldObject {
            object_id: OBJECT_GOLD_ID,
            owner_id: NEUTRAL_PLAYER_ID,
            position: [0.0, FLOOR_HEIGHT, 0.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: Some(amount),
            loose_gold_max: Some(max_gold),
            health: self.hand_catalog.gold_health,
            damage: 0,
            regeneration: self.hand_catalog.gold_regeneration,
            regeneration_time: None,
            decay: None,
        }
    }

    /// Порт `ObjectsController.addLooseGold(x, y, gold, maxGold)` (Java
    /// `RoomGoldControl.destroy`, `GameWorldController.returnSaleRevenue`):
    /// создать НОВЫЕ кучи по `max_gold` каждая, без слияния с уже лежащими
    /// на тайле. В Java у кучи есть `Gold(gold, maxGold)`; здесь
    /// `WorldObject.loose_gold` хранит только сумму, поэтому сумма режется
    /// на отдельные объекты мира по `max_gold`. При `max_gold <= 0`
    /// создаётся одна куча со всей суммой.
    pub(super) fn add_loose_gold_pile_new(&mut self, tile: (u16, u16), amount: i32, max_gold: i32) {
        if amount <= 0 {
            return;
        }
        let offset = |value: u16| {
            let jitter = crate::map_data::fast_math_next_random_float() - 0.5;
            f32::from(value) + jitter * TILE_WIDTH
        };
        let mut left = amount;
        while left > 0 {
            let pile = if max_gold > 0 { left.min(max_gold) } else { left };
            left -= pile;
            self.push_object(WorldObject {
                object_id: OBJECT_GOLD_ID,
                owner_id: NEUTRAL_PLAYER_ID,
                position: [offset(tile.0), FLOOR_HEIGHT, offset(tile.1)],
                rotation: 0.0,
                additional_mesh: None,
                library_item: None,
                loose_gold: Some(pile),
                loose_gold_max: None,
                health: self.hand_catalog.gold_health,
                damage: 0,
                regeneration: self.hand_catalog.gold_regeneration,
                regeneration_time: None,
                decay: None,
            });
        }
    }

    /// Положить предмет из руки на валидный тайл. Владелец — локальный игрок.
    pub fn drop_hand_object_at(&mut self, object: impl Into<HandObject>, tile: (u16, u16)) -> bool {
        self.drop_hand_object_at_for_player(object, tile, KEEPER1_ID as u8)
    }

    /// Drop an object at tile center without an explicitly pointed entity.
    pub fn drop_hand_object_at_for_player(
        &mut self,
        object: impl Into<HandObject>,
        tile: (u16, u16),
        player_id: u8,
    ) -> bool {
        let position = [f32::from(tile.0), f32::from(tile.1)];
        self.drop_hand_object_at_pick(None, object.into(), tile, position, None, player_id)
    }

    /// Java's drop uses a tile to validate, exact position to place an
    /// object, and a separate pointed entity for feeding or direct wages.
    pub fn drop_hand_object_at_position_for_player(
        &mut self,
        kwd: &KwdFile,
        object: impl Into<HandObject>,
        tile: (u16, u16),
        position: [f32; 2],
        drop_on: Option<WorldCreatureId>,
        player_id: u8,
    ) -> bool {
        self.drop_hand_object_at_pick(Some(kwd), object.into(), tile, position, drop_on, player_id)
    }

    fn drop_hand_object_at_pick(
        &mut self,
        kwd: Option<&KwdFile>,
        held: HandObject,
        tile: (u16, u16),
        [x, z]: [f32; 2],
        drop_on: Option<WorldCreatureId>,
        player_id: u8,
    ) -> bool {
        let HandObject { mut object, chicken, banner, restore_id } = held;
        if !x.is_finite() || !z.is_finite() || tile.0 >= self.width || tile.1 >= self.height {
            return false;
        }
        if !self.hand_object_drop_valid(&object, tile, player_id) {
            return false;
        }

        self.emit_game_event(GameEvent::new(GameEventType::Dropped)
            .about_object_type(object.object_id, [x, 0.0, z]));
        if let Some(gold) = object.loose_gold.take() {
            self.drop_gold_object(tile, [x, z], drop_on, player_id, gold);
            return true;
        }
        if let Some((kwd, id)) = kwd.zip(drop_on) {
            let eats_chickens = self.creatures.get(id.0).is_some_and(|creature| {
                !creature.removed && !creature.hand_carried && creature.hunger_fill > 0
            });
            let food = kwd.objects.as_ref().and_then(|objects| objects.get(&object.object_id))
                .is_some_and(|definition| definition.has_flag(object_flag::OBJECT_TYPE_FOOD));
            if eats_chickens && food {
                if object.health.is_some() {
                    self.apply_eaten_food(kwd, id, self.game_time);
                }
                return true;
            }
        }

        object.position = [x, FLOOR_HEIGHT, z];
        object.rotation = 0.0;
        if let Some(id) = restore_id {
            self.held_crate_owners.remove(&id);
            self.objects[id.0] = Some(object);
        } else if let Some(id) = banner {
            self.restore_held_banner(id, object, tile);
        } else if let Some((id, chicken)) = chicken {
            self.objects[id.0] = Some(object);
            self.restore_chicken_from_hand(id, chicken);
        } else {
            self.push_object(object);
        }
        true
    }

    /// Загруженные ловушки в порядке `Thing.Trap` (`TrapsController`).
    pub fn traps(&self) -> &[WorldTrap] {
        &self.traps
    }

    /// `Thing.Object.trigger_id` для объекта карты (0/None — триггера нет).
    pub fn object_trigger_id(&self, id: WorldObjectId) -> Option<u16> {
        self.object_trigger_ids.get(&id).copied().filter(|&trigger| trigger != 0)
    }

    /// Все `Thing.Object.trigger_id` в порядке загрузки.
    pub fn object_trigger_ids(&self) -> impl Iterator<Item = (WorldObjectId, u16)> + '_ {
        self.object_trigger_ids
            .iter()
            .map(|(&id, &trigger)| (id, trigger))
    }

    /// `Thing.Door.trigger_id` для двери (None — триггера нет).
    pub fn door_trigger_id(&self, id: WorldDoorId) -> Option<u16> {
        self.door_trigger_ids
            .iter()
            .find_map(|&(candidate, trigger)| (candidate == id).then_some(trigger))
    }

    /// Все `Thing.Door.trigger_id` в порядке `Thing.Door`.
    pub fn door_trigger_ids(&self) -> impl Iterator<Item = (WorldDoorId, u16)> + '_ {
        self.door_trigger_ids.iter().copied()
    }

    /// Порт `LevelInfo.getActionPoints()` (`Thing.ActionPoint`).
    pub fn action_points(&self) -> &[WorldActionPoint] {
        &self.action_points
    }

    pub fn action_point(&self, index: usize) -> Option<&WorldActionPoint> {
        self.action_points.get(index)
    }

    /// Порт `CreaturesController.getParties()` (`Thing.HeroParty`).
    pub fn hero_parties(&self) -> &[WorldHeroParty] {
        &self.hero_parties
    }

    /// Летящие выстрелы (`ShotSystem`) в порядке создания.
    pub fn shots(&self) -> &[WorldShot] {
        &self.shots
    }

    /// Поднятые тревоги в порядке создания.
    pub fn alarms(&self) -> &[shots::WorldAlarm] {
        &self.alarms
    }

    /// Активные дрожания земли в порядке создания.
    pub fn tremors(&self) -> &[shots::WorldTremor] {
        &self.tremors
    }

    /// Горящие Инферно в порядке создания.
    pub fn infernos(&self) -> &[shots::WorldInferno] {
        &self.infernos
    }

    fn push_object(&mut self, object: WorldObject) -> WorldObjectId {
        let id = WorldObjectId(self.objects.len());
        if object.loose_gold.is_some() {
            if let Some(tile) = crate::movement::position_tile([object.position[0], object.position[2]]) {
                self.loose_gold.entry(tile).or_default().push(id);
            }
        }
        self.objects.push(Some(object));
        id
    }

    /// Порт `ObjectsController.loadObjects` (Thing.Object).
    fn load_things_objects(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        for thing in things {
            let ok_assets::kwd::things::Thing::Object(object) = thing else {
                continue;
            };
            // Порт `levelInfo.getPlayer(object.getPlayerId()) == null`.
            if !self.players.contains(&object.player_id) {
                continue;
            }
            let flags = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object.object_id))
                .map_or(0, |definition| definition.flags);
            let spellbook = flags & object_flag::OBJECT_TYPE_SPELL_BOOK != 0;
            let library_item = if flags & object_flag::OBJECT_TYPE_GOLD != 0 {
                None // ObjectsController.getObjectType проверяет золото первым.
            } else if spellbook {
                Some(LibraryItem::SpellBook {
                    kind: ResearchableType::Spell,
                    id: object.keeper_spell_id as i16,
                })
            } else if flags & object_flag::OBJECT_TYPE_SPECIAL != 0 {
                Some(LibraryItem::Special)
            } else {
                None
            };
            let id = self.push_object(WorldObject {
                object_id: object.object_id,
                owner_id: object.player_id,
                position: [
                    object.pos_x as f32,
                    object_position_y(object.object_id) + if spellbook { 1.0 } else { 0.0 },
                    object.pos_y as f32,
                ],
                rotation: 0.0,
                additional_mesh: None,
                library_item,
                loose_gold: (flags & object_flag::OBJECT_TYPE_GOLD != 0).then_some(object.money_amount),
                loose_gold_max: None,
                health: object_health(kwd, object.object_id),
                damage: 0,
                regeneration: object_regeneration(kwd, object.object_id),
                regeneration_time: None,
                decay: None,
            });
            // Java ObjectsController.loadObject(Thing.Object) passes SPELL
            // and keeperSpellId for authored objects. A Crate component is
            // independent of PLACEABLE and of the model's manufacture uses.
            if flags & object_flag::OBJECT_TYPE_CRATE != 0 {
                self.crate_components.insert(
                    id.0,
                    manufacture::CrateComponent {
                        kind: ResearchableType::Spell,
                        type_id: object.keeper_spell_id as i16,
                    },
                );
            }
            // `Thing.Object.trigger_id`: корень триггера экземпляра.
            if object.trigger_id != 0 {
                self.object_trigger_ids.insert(id, object.trigger_id);
            }
        }
    }

    /// Привязать `Thing.Door.trigger_id` к загруженным дверям.
    ///
    /// Двери создаются в `WorldDoors` (модуль `doors`), но стабильный
    /// `WorldDoorId` доступен через `doors_at`; дверь на тайле одна, поэтому
    /// ключ — позиция + `door_id` + владелец. Как `DoorTriggerLogicController`,
    /// храним только ненулевые корни в порядке `Thing.Door`.
    fn load_door_trigger_ids(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        let mut used: HashSet<WorldDoorId> = HashSet::new();
        let mut bindings = Vec::new();
        for thing in things {
            let ok_assets::kwd::things::Thing::Door(door) = thing else {
                continue;
            };
            if door.trigger_id == 0 {
                continue;
            }
            let (Ok(x), Ok(y)) = (u16::try_from(door.pos_x), u16::try_from(door.pos_y)) else {
                continue;
            };
            let candidate = self
                .doors_at((x, y))
                .find(|(id, live)| {
                    !used.contains(id)
                        && live.door_id == door.door_id
                        && live.owner_id == door.player_id
                })
                .map(|(id, _)| id);
            if let Some(id) = candidate {
                used.insert(id);
                bindings.push((id, door.trigger_id));
            }
        }
        self.door_trigger_ids = bindings;
    }

    /// Порт `LevelInfo.getActionPoints()`: данные `Thing.ActionPoint`.
    fn load_action_points(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        for thing in things {
            let ok_assets::kwd::things::Thing::ActionPoint(point) = thing else {
                continue;
            };
            self.action_points.push(WorldActionPoint {
                start_x: point.start_x,
                start_y: point.start_y,
                end_x: point.end_x,
                end_y: point.end_y,
                wait_delay: point.wait_delay,
                flags: point.flags,
                trigger_id: point.trigger_id,
                id: point.id,
                next_waypoint_id: point.next_waypoint_id,
                name: point.name.clone(),
            });
        }
    }

    /// Порт `CreaturesController.getParties()`: описания `Thing.HeroParty`.
    fn load_hero_parties(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        for thing in things {
            let ok_assets::kwd::things::Thing::HeroParty(party) = thing else {
                continue;
            };
            self.hero_parties.push(WorldHeroParty {
                trigger_id: party.trigger_id,
                party_id: party.id,
                name: party.name.clone(),
                member_count: party.hero_party_members.len(),
                created: false,
                first_members: Vec::new(),
            });
        }
    }

    /// Порт `AbstractRoomController.constructObjects` и наследников.
    fn construct_room_objects(&mut self, kwd: &KwdFile) {
        let mut spawned: Vec<WorldObject> = Vec::new();
        let mut coops: BTreeMap<u32, Vec<WorldObjectId>> = BTreeMap::new();

        for (room_index, room) in self.rooms.iter().enumerate() {
            let Some(room_def) = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&room.terrain_id))
            else {
                continue;
            };

            // `FiveByFiveRotatedController.constructObjects` не вызывает super.
            if room.room_id == 5 {
                if !room.destroyed {
                    let Some((center_x, center_y)) = room.center() else {
                        continue;
                    };
                    let owner = room.owner_id;
                    let mut heart_object = |object_id: u8, rotation: f32| {
                        spawned.push(WorldObject {
                            object_id,
                            owner_id: owner,
                            position: [
                                center_x as f32,
                                object_position_y(object_id),
                                center_y as f32,
                            ],
                            rotation,
                            additional_mesh: None,
                            library_item: None,
                            loose_gold: None,
                            loose_gold_max: None,
                            health: object_health(kwd, object_id),
                            damage: 0,
                            regeneration: object_regeneration(kwd, object_id),
                            regeneration_time: None,
                            decay: None,
                        });
                    };
                    heart_object(OBJECT_HEART_ID, 0.0);
                    heart_object(OBJECT_PLUG_ID, 0.0);
                    heart_object(OBJECT_ARCHES_ID, 0.0);
                    heart_object(OBJECT_BIG_STEPS_ID, 0.0);
                    heart_object(OBJECT_BIG_STEPS_ID, -std::f32::consts::TAU / 3.0);
                    heart_object(OBJECT_BIG_STEPS_ID, std::f32::consts::TAU / 3.0);
                }
                continue;
            }

            // `BridgeController.constructObjects` — пусто (строятся quad-тайлами).
            if room_def.tile_construction == TileConstruction::Quad {
                continue;
            }

            let mut library = (room.room_id == LIBRARY_ROOM_ID).then(LibraryStorage::default);
            // Мебель пола, objects[0..3].
            let has_floor_objects =
                room_def.objects[0] > 0 || room_def.objects[1] > 0 || room_def.objects[2] > 0;
            // `HatcheryController.isFloorFurnitureEnabled`: курятники без SPECIAL_TILES.
            let floor_furniture_enabled =
                room_def.flags & room_flag::SPECIAL_TILES != 0 || room.room_id == hatchery::HATCHERY_ROOM_ID;
            if floor_furniture_enabled && has_floor_objects {
                if let Some(matrix) = room.matrix() {
                    let layout = room_object_layout(room.room_id);
                    let mut object_map = vec![vec![false; matrix.height()]; matrix.width()];
                    let mut index: i32 = -1;
                    for x in 0..matrix.width() {
                        for y in 0..matrix.height() {
                            if !matrix.map[x][y] || !matrix.all_neighbours(x, y) {
                                continue;
                            }
                            let at = |dx: i32, dy: i32| -> bool {
                                let nx = x as i32 + dx;
                                let ny = y as i32 + dy;
                                if nx < 0 || ny < 0 {
                                    return false;
                                }
                                object_map
                                    .get(nx as usize)
                                    .and_then(|column| column.get(ny as usize))
                                    .copied()
                                    .unwrap_or(false)
                            };
                            let n = at(0, -1);
                            let ne = at(1, -1);
                            let e = at(1, 0);
                            let se = at(1, 1);
                            let s = at(0, 1);
                            let sw = at(-1, 1);
                            let w = at(-1, 0);
                            let nw = at(-1, -1);
                            if layout == RoomObjectLayout::AllowDiagonalNeighbourOnly
                                && (n || e || s || w)
                            {
                                continue;
                            }
                            if layout == RoomObjectLayout::Isolated
                                && (n || e || s || w || ne || se || sw || nw)
                            {
                                continue;
                            }
                            loop {
                                if index > 1 {
                                    index = -1;
                                }
                                index += 1;
                                if room_def.objects[index as usize] != 0 {
                                    break;
                                }
                            }
                            object_map[x][y] = true;
                            let object_id = room_def.objects[index as usize];
                            let tile = (
                                (matrix.start_x + x as i32) as u16,
                                (matrix.start_y + y as i32) as u16,
                            );
                            if let Some(storage) = &mut library {
                                let furniture = WorldObjectId(self.objects.len() + spawned.len());
                                storage.add_shelf(tile, furniture);
                            }
                            if room.room_id == hatchery::HATCHERY_ROOM_ID {
                                coops
                                    .entry(room_index as u32)
                                    .or_default()
                                    .push(WorldObjectId(self.objects.len() + spawned.len()));
                            }
                            // LibraryController: вариант шкафа из координат тайла,
                            // нечётные ряды повёрнуты на π.
                            let bookcase = library.is_some() && object_id == OBJECT_BOOKCASE_ID;
                            spawned.push(WorldObject {
                                object_id,
                                owner_id: 0,
                                position: [
                                    f32::from(tile.0),
                                    object_position_y(object_id),
                                    f32::from(tile.1),
                                ],
                                rotation: if bookcase {
                                    f32::from(tile.1 & 1) * std::f32::consts::PI
                                } else {
                                    0.0
                                },
                                additional_mesh: bookcase.then(|| {
                                    get_tile_random((i32::from(tile.0), i32::from(tile.1)), 3) as u8
                                }),
                                library_item: None,
                                loose_gold: None,
                                loose_gold_max: None,
                                health: object_health(kwd, object_id),
                                damage: 0,
                                regeneration: object_regeneration(kwd, object_id),
                                regeneration_time: None,
                                decay: None,
                            });
                        }
                    }
                }
            }

            // Мебель стен, objects[3..6] (список до первого нуля).
            let mut wall_objects: Vec<u8> = Vec::with_capacity(3);
            for &object_id in &room_def.objects[3..6] {
                if object_id == 0 {
                    break;
                }
                wall_objects.push(object_id);
            }
            if !wall_objects.is_empty() {
                for (p, direction) in find_wall_furniture_tiles(room, room_def) {
                    if let Some(storage) = &mut library {
                        storage.add_wall_furniture(p, WorldObjectId(self.objects.len() + spawned.len()));
                    }
                    let choice =
                        get_tile_random((p.0 as i32, p.1 as i32), wall_objects.len() as i32);
                    let object_id = wall_objects[choice as usize];
                    // `WallSection.getWallNeighbour` (игровое направление).
                    let (wall_x, wall_y) = match direction {
                        WallDirection::North => (p.0 as i32, p.1 as i32 + 1),
                        WallDirection::East => (p.0 as i32 - 1, p.1 as i32),
                        WallDirection::South => (p.0 as i32, p.1 as i32 - 1),
                        WallDirection::West => (p.0 as i32 + 1, p.1 as i32),
                    };
                    // `TortureChamberController.constructWallObject`:
                    // стенное колесо — дальше и выше обычной мебели
                    // стен, подставка углей/воды — ближе к тайлу, а
                    // колесо над ней ставится дополнительно.
                    let is_torture_room =
                        room_def.name.eq_ignore_ascii_case("Torture Chamber");
                    let (distance, height_above_floor) = if is_torture_room
                        && object_id == OBJECT_TORTURE_WHEEL_ID
                    {
                        (WALL_WHEEL_DISTANCE, WALL_WHEEL_HEIGHT)
                    } else if is_torture_room
                        && (object_id == OBJECT_TORTURE_COALS_ID
                            || object_id == OBJECT_TORTURE_WATER_ID)
                    {
                        (TROUGH_DISTANCE, 0.0)
                    } else {
                        (WALL_OBJECT_DISTANCE, 0.0)
                    };
                    let rotation = direction.angle() + std::f32::consts::PI;
                    spawned.push(WorldObject {
                        object_id,
                        owner_id: 0,
                        position: [
                            p.0 as f32 + (wall_x - p.0 as i32) as f32 * distance,
                            object_position_y(object_id) + height_above_floor,
                            p.1 as f32 + (wall_y - p.1 as i32) as f32 * distance,
                        ],
                        rotation,
                        additional_mesh: None,
                        library_item: None,
                        loose_gold: None,
                        loose_gold_max: None,
                        health: object_health(kwd, object_id),
                        damage: 0,
                        regeneration: object_regeneration(kwd, object_id),
                        regeneration_time: None,
                        decay: None,
                    });
                    if is_torture_room
                        && (object_id == OBJECT_TORTURE_COALS_ID
                            || object_id == OBJECT_TORTURE_WATER_ID)
                    {
                        spawned.push(WorldObject {
                            object_id: OBJECT_TORTURE_WHEEL_ID,
                            owner_id: 0,
                            position: [
                                p.0 as f32
                                    + (wall_x - p.0 as i32) as f32 * WALL_WHEEL_DISTANCE,
                                object_position_y(OBJECT_TORTURE_WHEEL_ID)
                                    + WALL_WHEEL_HEIGHT,
                                p.1 as f32
                                    + (wall_y - p.1 as i32) as f32 * WALL_WHEEL_DISTANCE,
                            ],
                            rotation,
                            additional_mesh: None,
                            library_item: None,
                            loose_gold: None,
                            loose_gold_max: None,
                            health: object_health(kwd, OBJECT_TORTURE_WHEEL_ID),
                            damage: 0,
                            regeneration: object_regeneration(kwd, OBJECT_TORTURE_WHEEL_ID),
                            regeneration_time: None,
                            decay: None,
                        });
                    }
                }
            }

            // `PrisonController.constructObjects`: дверь и засов.
            if room.room_id == 11 {
                let inside = room.inside_coordinates();
                for &(x, y) in &room.coordinates {
                    if inside.contains(&(x, y + 1)) {
                        for object_id in [OBJECT_PRISON_DOOR_ID, OBJECT_PRISON_DOORBAR_ID] {
                            spawned.push(WorldObject {
                                object_id,
                                owner_id: room.owner_id,
                                position: [x as f32, object_position_y(object_id), y as f32],
                                rotation: 0.0,
                                additional_mesh: None,
                                library_item: None,
                                loose_gold: None,
                                loose_gold_max: None,
                                health: object_health(kwd, object_id),
                                damage: 0,
                                regeneration: object_regeneration(kwd, object_id),
                                regeneration_time: None,
                                decay: None,
                            });
                        }
                        break;
                    }
                }
            }
            if let Some(library) = library {
                self.libraries.insert(room_index as u32, library);
            }
        }

        self.objects.extend(spawned.into_iter().map(Some));
        // `GraveyardController.constructObjects`: склепы Кладбищ поверх
        // обычной мебели (room_id 14).
        for room_index in 0..self.rooms.len() {
            if self.rooms[room_index].room_id == 14 {
                self.construct_one_graveyard_crypts(kwd, room_index as u32);
            }
        }
        // `CasinoController.constructObjects`: переключатель выплат и
        // колёса рулетки поверх обычной мебели Казино.
        self.construct_casino_objects(kwd);
        self.init_hatcheries(coops);
        self.init_lairs();
        self.init_treasuries(kwd);
        // Как `GameWorldController`: комнаты и их вместимость золота уже
        // загружены, теперь стартовое золото кладётся в Сердце.
        self.init_player_money(kwd);
    }

    pub fn tile(&self, x: u16, y: u16) -> Option<&TileState> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.tiles
            .get(y as usize * self.width as usize + x as usize)
    }

    pub fn tile_mut(&mut self, x: u16, y: u16) -> Option<&mut TileState> {
        if x >= self.width || y >= self.height {
            return None;
        }
        if let Some(writes) = &mut self.map_snapshot_writes {
            writes.push((x, y));
        }
        let w = self.width as usize;
        self.tiles.get_mut(y as usize * w + x as usize)
    }

    pub(crate) fn track_map_snapshot_writes(&mut self) {
        self.map_snapshot_writes = Some(Vec::new());
    }

    pub(crate) fn take_map_snapshot_writes(&mut self) -> Vec<(u16, u16)> {
        self.map_snapshot_writes.as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub(crate) fn map_snapshot_variables(&self) -> BTreeMap<i32, i32> {
        self.level_variables.clone()
    }

    /// Изменяемое существо по стабильному id. Нужно движку триггеров
    /// (`SET_OBJECTIVE` пишет `hero_objective_*`), который живёт в корне
    /// крейта и поле `creatures` мира не видит.
    pub(crate) fn creature_mut(
        &mut self,
        id: WorldCreatureId,
    ) -> Option<&mut WorldCreature> {
        self.creatures.get_mut(id.0)
    }

    /// Состояние AI существа без доступа к полю из корня крейта
    /// (условие `CREATURE_STUNNED` только читает через `WorldCreature::ai_state`).
    #[cfg(test)]
    pub(crate) fn set_creature_ai_state(
        &mut self,
        id: WorldCreatureId,
        state: Option<AiState>,
    ) {
        if let Some(creature) = self.creatures.get_mut(id.0) {
            if !creature.removed {
                creature.ai_state = state;
            }
        }
    }

    /// Optional observation callbacks for damage_tile, distinct from the
    /// campaign TriggerSystem's synchronous world-mutating handlers.
    pub fn set_breach_callbacks(
        &mut self,
        on_dungeon_breach: Option<Box<dyn FnMut(u8) + 'static>>,
        on_enemy_breach: Option<Box<dyn FnMut(u8) + 'static>>,
    ) {
        self.on_dungeon_breach = on_dungeon_breach;
        self.on_enemy_breach = on_enemy_breach;
    }

    /// Whether any optional breach observation callbacks are registered.
    pub fn has_breach_callbacks(&self) -> bool {
        self.on_dungeon_breach.is_some() || self.on_enemy_breach.is_some()
    }

    pub fn terrain<'a>(
        &self,
        kwd: &'a KwdFile,
        tile: &TileState,
    ) -> Option<&'a ok_assets::kwd::terrain::Terrain> {
        kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id)
    }

    /// `AbstractRoomInformation.getHealthPercent` для комнаты.
    pub fn room_health_percent(&self, room_index: u32) -> i32 {
        self.rooms
            .get(room_index as usize)
            .map_or(0, RoomInstance::health_percent)
    }

    /// `RoomTextParser` для комнаты: все значения, которые подсказка берёт
    /// из мира. Хранилища читаются из контроллеров комнаты (`IRoomInformation`):
    /// Сокровищница/Сердце — золото, Библиотека — полки и исследователи,
    /// Тюрьма — пленники; остальные типы в порте без контроллера вместимости
    /// (0, как `getMaxCapacity` без object control).
    pub fn room_text_capacities(&self, kwd: &KwdFile, room_index: u32) -> RoomCapacities {
        let mut capacities = RoomCapacities {
            health_percent: self.room_health_percent(room_index),
            ..RoomCapacities::default()
        };
        if let Some(treasury) = self.treasury(room_index) {
            capacities.used_gold = treasury.used_capacity();
            capacities.max_gold = treasury.max_capacity();
            capacities.used = treasury.used_capacity();
            capacities.max = treasury.max_capacity();
        }
        if let Some(hatchery) = self.hatchery(room_index) {
            capacities.used = hatchery.used_capacity;
            capacities.max = hatchery.max_capacity;
        }
        if let Some(lair) = self.lair(room_index) {
            capacities.used = lair.used_capacity() as i32;
            capacities.max = lair.max_capacity() as i32;
        }
        if let Some(library) = self.library(room_index) {
            // Хранилище по умолчанию — исследователи; полки отдельно
            // (`hasShelves` в подсказке).
            capacities.used = self.library_researcher_count(room_index);
            capacities.max = library.researcher_capacity() as i32;
            capacities.used_spell_book = library.used_capacity() as i32;
            capacities.max_spell_book = library.max_capacity() as i32;
            capacities.used_researcher = capacities.used;
            capacities.max_researcher = capacities.max;
        }
        if self.has_prison_storage(room_index) {
            capacities.used = self.prison_prisoner_count(room_index);
            capacities.max = self.prison_capacity(room_index);
            capacities.prison_open = self.prison_open(room_index);
        }
        // Посты работы: в Java у каждой комнаты свой `Room*Control` со
        // `Storage.maxCapacity = objectsPerTile * accessibleTiles`. Для
        // Сторожевой и Храма вместимость считается по тайлам (1 занятый
        // на тайл), занятость — существа с задачей комнаты.
        if let Some(room) = self.rooms.get(room_index as usize) {
            match room.room_id {
                // Guard Room: 1 страж на тайл.
                9 => {
                    capacities.used = self.creatures_on_task(room_index, TaskRoom::Guard);
                    capacities.max = room.coordinates.len() as i32;
                }
                // Temple: тайлы вне бассейна жертвоприношений.
                13 => {
                    capacities.used = self.creatures_on_task(room_index, TaskRoom::Pray);
                    capacities.max = room.coordinates.len() as i32
                        - room.inside_coordinates().len() as i32;
                }
                // Workshop: верстаки (`RoomManufacturerControl`).
                10 => {
                    capacities.used = self.creatures_on_task(room_index, TaskRoom::Manufacture);
                    capacities.max = self
                        .workshops
                        .get(&room_index)
                        .map_or(0, |storage| storage.bench_capacity);
                }
                // Training Room: манекены/мишени плюс один.
                7 => {
                    capacities.used = self.creatures_on_task(room_index, TaskRoom::Train);
                    capacities.max = self.training_capacity(kwd, room_index);
                }
                _ => {}
            }
        }
        capacities
    }

    /// Существа с задачей комнаты (`RoomObjectControl`-хранилища).
    fn creatures_on_task(&self, room_index: u32, task: TaskRoom) -> i32 {
        self.creatures
            .iter()
            .filter(|creature| !creature.removed)
            .filter(|creature| match task {
                TaskRoom::Guard => creature
                    .guard_work
                    .is_some_and(|work| work.room_index == room_index),
                TaskRoom::Pray => creature
                    .pray_work
                    .is_some_and(|work| work.room_index == room_index),
                TaskRoom::Manufacture => creature
                    .manufacture_work
                    .is_some_and(|work| work.room_index == room_index),
                TaskRoom::Train => creature
                    .train_work
                    .is_some_and(|work| work.room_index == room_index),
            })
            .count() as i32
    }

    /// `RoomResearcherControl.getCurrentCapacity`: исследователи,
    /// занятые работой в библиотеке (зарезервированные места).
    fn library_researcher_count(&self, room_index: u32) -> i32 {
        self.creatures
            .iter()
            .filter(|creature| !creature.removed)
            .filter(|creature| {
                creature
                    .research_work
                    .is_some_and(|work| work.room_index == room_index)
            })
            .count() as i32
    }

    /// Порт `gameController.getLevelVariable` — значение переменной уровня
    /// или 0, если её нет (как в оригинале).
    pub fn level_variable(&self, id: i32) -> i32 {
        self.explicit_level_variable(id).unwrap_or(0)
    }

    /// Distinguish an explicitly configured zero from an omitted variable.
    pub fn explicit_level_variable(&self, id: i32) -> Option<i32> {
        self.level_variables.get(&id).copied()
    }

    fn has_flag(kwd: &KwdFile, terrain_id: u8, flag: u32) -> bool {
        kwd.terrain_tiles
            .as_ref()
            .and_then(|t| t.get(&terrain_id))
            .map(|t| t.has_flag(flag))
            .unwrap_or(false)
    }

    /// Порт части `MapTileController.setAttributesFromTerrain`:
    /// `FastMath.nextRandomInt(0, textureFrames - 1)` для `RANDOM_TEXTURE`.
    /// Террейн без флага сохраняет прежний индекс (Java не сбрасывает поле).
    fn random_texture_index(terrain: &ok_assets::kwd::terrain::Terrain) -> i32 {
        if terrain.has_flag(terrain_flag::RANDOM_TEXTURE) && terrain.texture_frames > 0 {
            crate::map_data::fast_math_next_random_int(0, i32::from(terrain.texture_frames) - 1)
        } else {
            0
        }
    }

    /// Порт `loadRooms`/`loadRoom`: flood-fill комнат (без диагоналей).
    pub fn load_room(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        thing: Option<&ok_assets::kwd::things::RoomThing>,
    ) {
        self.load_room_inner(kwd, x, y, thing, false);
    }

    /// Rebuild an affected room from its unbound tiles. An adjacent working
    /// controller (including a neighbor of another keeper) is not displaced.
    fn reload_room_after_removal(&mut self, kwd: &KwdFile, x: u16, y: u16) {
        self.load_room_inner(kwd, x, y, None, true);
    }

    fn load_room_inner(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        thing: Option<&ok_assets::kwd::things::RoomThing>,
        rebuilding: bool,
    ) {
        let Some(tile) = self.tile(x, y) else {
            return;
        };
        if !Self::has_flag(kwd, tile.terrain_id, terrain_flag::ROOM) {
            return;
        }
        if tile.room_id.is_some() {
            return;
        }

        let terrain_id = tile.terrain_id;
        let owner_id = tile.owner_id;
        // Порт `kwdFile.getRoomByTerrain(terrainId)` — поиск по terrain id,
        // не по room id.
        let room_catalog = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&terrain_id))
            .cloned();

        let mut instance = RoomInstance {
            room_id: room_catalog.as_ref().map(|r| r.room_id).unwrap_or(0),
            terrain_id,
            has_thing: thing.is_some(),
            // Порт `new RoomInstance(room, thing)`: без Thing.Room
            // `initialHealth = 100`, direction = null.
            direction: thing.map(|t| t.direction),
            initial_health: thing.map(|t| t.initial_health).unwrap_or(100),
            coordinates: Vec::new(),
            owner_id,
            health: 0,
            max_health: 0,
            destroyed: false,
            wall_sections: Vec::new(),
        };
        // Порт MapController.loadRoom:
        // `room == getDungeonHeart() && (owner == null || owner.isDestroyed()
        //  || initialHealth == 0)`.
        // owner — игрок уровня по ownerId тайла (нейтральный/отсутствующий
        // игрок даёт null); `isDestroyed()` у Keeper на старте всегда false.
        let is_heart = instance.room_id == 5;
        if is_heart {
            let owner_missing = !self.players.contains(&owner_id);
            instance.destroyed = owner_missing || instance.initial_health == 0;
        }

        self.find_room(kwd, x, y, &mut instance, rebuilding);
        Self::finish_room(&mut instance);
        // Порт `MapController.loadRoom`: `WallSection.findWallSections`
        // вызывается для каждой комнаты (`hasRoomWalls` — только оптимизация
        // вида; она отсекает комнаты, у которых стен быть не может).
        instance.wall_sections = self.find_wall_sections(kwd, &instance);

        let room_index = self.rooms.len() as u32;
        for (cx, cy) in &instance.coordinates {
            if let Some(t) = self.tile_mut(*cx, *cy) {
                instance.health += t.health;
                instance.max_health += t.max_health;
                t.room_id = Some(room_index);
            }
        }
        let kind = instance.room_id;
        self.rooms.push(instance);
        self.note_portal_acquisition(room_index, kind);
    }

    /// Привести координаты комнаты к порядку `EntityInstance.PointComparator`
    /// (сначала y, затем x): Java хранит их в `TreeSet`. Этот порядок важен
    /// для `WallSection.findWallSections` (обход «вправо» от стены) и
    /// `getReferenceTile` (первый тайл). Вызывается после каждого изменения
    /// набора координат.
    pub(crate) fn finish_room(room: &mut RoomInstance) {
        room.coordinates.sort_unstable_by_key(|&(x, y)| (y, x));
    }

    /// Порт `findRoom`: рекурсивный flood-fill по 4 сторонам.
    fn find_room(
        &self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        instance: &mut RoomInstance,
        rebuilding: bool,
    ) {
        let Some(tile) = self.tile(x, y) else {
            return;
        };
        if !Self::has_flag(kwd, tile.terrain_id, terrain_flag::ROOM) {
            return;
        }
        if rebuilding && (tile.room_id.is_some() || tile.owner_id != instance.owner_id) {
            return;
        }
        if instance.coordinates.contains(&(x, y)) {
            return;
        }
        if instance.terrain_id != tile.terrain_id {
            return;
        }
        instance.coordinates.push((x, y));
        if y > 0 {
            self.find_room(kwd, x, y - 1, instance, rebuilding);
        }
        if x + 1 < self.width {
            self.find_room(kwd, x + 1, y, instance, rebuilding);
        }
        if y + 1 < self.height {
            self.find_room(kwd, x, y + 1, instance, rebuilding);
        }
        if x > 0 {
            self.find_room(kwd, x - 1, y, instance, rebuilding);
        }
    }

    /// Порт `WallSection.findWallSections`: непрерывные секции стен,
    /// смотрящие в одну сторону.
    fn find_wall_sections(&self, kwd: &KwdFile, instance: &RoomInstance) -> Vec<WallSection> {
        let coords: HashSet<(u16, u16)> = instance.coordinates.iter().copied().collect();
        let mut sections = Vec::new();
        let mut already_walled: HashMap<(u16, u16), HashSet<WallDirection>> = HashMap::new();

        for &p in &instance.coordinates {
            // Порт `findWallSections`: обход NORTH, EAST, SOUTH, WEST
            // (не порядок объявления enum — именно этот).
            for direction in [
                WallDirection::North,
                WallDirection::East,
                WallDirection::South,
                WallDirection::West,
            ] {
                self.traverse_room_walls(
                    kwd,
                    &coords,
                    p,
                    direction,
                    &mut sections,
                    &mut already_walled,
                );
            }
        }
        sections
    }

    /// Порт `WallSection.traverseRoomWalls`.
    fn traverse_room_walls(
        &self,
        kwd: &KwdFile,
        coords: &HashSet<(u16, u16)>,
        p: (u16, u16),
        direction: WallDirection,
        sections: &mut Vec<WallSection>,
        already_walled: &mut HashMap<(u16, u16), HashSet<WallDirection>>,
    ) {
        let known = already_walled.get(&p);
        if known.is_none_or(|set| !set.contains(&direction)) {
            let section = self.get_room_walls(kwd, coords, p, direction);
            if !section.is_empty() {
                for &section_point in &section {
                    already_walled
                        .entry(section_point)
                        .or_default()
                        .insert(direction);
                }
                sections.push(WallSection {
                    direction,
                    coordinates: section,
                });
            }
        }
    }

    /// Порт `WallSection.getRoomWalls`: рекурсивно идёт вдоль стены
    /// («вправо» от направления) и собирает тайлы комнаты.
    fn get_room_walls(
        &self,
        kwd: &KwdFile,
        coords: &HashSet<(u16, u16)>,
        p: (u16, u16),
        direction: WallDirection,
    ) -> Vec<(u16, u16)> {
        let (wx, wy) = wall_neighbour(p, direction);
        // Java `getTile` вернул бы null и упал на `getTerrainId()`;
        // на краю карты считаем, что стены нет.
        if wx < 0 || wy < 0 {
            return Vec::new();
        }
        let Some(tile) = self.tile(wx as u16, wy as u16) else {
            return Vec::new();
        };
        if !Self::has_flag(kwd, tile.terrain_id, terrain_flag::SOLID)
            || !Self::has_flag(kwd, tile.terrain_id, terrain_flag::ALLOW_ROOM_WALLS)
        {
            return Vec::new();
        }

        let mut wall_points = vec![p];
        let (nx, ny) = next_wall_point(p, direction);
        if nx >= 0 && ny >= 0 && coords.contains(&(nx as u16, ny as u16)) {
            wall_points.extend(self.get_room_walls(kwd, coords, (nx as u16, ny as u16), direction));
        }
        wall_points
    }

    fn apply_damage(tile: &mut TileState, damage: i32) -> bool {
        tile.health = (tile.health - damage).max(0);
        tile.health == 0
    }

    fn apply_healing(tile: &mut TileState, healing: i32) -> bool {
        tile.health = ((tile.health as i64 + healing as i64).min(tile.max_health as i64)) as i32;
        tile.is_at_full_health()
    }

    fn mark_dirty(&mut self, kwd: &KwdFile, x: u16, y: u16) {
        self.dirty_tiles.push((x, y));
        self.fall_unsupported_doors(kwd, (x, y));
        self.sync_dig_tasks(kwd, &[(x, y)]);
    }

    pub(crate) fn mark_tag_changed(&mut self, point: crate::navigation::Point) {
        self.dirty_tiles.push(point);
    }

    /// Туман изменился: тайл нужно перерисовать (факелы, свет и террейн
    /// зависят от исследованности). Свободная функция: в местах вызова
    /// `self.fog` уже взят заимствованием, а поле `dirty_tiles` — нет.
    fn mark_fog_changed(dirty_tiles: &mut Vec<(u16, u16)>, x: u16, y: u16) {
        dirty_tiles.push((x, y));
    }

    /// Слить накопленные изменения тайлов (для рендера).
    pub fn drain_dirty_tiles(&mut self) -> Vec<(u16, u16)> {
        std::mem::take(&mut self.dirty_tiles)
    }

    /// Порт `changeTerrain`.
    fn change_terrain(&mut self, kwd: &KwdFile, x: u16, y: u16, terrain_id: u8) {
        let Some(tile) = self.tile_mut(x, y) else {
            return;
        };
        let old_terrain_id = tile.terrain_id;
        tile.terrain_id = terrain_id;
        let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&terrain_id)) else {
            return;
        };
        tile.health = terrain.starting_health as i32;
        tile.max_health = terrain.max_health as i32;
        tile.gold = terrain.gold_value as i32;
        tile.mana_gain = terrain.mana_gain as i16;
        // Порт `MapTileController.setAttributesFromTerrain`: новую текстуру
        // выбираем только у RANDOM_TEXTURE, иначе прежний индекс сохраняется.
        if terrain.has_flag(terrain_flag::RANDOM_TEXTURE) && terrain.texture_frames > 0 {
            tile.random_texture_index = crate::map_data::fast_math_next_random_int(
                0,
                i32::from(terrain.texture_frames) - 1,
            );
        }
        if !terrain.has_flag(terrain_flag::OWNABLE) {
            tile.owner_id = NEUTRAL_PLAYER_ID;
        }
        for keeper in crate::keeper::KEEPER1_ID as u8..=crate::keeper::KEEPER4_ID as u8 {
            if !terrain.has_flag(terrain_flag::TAGGABLE)
                || !tile_work::can_damage_tile(Some(terrain), tile.owner_id, keeper)
            {
                tile.selected_by &= !(1u16 << keeper);
            }
        }
        self.refresh_adjacent_room_wall_sections(kwd, (x, y), old_terrain_id, terrain_id);
    }

    fn refresh_adjacent_room_wall_sections(
        &mut self,
        kwd: &KwdFile,
        pos: (u16, u16),
        old_terrain_id: u8,
        new_terrain_id: u8,
    ) {
        let room_wall_supports = |terrain_id| {
            Self::has_flag(kwd, terrain_id, terrain_flag::SOLID)
                && Self::has_flag(kwd, terrain_id, terrain_flag::ALLOW_ROOM_WALLS)
        };
        if room_wall_supports(old_terrain_id) == room_wall_supports(new_terrain_id) {
            return;
        }

        // Java держит две копии секций: MapViewController пересчитывает
        // стены комнат при обновлении соседних тайлов, а MapController
        // ещё использует их для SPECIAL_WALLS (настенной мебели).
        // В Rust копия общая и нужна обеим сторонам.
        let mut rooms = Vec::new();
        for p in dig_work::around(pos) {
            if let Some(index) = self.tile(p.0, p.1).and_then(|tile| tile.room_id) {
                if !rooms.contains(&index) {
                    rooms.push(index);
                }
            }
        }
        for index in rooms {
            let room = &self.rooms[index as usize];
            if kwd.rooms_by_terrain_id.as_ref().and_then(|defs| defs.get(&room.terrain_id))
                .is_some_and(|def| has_room_walls(def) || def.has_flag(room_flag::SPECIAL_WALLS))
            {
                self.rooms[index as usize].wall_sections = self.find_wall_sections(kwd, room);
            }
        }
    }

    /// Порт `applyClaimTile`.
    pub fn apply_claim_tile(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
        self.apply_claim_tile_with_worker(kwd, x, y, player_id, None);
    }

    /// Порт `applyClaimTile(point, playerId, creature)`.
    pub fn apply_claim_tile_with_worker(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        player_id: u8,
        worker: Option<WorldCreatureId>,
    ) {
        self.apply_claim_tile_with_triggers(kwd, x, y, player_id, worker, None);
    }

    fn apply_claim_tile_with_triggers(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        player_id: u8,
        worker: Option<WorldCreatureId>,
        triggers: Option<&mut crate::TriggerSystem>,
    ) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let Some(terrain) = self.terrain(kwd, &tile).cloned() else {
            return;
        };
        // Никому не принадлежащая усиленная стена не чинится и не выкапывается
        if terrain.has_flag(terrain_flag::OWNABLE)
            && tile.owner_id != player_id
            && !(terrain.has_flag(terrain_flag::SOLID) && tile.owner_id == NEUTRAL_PLAYER_ID)
        {
            if terrain.has_flag(terrain_flag::ROOM) {
                let previous_owner = tile.owner_id;
                self.damage_room(kwd, x, y, player_id, worker);
                // `ClaimTileTask`: комната перешла в руки рабочего — один
                // `CREATURE_CLAIM_TILE` (не при починке своей комнаты).
                if let Some(worker) = worker {
                    let captured = previous_owner != player_id
                        && self.tile(x, y).is_some_and(|tile| tile.owner_id == player_id);
                    if captured {
                        self.emit_creature_event(GameEventType::CreatureClaimTile, worker, (x, y));
                    }
                }
            } else {
                self.damage_tile_with_worker(kwd, (x, y), player_id, worker, triggers);
            }
        } else {
            self.heal_tile_with_worker(kwd, x, y, player_id, worker);
        }
    }

    /// Порт `damageTile` — возвращает добытое золото.
    pub fn damage_tile(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> i32 {
        self.damage_tile_with_worker(kwd, (x, y), player_id, None, None)
    }

    pub(crate) fn damage_tile_with_worker(
        &mut self,
        kwd: &KwdFile,
        (x, y): (u16, u16),
        player_id: u8,
        worker: Option<WorldCreatureId>,
        triggers: Option<&mut crate::TriggerSystem>,
    ) -> i32 {
        let Some(tile) = self.tile(x, y).cloned() else {
            return 0;
        };
        let Some(terrain) = self.terrain(kwd, &tile).cloned() else {
            return 0;
        };
        let t = &terrain;
        if !tile_work::can_damage_tile(Some(t), tile.owner_id, player_id) {
            return 0;
        }

        let worker = worker.and_then(|id| self.creature(id));
        let efficiency = worker.map_or(FULL_EFFICIENCY, |c| c.efficiency);
        let (rate, multiplier): (_, i32) = if !t.has_flag(terrain_flag::SOLID) {
            (MiscType::AttackTileHealth, 1)
        } else if tile.gold > 0 {
            (MiscType::MineGoldHealth, 1)
        } else if worker.is_some_and(|c| kwd.imp().is_none_or(|imp| c.creature_id != imp.creature_id)) {
            (MiscType::DigOwnWallHealth, 6)
        } else if t.has_flag(terrain_flag::OWNABLE) {
            if tile.owner_id == player_id {
                (MiscType::DigOwnWallHealth, 1)
            } else {
                (MiscType::DigEnemyWallHealth, 1)
            }
        } else {
            (MiscType::DigRockHealth, 1)
        };
        let damage = crate::tile_work::per_swing(
            multiplier.wrapping_mul(self.level_variable(rate.value()) / i32::from(self.logic_ticks_per_second())),
            efficiency,
        );
        let mut returned_gold = 0i32;

        let tile_destroyed;
        if tile.gold > 0 {
            // Шахта
            if t.has_flag(terrain_flag::IMPENETRABLE) {
                // Самоцветы бесконечны
                tile_destroyed = false;
                returned_gold = self.level_variable(MiscType::GoldMinedFromGems.value());
            } else {
                let mining = tile_work::mine(
                    t.gold_value as i32,
                    tile.max_health,
                    tile.health,
                    tile.gold,
                    damage,
                );
                let t2 = self.tile_mut(x, y).unwrap();
                t2.health = mining.health;
                t2.gold = mining.gold;
                returned_gold = mining.released;
                tile_destroyed = mining.is_exhausted();
            }
        } else {
            tile_destroyed = Self::apply_damage(self.tile_mut(x, y).unwrap(), damage);
        }

        if tile_destroyed {
            // Breach-события (DKII: 56 владельцу, затем 57 работнику)
            if t.has_flag(terrain_flag::SOLID)
                && !t.has_flag(terrain_flag::IMPENETRABLE)
                && t.has_flag(terrain_flag::OWNABLE)
                && tile.owner_id != player_id
                && t.destroyed_type_terrain_id != t.terrain_id
            {
                // Java dispatches these scripts synchronously before
                // replacing the breached tile, in owner -> attacker order.
                if let Some(triggers) = triggers {
                    triggers.on_breach(kwd, self, tile.owner_id, player_id);
                }
                if let Some(cb) = &mut self.on_dungeon_breach {
                    cb(tile.owner_id);
                }
                if let Some(cb) = &mut self.on_enemy_breach {
                    cb(player_id);
                }
            }
            // `MapController.damageTile`: `TERRAIN_DESTROYED` до смены
            // террейна, с типом прежнего террейна.
            let mut event = GameEvent::new(GameEventType::TerrainDestroyed);
            event.subject_kind = Some(ThingFlag::Terrain);
            event.subject_id = i32::from(t.terrain_id);
            event = event
                .at_tile((x, y))
                .at_position([f32::from(x), FLOOR_HEIGHT, f32::from(y)]);
            self.emit_game_event(event);

            let destroyed_id = t.destroyed_type_terrain_id;
            self.change_terrain(kwd, x, y, destroyed_id);
            self.mark_dirty(kwd, x, y);
        }

        returned_gold
    }

    /// Порт `applyTerrainDamage` (выстрелы, взрывы).
    pub fn apply_terrain_damage(&mut self, kwd: &KwdFile, x: u16, y: u16, damage: i32) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let destroyed = Self::apply_damage(self.tile_mut(x, y).unwrap(), damage);
        if destroyed {
            let destroyed_id = self
                .terrain(kwd, &tile)
                .map(|t| t.destroyed_type_terrain_id)
                .unwrap_or(tile.terrain_id);
            self.change_terrain(kwd, x, y, destroyed_id);
            self.mark_dirty(kwd, x, y);
        }
    }

    /// Порт `healTile` (ремонт, усиление, claim).
    pub fn heal_tile(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
        self.heal_tile_with_worker(kwd, x, y, player_id, None);
    }

    /// Порт `healTile(point, playerId, creature)`.
    pub fn heal_tile_with_worker(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        player_id: u8,
        worker: Option<WorldCreatureId>,
    ) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let Some(terrain) = self.terrain(kwd, &tile).cloned() else {
            return;
        };

        let t = &terrain;
        let rate;
        let mut one_ticks_worth = false;
        if t.has_flag(terrain_flag::SOLID) {
            if t.has_flag(terrain_flag::OWNABLE) && tile.owner_id == player_id {
                // Ремонт
                rate = self.level_variable(MiscType::RepairWallHealth.value()) as f32;
                one_ticks_worth = true;
            } else {
                // Усиление скалы
                rate = self.level_variable(MiscType::ReinforceWallHealth.value()) as f32;
                one_ticks_worth = true;
            }
        } else if tile_work::converts_at_full_health(t) {
            // Claim земли без владельца
            rate = self.level_variable(MiscType::ClaimTileHealth.value()) as f32;
            one_ticks_worth = true;
        } else {
            rate = self.level_variable(MiscType::RepairTileHealth.value()) as f32;
        }

        // Порт `getEfficiency(creature)`: у рабочего своя эффективность,
        // иначе `FULL_EFFICIENCY`.
        let efficiency = worker
            .and_then(|id| self.creature(id))
            .map_or(FULL_EFFICIENCY, |c| c.efficiency);
        let healing = if one_ticks_worth {
            tile_work::per_tick(
                rate as i32 / self.ticks_per_sec as i32,
                efficiency,
            )
        } else {
            tile_work::per_application(rate, efficiency)
        };

        let converted = tile_work::converts_at_full_health(t);
        let healed = Self::apply_healing(self.tile_mut(x, y).unwrap(), healing);
        if healed {
            if converted {
                let max_type = t.max_health_type_terrain_id;
                self.change_terrain(kwd, x, y, max_type);
                self.tile_mut(x, y).unwrap().owner_id = player_id;
                // `ClaimTileTask`: земля никому не принадлежала и стала
                // своей — рабочий объявляет `CREATURE_CLAIM_TILE`.
                if let Some(worker) = worker {
                    self.emit_creature_event(GameEventType::CreatureClaimTile, worker, (x, y));
                }
            }
            if t.has_flag(terrain_flag::SOLID) {
                self.reinforce_corners(kwd, x, y, player_id);
                // `ClaimWallTileTask`/`RepairWallTileTask`: стена доделана
                // до полного здоровья — `CREATURE_REINFORCE_WALL`.
                if let Some(worker) = worker {
                    self.emit_creature_event(GameEventType::CreatureReinforceWall, worker, (x, y));
                }
            }
            self.mark_dirty(kwd, x, y);
            // `MapController.notifyTileChange` -> `onTileOwnerChanged`.
            self.on_tile_owner_changed(&[(x, y)]);
        }
    }

    /// Порт `reinforceCorners`.
    fn reinforce_corners(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
        for dx in [-1i16, 1] {
            for dy in [-1i16, 1] {
                let nx = x as i16 + dx;
                let ny = y as i16 + dy;
                if nx < 0 || ny < 0 {
                    continue;
                }
                let (nx, ny) = (nx as u16, ny as u16);
                let diagonal_ok = self
                    .tile(nx, ny)
                    .map(|t| t.owner_id == player_id && t.is_at_full_health())
                    .unwrap_or(false)
                    && Self::has_flag(
                        kwd,
                        self.tile(nx, ny).unwrap().terrain_id,
                        terrain_flag::SOLID,
                    );
                if diagonal_ok {
                    // Java: reinforceCorner(getTile(point.x + dx, point.y),
                    // getTile(point.x, point.y + dy)) и наоборот.
                    self.reinforce_corner(kwd, (x, ny), (nx, y), player_id);
                    self.reinforce_corner(kwd, (nx, y), (x, ny), player_id);
                }
            }
        }
    }

    /// Порт `reinforceCorner`: `corner` — нейтральная недоделанная стена,
    /// `open` — общий с ней открытый тайл (если он SOLID, угол не нужен).
    fn reinforce_corner(
        &mut self,
        kwd: &KwdFile,
        (x, y): (u16, u16),
        (open_x, open_y): (u16, u16),
        player_id: u8,
    ) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        // Порт `corner == null || open == null` и `getTerrain(open).SOLID`.
        let Some(open) = self.tile(open_x, open_y).cloned() else {
            return;
        };
        if Self::has_flag(kwd, open.terrain_id, terrain_flag::SOLID) {
            return;
        }
        if tile.owner_id != NEUTRAL_PLAYER_ID || tile.is_at_full_health() {
            return;
        }
        let Some(terrain) = self.terrain(kwd, &tile).cloned() else {
            return;
        };
        if !terrain.has_flag(terrain_flag::SOLID)
            || terrain.has_flag(terrain_flag::IMPENETRABLE)
            || terrain.gold_value != 0
        {
            return;
        }
        Self::apply_healing(self.tile_mut(x, y).unwrap(), tile.max_health);
        if tile_work::converts_at_full_health(&terrain) {
            let max_type = terrain.max_health_type_terrain_id;
            self.change_terrain(kwd, x, y, max_type);
        }
        self.tile_mut(x, y).unwrap().owner_id = player_id;
        self.mark_dirty(kwd, x, y);
        // `MapController.notifyTileChange` -> `onTileOwnerChanged`.
        self.on_tile_owner_changed(&[(x, y)]);
    }

    /// Порт `damageRoom`: урон делится по всем тайлам комнаты.
    fn damage_room(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        player_id: u8,
        worker: Option<WorldCreatureId>,
    ) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let owner = tile.owner_id;
        let rate = if owner == NEUTRAL_PLAYER_ID {
            MiscType::ConvertNeutralRoomHealth.value()
        } else {
            MiscType::ConvertRoomHealth.value()
        };
        // Порт `getEfficiency(creature)`.
        let efficiency = worker
            .and_then(|id| self.creature(id))
            .map_or(FULL_EFFICIENCY, |c| c.efficiency);
        let damage = tile_work::per_swing(
            self.level_variable(rate) / self.ticks_per_sec as i32,
            efficiency,
        );

        let Some(room_index) = tile.room_id else {
            return;
        };
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };

        let n = room.coordinates.len() as i32;
        if n == 0 {
            return;
        }
        let damage_per_tile = damage / n;
        let mut remainder = damage % n;
        let mut current_health = 0i32;
        for (cx, cy) in &room.coordinates {
            let Some(rt) = self.tile_mut(*cx, *cy) else {
                continue;
            };
            let extra = if remainder > 0 {
                remainder -= 1;
                1
            } else {
                0
            };
            if Self::apply_damage(rt, damage_per_tile + extra) {
                // Комната захвачена
                self.capture_room(kwd, room_index, player_id);
                return;
            }
            current_health += rt.health;
        }
        if let Some(room) = self.rooms.get_mut(room_index as usize) {
            room.health = current_health;
        }
    }

    /// Порт `changeRoomOwner`.
    pub fn change_room_owner(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
        let room_index = self.tile(x, y).and_then(|t| t.room_id);
        let Some(room_index) = room_index else {
            return;
        };
        if self.tile(x, y).map(|t| t.owner_id) == Some(player_id) {
            return;
        }
        self.capture_room(kwd, room_index, player_id);
    }

    /// Порт `captureRoom`.
    fn capture_room(&mut self, kwd: &KwdFile, room_index: u32, player_id: u8) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        let owner = room.owner_id;
        for (cx, cy) in &room.coordinates {
            if let Some(rt) = self.tile_mut(*cx, *cy) {
                rt.owner_id = player_id; // Захвачено!
                let max = rt.max_health;
                Self::apply_healing(rt, max);
            }
            self.mark_dirty(kwd, *cx, *cy);
        }
        if let Some(room) = self.rooms.get_mut(room_index as usize) {
            room.owner_id = player_id;
            room.health = room.max_health;
        }
        self.notify_room_captured(kwd, room_index, player_id, owner);
        // `MapController.captureRoom`: `ROOM_CAPTURED` только новому
        // владельцу и только если это не прежний владелец/нейтрал.
        if player_id != owner && player_id != 0 && player_id != NEUTRAL_PLAYER_ID {
            self.emit_game_event(
                GameEvent::new(GameEventType::RoomCaptured)
                    .about_room(room_index, room.room_id, None)
                    .to_player(player_id),
            );
        }
    }

    /// Порт `GameWorldController.notifyBuildEvents`: одно событие на всю
    /// закладку в её верхнем левом тайле и по одному на каждый появившийся
    /// тайл. `announce_placement` соответствует `!placementAnnounced`: за
    /// одну закладку `ROOM_TILES_LAID` приходит один раз.
    pub fn notify_room_build_events(
        &mut self,
        room_id: u8,
        plots: &[(u16, u16)],
        build_tiles: &[(u16, u16)],
        announce_placement: bool,
    ) {
        let min_x = plots.iter().map(|plot| plot.0).min().unwrap_or(0);
        let min_y = plots.iter().map(|plot| plot.1).min().unwrap_or(0);
        if announce_placement {
            let mut event = GameEvent::new(GameEventType::RoomTilesLaid);
            event.subject_kind = Some(ThingFlag::Room);
            event.subject_id = i32::from(room_id);
            event = event
                .at_tile((min_x, min_y))
                .at_position([f32::from(min_x), FLOOR_HEIGHT, f32::from(min_y)]);
            self.emit_game_event(event);
        }
        for &(x, y) in build_tiles {
            let mut event = GameEvent::new(GameEventType::RoomTileBuilt);
            event.subject_kind = Some(ThingFlag::Room);
            event.subject_id = i32::from(room_id);
            event = event
                .at_tile((x, y))
                .at_position([f32::from(x), FLOOR_HEIGHT, f32::from(y)]);
            self.emit_game_event(event);
        }
    }

    /// Порт `MapController.transferRoom`: смена владельца без лечения тайлов
    /// (в отличие от `captureRoom`), с теми же уведомлениями.
    pub fn transfer_room(&mut self, kwd: &KwdFile, room_index: u32, player_id: u8) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        let previous_owner = room.owner_id;
        for (cx, cy) in &room.coordinates {
            if let Some(tile) = self.tile_mut(*cx, *cy) {
                tile.owner_id = player_id;
            }
            self.mark_dirty(kwd, *cx, *cy);
        }
        if let Some(room) = self.rooms.get_mut(room_index as usize) {
            room.owner_id = player_id;
        }
        self.notify_room_captured(kwd, room_index, player_id, previous_owner);
    }

    /// Порт `AbstractRoomController.captured` и уведомлений
    /// `notifyOnCapturedByEnemy` / `notifyOnCaptured`: владелец комнаты и
    /// зависимых объектов, хранилище золота, библиотека и исследование.
    fn notify_room_captured(&mut self, kwd: &KwdFile, room_index: u32, player_id: u8, owner: u8) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        self.capture_scriptable_portal(room_index, room.room_id, player_id);
        // `AbstractRoomController.captured` -> `objectControls.captured`:
        // сердце в захваченной комнате меняет владельца вместе с комнатой,
        // поэтому его `Mana` переходит новому хранителю.
        for object in self.objects.iter_mut().flatten() {
            if object.object_id != OBJECT_HEART_ID {
                continue;
            }
            let tile = crate::movement::position_tile([object.position[0], object.position[2]]);
            if tile.is_some_and(|tile| room.coordinates.contains(&tile)) {
                object.owner_id = player_id;
            }
        }
        self.capture_room_object_owners(room_index, player_id);
        self.release_prisoners(room_index);
        self.release_combat_pit_fighters(room_index);
        // `MapController.notifyOnCapturedByEnemy(owner, room)` и
        // `notifyOnCaptured(playerId, room)` -> `PlayerGoldControl`.
        self.apply_room_captured_gold(room_index, owner, player_id);
        self.capture_library_items(room_index, player_id);
        let old_owner_has_room = self.room_type_count(owner, room.room_id) != 0;
        self.research
            .set_room_owned(owner, room.room_id, old_owner_has_room);
        self.research.set_room_owned(player_id, room.room_id, true);
        // `PlayerRoomControl.onCaptured` -> `onBuild`: у нового владельца
        // появляется комната, а с ней и местоположение Сердца (E24).
        self.on_room_built(kwd, room_index);
        // `FogOfWarController.onTileOwnerChanged`: захваченные тайлы нового
        // владельца раскрываются, особая комната — целиком.
        self.on_tile_owner_changed(&room.coordinates);
        self.on_room_built_fog(player_id, room_index);
    }

    /// Порт `PlayerRoomControl.onBuild` в части `Keeper.dungeonHeartLocation`
    /// (Java PlayerRoomControl.java:103-118): при появлении у хранителя
    /// комнаты Сердца Подземелья запоминается её центр. Как и в оригинале,
    /// уже известное местоположение не перезаписывается.
    fn on_room_built(&mut self, kwd: &KwdFile, room_index: u32) {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return;
        };
        // The Java controller grants DungeonHeart from the construction, not the catalog id.
        if !self.is_dungeon_heart(kwd, room_index) {
            return;
        }
        let (owner_id, center) = (room.owner_id, room.center());
        let Some(center) = center else { return };
        if let Some(keeper) = self.research.keeper_mut(owner_id) {
            if keeper.dungeon_heart_location().is_none() {
                keeper.set_dungeon_heart_location(Some(center));
            }
        }
    }

    /// `AbstractRoomObjectControl.captured`: новый владелец комнаты получает
    /// и хранимые в ней объекты. В порте это кровати логова
    /// (`RoomLairControl`) и яйца/куры инкубатора (`RoomFoodControl`);
    /// хранимое золото Сокровищницы не является объектом мира.
    fn capture_room_object_owners(&mut self, room_index: u32, player_id: u8) {
        let beds: Vec<WorldObjectId> = self
            .lairs
            .get(&room_index)
            .map(|lair| lair.beds().map(|(_, bed)| bed).collect())
            .unwrap_or_default();
        let chickens: Vec<WorldObjectId> = self
            .chickens
            .iter()
            .filter(|(_, chicken)| chicken.stored_in == Some(room_index))
            .map(|(&id, _)| id)
            .collect();
        let plain_food = self.stored_plain_food.iter()
            .filter_map(|(&id, &room)| (room == room_index).then_some(id));
        for id in beds.into_iter().chain(chickens).chain(plain_food) {
            if let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) {
                object.owner_id = player_id;
            }
        }
        // `AbstractRoomObjectControl.captured` для книг и спецпредметов
        // библиотеки и ящиков мастерской: новый владелец комнаты получает и
        // их (`changeEntityOwner(obj, playerId, true)`).
        let mut stored: Vec<WorldObjectId> = Vec::new();
        if let Some(storage) = self.libraries.get(&room_index) {
            stored.extend(storage.stored_objects());
        }
        if let Some(storage) = self.workshops.get(&room_index) {
            stored.extend(storage.crates.iter().map(|krate| krate.object));
        }
        for id in stored {
            if let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) {
                object.owner_id = player_id;
            }
        }
    }

    // ---- Туман войны (R3/N9/U23) ----

    /// Включить туман войны для локального наблюдателя: создать состояние
    /// и выполнить начальное раскрытие (`seedLevelStart`).
    pub fn enable_fog_of_war(&mut self, kwd: &KwdFile, viewer_id: u8) {
        self.fog = Some(fog::FogOfWar::new(
            viewer_id,
            self.width,
            self.height,
            kwd,
        ));
        self.seed_fog_of_war(kwd);
    }

    /// `RESET_FOW`: пере-раскрыть уровень как в начале игры.
    pub fn reset_fog_of_war(&mut self, kwd: &KwdFile) {
        self.seed_fog_of_war(kwd);
    }

    /// `REMOVE_FOW`: раскрыть всё и больше ничего не скрывать.
    pub fn disable_fog_of_war(&mut self) {
        if let Some(fog) = self.fog.as_mut() {
            fog.disable();
        }
    }

    pub fn fog_of_war(&self) -> Option<&fog::FogOfWar> {
        self.fog.as_ref()
    }

    pub fn fog_of_war_mut(&mut self) -> Option<&mut fog::FogOfWar> {
        self.fog.as_mut()
    }

    /// LocalGameSession delivers fog mutations only to the targeted player.
    fn fog_of_war_for_mut(&mut self, player_id: u8) -> Option<&mut fog::FogOfWar> {
        self.fog.as_mut().filter(|fog| fog.viewer_id() == player_id)
    }

    pub(crate) fn reveal_script_tiles_for(
        &mut self, player_id: u8, points: &[crate::navigation::Point], reveal: bool,
    ) {
        if let Some(fog) = self.fog_of_war_for_mut(player_id) {
            let changed = fog.reveal_script_tiles(points, reveal);
            self.dirty_tiles.extend(changed);
        }
    }

    fn catalog_terrain_has_flag(&self, terrain_id: u8, flag: u32) -> bool {
        self.hand_catalog
            .terrain_flags
            .get(&terrain_id)
            .is_some_and(|flags| flags & flag != 0)
    }

    /// Порт `FogOfWarController.seedLevelStart`: очистить состояние,
    /// раскрыть свою землю с не-SOLID соседями, нейтральный
    /// `ALWAYS_EXPLORED`, очистить границу и раскрыть action point'ы
    /// с `REVEAL_THROUGH_FOG_OF_WAR`.
    pub fn seed_fog_of_war(&mut self, kwd: &KwdFile) {
        let Some(mut fog) = self.fog.take() else {
            return;
        };
        fog.clear();
        let viewer_id = fog.viewer_id();

        let mut explored: Vec<(u16, u16)> = Vec::new();
        // Сначала собираем точки, затем мутируем состояние: `kwd`-запросы
        // не должны пересекаться с заимствованием `self.tiles`.
        for tile in &self.tiles {
            let Some(terrain) = self.terrain(kwd, tile) else {
                continue;
            };
            if tile.owner_id == viewer_id {
                explored.push((tile.x, tile.y));
                if !terrain.has_flag(terrain_flag::SOLID) {
                    for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                        let x = i32::from(tile.x) + dx;
                        let y = i32::from(tile.y) + dy;
                        if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                            if x < self.width && y < self.height {
                                explored.push((x, y));
                            }
                        }
                    }
                }
            } else if tile.owner_id == NEUTRAL_PLAYER_ID
                && terrain.has_flag(terrain_flag::ALWAYS_EXPLORED)
            {
                explored.push((tile.x, tile.y));
            }
        }
        for (x, y) in explored {
            fog.explore(i32::from(x), i32::from(y));
        }

        // `clearBorder`: граница карты всегда неисследована.
        for x in 0..self.width {
            fog.unexplore(i32::from(x), 0);
            fog.unexplore(i32::from(x), i32::from(self.height) - 1);
        }
        for y in 0..self.height {
            fog.unexplore(0, i32::from(y));
            fog.unexplore(i32::from(self.width) - 1, i32::from(y));
        }

        for action_point in &self.action_points {
            if action_point.flags
                & ok_assets::kwd::things::action_point_flag::REVEAL_THROUGH_FOG_OF_WAR
                != 0
            {
                let start = (
                    action_point.start_x.clamp(0, i32::from(self.width) - 1) as u16,
                    action_point.start_y.clamp(0, i32::from(self.height) - 1) as u16,
                );
                let end = (
                    action_point.end_x.clamp(0, i32::from(self.width) - 1) as u16,
                    action_point.end_y.clamp(0, i32::from(self.height) - 1) as u16,
                );
                fog.explore_rect(start, end);
            }
        }

        self.fog = Some(fog);
    }

    /// Порт `FogOfWarController.onTileOwnerChanged`: тайл, перешедший во
    /// владение наблюдателя, становится исследованным. Вызывается после
    /// смены владельца (захват комнаты, alterTerrain).
    pub fn on_tile_owner_changed(&mut self, points: &[crate::navigation::Point]) {
        let Some(viewer_id) = self.fog.as_ref().map(fog::FogOfWar::viewer_id) else {
            return;
        };
        // Владение снимается до `fog.as_mut()`: иначе чтение тайлов
        // конфликтует с заимствованием `self.fog`.
        let owned: Vec<(u16, u16)> = points
            .iter()
            .copied()
            .filter(|&(x, y)| {
                self.tile(x, y)
                    .is_some_and(|tile| tile.owner_id == viewer_id)
            })
            .collect();
        let Some(fog) = self.fog.as_mut() else {
            return;
        };
        for (x, y) in owned {
            if fog.explore(i32::from(x), i32::from(y)) {
                Self::mark_fog_changed(&mut self.dirty_tiles, x, y);
            }
        }
    }

    /// Порт `FogOfWarController.onRoomBuilt`: особые комнаты (`_3_BY_3`,
    /// `_3_BY_3_ROTATED`, `_5_BY_5_ROTATED`) наблюдателя раскрываются
    /// целиком сразу.
    pub fn on_room_built_fog(&mut self, owner_id: u8, room_index: u32) {
        let Some(fog) = self.fog.as_mut() else {
            return;
        };
        if fog.viewer_id() != owner_id {
            return;
        }
        let Some(room) = self.rooms.get(room_index as usize) else {
            return;
        };
        let Some(definition) = self
            .hand_catalog
            .room_defs_by_terrain
            .get(&room.terrain_id)
        else {
            return;
        };
        if matches!(
            definition.tile_construction,
            ok_assets::kwd::catalog::TileConstruction::ThreeByThree
                | ok_assets::kwd::catalog::TileConstruction::ThreeByThreeRotated
                | ok_assets::kwd::catalog::TileConstruction::FiveByFiveRotated
        ) {
            for &(x, y) in &room.coordinates {
                if fog.explore(i32::from(x), i32::from(y)) {
                    Self::mark_fog_changed(&mut self.dirty_tiles, x, y);
                }
            }
        }
    }

    /// Порт `FogOfWarController.startSightOfEvil` для локального
    /// наблюдателя: окно Sight of Evil в его тумане.
    pub fn reveal_sight_of_evil(
        &mut self,
        centre: crate::navigation::Point,
        radius: i32,
        duration_ticks: i32,
        caster_id: u8,
    ) {
        if let Some(fog) = self.fog_of_war_for_mut(caster_id) {
            fog.start_sight_of_evil(centre, radius, duration_ticks);
        }
    }

    /// Обновить туман из существ-наблюдателей. Радиус зрения — из данных
    /// существа (`Creature.Attributes.distanceCanSee`), иначе 2 тайла.
    pub fn update_fog_of_war(&mut self, kwd: &KwdFile, tpf: f32) {
        let Some(mut fog) = self.fog.take() else {
            return;
        };
        let viewer_id = fog.viewer_id();
        let mut observers = Vec::new();
        for creature in &self.creatures {
            if creature.owner_id != viewer_id
                || creature.imprisoned
                || creature.removed
                || creature.hand_carried
                || creature.condition == CreatureCondition::Dead
                || creature.dead_body_since.is_some()
            {
                continue;
            }
            let Some(point) =
                crate::movement::position_tile([creature.pose.position[0], creature.pose.position[1]])
            else {
                continue;
            };
            // Как в Java `updateCreatureVision`: пропускаем только тайл из
            // `closedDoorTiles`, который пополняется при `!DoorViewState.open`
            // (blueprint-двери не в счёт). `IS_BARRICADE` здесь не важен, а
            // открытая дверь обзор не отнимает.
            let closed_door = self
                .doors_at(point)
                .any(|(_, door)| !door.blueprint && !door.open);
            if closed_door {
                continue;
            }
            let (vision_radius, perception_range) = kwd
                .creatures
                .as_ref()
                .and_then(|creatures| creatures.get(&creature.creature_id))
                .map(|definition| {
                    (
                        definition.attributes.distance_can_see,
                        definition.attributes.perception_range,
                    )
                })
                .unwrap_or((2.0, 0.0));
            observers.push(fog::FogObserver {
                point,
                vision_radius,
                perception_range,
            });
        }
        fog.update_observers(&observers, |point| self.fog_blocks_sight(kwd, point));
        // `updateSightOfEvil`: окно заклинания тикает игровыми тактами.
        fog.tick_sight(f64::from(tpf) * f64::from(self.logic_ticks_per_second()));
        // `FogOfWarController.update` -> `fireTilesDirty`: каждый изменившийся
        // тайл перерисовывается (террейн, факелы, сущности на нём).
        let dirty = fog.drain_dirty_tiles();
        self.fog = Some(fog);
        for (x, y) in dirty {
            Self::mark_fog_changed(&mut self.dirty_tiles, x, y);
        }
    }

    /// Порт `FogOfWarController.blocksSight`: за картой и в SOLID смотреть
    /// нельзя; построенная не-баррикада закрывает вид независимо от `open`.
    fn fog_blocks_sight(&self, kwd: &KwdFile, point: crate::navigation::Point) -> bool {
        let Some(tile) = self.tile(point.0, point.1) else {
            return true;
        };
        if self.catalog_terrain_has_flag(tile.terrain_id, terrain_flag::SOLID) {
            return true;
        }
        self.fog_door_blocks(kwd, point)
    }

    /// `FogOfWarController.blocksSight`: построенная не-баррикадная дверь
    /// закрывает вид независимо от `open` (Java `DoorViewState.open` — только
    /// представление). Для пропуска наблюдателя `update_fog_of_war` этот
    /// предикат не использует: там важны только закрытые двери
    /// (`closedDoorTiles`).
    fn fog_door_blocks(&self, kwd: &KwdFile, point: crate::navigation::Point) -> bool {
        self.doors_at(point).any(|(_, door)| {
            if door.blueprint {
                return false;
            }
            let barricade = kwd
                .doors
                .as_ref()
                .and_then(|doors| doors.get(&door.door_id))
                .is_some_and(|definition| {
                    definition.flags & ok_assets::kwd::catalog2::door_flag::IS_BARRICADE != 0
                });
            !barricade
        })
    }

    /// Виден ли тайл наблюдателю. Без включённого тумана всё видимо.
    pub fn is_visible(&self, x: u16, y: u16) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        match self.fog.as_ref() {
            None => true,
            Some(fog) => {
                let reveal_through_fog = self
                    .catalog_terrain_has_flag(tile.terrain_id, terrain_flag::REVEAL_THROUGH_FOG_OF_WAR);
                fog.is_visible((x, y), reveal_through_fog)
            }
        }
    }

    pub fn is_visible_at(&self, point: crate::tile_selection::TileIndex) -> bool {
        match (u16::try_from(point.0), u16::try_from(point.1)) {
            (Ok(x), Ok(y)) => self.is_visible(x, y),
            _ => false,
        }
    }

    /// Видимость для конкретного игрока: чужой/неизвестный наблюдатель
    /// ничего не скрывает, чтобы логика не зависела от клиентского тумана.
    pub fn is_visible_for(&self, player_id: u8, x: u16, y: u16) -> bool {
        match self.fog.as_ref() {
            Some(fog) if fog.viewer_id() == player_id => self.is_visible(x, y),
            _ => true,
        }
    }

    /// Исследован ли тайл (включая script-reveal). Без тумана — да.
    pub fn is_explored(&self, x: u16, y: u16) -> bool {
        if self.tile(x, y).is_none() {
            return false;
        }
        match self.fog.as_ref() {
            None => true,
            Some(fog) => fog.is_explored((x, y)),
        }
    }

    pub fn is_explored_at(&self, point: crate::tile_selection::TileIndex) -> bool {
        match (u16::try_from(point.0), u16::try_from(point.1)) {
            (Ok(x), Ok(y)) => self.is_explored(x, y),
            _ => false,
        }
    }

    pub fn is_perceived(&self, x: u16, y: u16) -> bool {
        self.fog
            .as_ref()
            .is_some_and(|fog| fog.is_perceived((x, y)))
    }

    /// Порт `FogOfWarController.isHighlightable`: неизвестный тайл можно
    /// выделить (pending), исследованный — только при флаге `TAGGABLE`.
    pub fn is_highlightable(&self, x: u16, y: u16) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        if !self.is_explored(x, y) {
            return true;
        }
        self.catalog_terrain_has_flag(tile.terrain_id, terrain_flag::TAGGABLE)
    }

    /// Порт `MapViewController.getTerrain`: невидимый тайл рисуется простым
    /// камнем; воспринятый занятый тайл — `Claim Scan`, если он есть.
    pub fn render_terrain_id(&self, x: u16, y: u16) -> Option<u8> {
        let tile = self.tile(x, y)?;
        if self.is_visible(x, y) {
            return Some(tile.terrain_id);
        }
        if let Some(fog) = self.fog.as_ref() {
            if fog.is_perceived((x, y))
                && (tile.owner_id != NEUTRAL_PLAYER_ID
                    || self.catalog_terrain_has_flag(tile.terrain_id, terrain_flag::ROOM))
            {
                if let Some(claim_scan) = fog.claim_scan_terrain_id() {
                    return Some(claim_scan);
                }
            }
            return Some(fog.placeholder_terrain_id().unwrap_or(tile.terrain_id));
        }
        Some(tile.terrain_id)
    }

    pub fn render_terrain<'a>(
        &self,
        kwd: &'a KwdFile,
        x: u16,
        y: u16,
    ) -> Option<&'a ok_assets::kwd::terrain::Terrain> {
        let terrain_id = self.render_terrain_id(x, y)?;
        kwd.terrain_tiles.as_ref()?.get(&terrain_id)
    }

    /// Порт `SelectionHandler.isBlock` (N9/U23): за картой, под туманом или
    /// на SOLID-тайле луч пикинга останавливается.
    pub fn is_block(&self, point: crate::tile_selection::TileIndex) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(point.0), u16::try_from(point.1)) else {
            return true;
        };
        let Some(tile) = self.tile(x, y) else {
            return true;
        };
        if !self.is_visible(x, y) {
            return true;
        }
        self.catalog_terrain_has_flag(tile.terrain_id, terrain_flag::SOLID)
    }

    /// U23: скрытый туманом тайл нельзя пикнуть/выбрать.
    pub fn is_pick_blocked(&self, point: crate::tile_selection::TileIndex) -> bool {
        self.is_block(point)
    }

    /// Объекты на видимых тайлах — для рендер-запросов. Без тумана — все.
    /// Скрытые (`hidden_objects`) не рисуются.
    pub fn visible_objects(&self) -> impl Iterator<Item = (WorldObjectId, &WorldObject)> + '_ {
        self.objects()
            .filter(|(id, _)| !self.hidden_objects.contains(id))
            .filter(|(_, object)| {
                match crate::movement::position_tile([object.position[0], object.position[2]]) {
                    Some((x, y)) => self.is_visible(x, y),
                    None => self.fog.is_none(),
                }
            })
    }

    /// `ObjectViewState.visible` объекта (`setLairVisible`).
    pub fn object_visible(&self, id: WorldObjectId) -> bool {
        !self.hidden_objects.contains(&id)
    }

    /// `CreatureController.setLairVisible`: спрятать/показать кровать.
    /// Кровать героев (`OBJECT_HERO_BED_ID`) не скрывается никогда.
    pub fn set_object_visible(&mut self, id: WorldObjectId, visible: bool) {
        const OBJECT_HERO_BED_ID: u8 = 6;
        if self.object(id).is_none_or(|object| object.object_id == OBJECT_HERO_BED_ID) {
            return;
        }
        if visible {
            self.hidden_objects.remove(&id);
        } else {
            self.hidden_objects.insert(id);
        }
    }

    /// Существа на видимых тайлах; убранные и несомые рукой не рисуются.
    pub fn visible_creatures(&self) -> impl Iterator<Item = (WorldCreatureId, &WorldCreature)> + '_ {
        self.creatures().filter(|(_, creature)| {
            if creature.removed || creature.hand_carried {
                return false;
            }
            match crate::movement::position_tile([
                creature.pose.position[0],
                creature.pose.position[1],
            ]) {
                Some((x, y)) => self.is_visible(x, y),
                None => self.fog.is_none(),
            }
        })
    }

    /// Существа для уровня музыки (`MusicLevelState`): `CreatureAi + Owner +
    /// Threat` и `AttackTarget`, без фильтра видимости. Кортеж —
    /// (ownerId, threat, бой, позиция цели в этом списке, IS_HORNY). Цель в
    /// Java — `AttackTarget.entityId`; здесь убранные существа не попадают в
    /// список, поэтому номер цели переводится в позицию.
    pub fn music_creatures(&self, kwd: &KwdFile) -> Vec<(i16, i32, bool, Option<usize>, bool)> {
        // Номер в мире -> позиция в списке живых (убранные пропущены).
        let mut slot_of: BTreeMap<usize, usize> = BTreeMap::new();
        for (slot, (id, _)) in self.creatures().enumerate() {
            slot_of.insert(id.0, slot);
        }
        self.creatures()
            .map(|(_, creature)| {
                let horny = creature.health.is_some()
                    && kwd
                        .creatures
                        .as_ref()
                        .and_then(|defs| defs.get(&creature.creature_id))
                        .is_some_and(|def| {
                            def.has_flag(ok_assets::kwd::creatures::creature_flag::IS_HORNY)
                        });
                (
                    i16::from(creature.owner_id),
                    creature.threat,
                    creature.ai_state == Some(AiState::Fight),
                    creature
                        .attack_target
                        .and_then(|target| slot_of.get(&target.0).copied()),
                    horny,
                )
            })
            .collect()
    }

    /// Комната рисуется, если хотя бы один её тайл виден.
    pub fn room_visible(&self, room: &RoomInstance) -> bool {
        if self.fog.is_none() {
            return true;
        }
        room.coordinates
            .iter()
            .any(|&(x, y)| self.is_visible(x, y))
    }

    /// Room indices remain stable after a sale, but the retired controller
    /// must not contribute geometry. A ruined Heart is different: it is
    /// still referenced by its tiles and must remain visible.
    pub fn visible_rooms(&self) -> impl Iterator<Item = (usize, &RoomInstance)> + '_ {
        self.rooms
            .iter()
            .enumerate()
            .filter(|(index, room)| {
                room.coordinates.iter().any(|&(x, y)| {
                    self.tile(x, y).is_some_and(|tile| tile.room_id == Some(*index as u32))
                        && self.is_visible(x, y)
                })
            })
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    // Terrain ids of the synthetic map.
    const ROCK: u8 = 1;
    const LAND: u8 = 2;
    const PATH: u8 = 3;
    const ROOM: u8 = 4;
    const WALL: u8 = 5;
    const RANDOM: u8 = 6;
    const ROOM_ID: u8 = 7;
    const PLAYER: u8 = 3;
    const OTHER: u8 = 4;

    fn terrain(terrain_id: u8, flags: u32, max_health_type: u8, destroyed: u8) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            max_health_type_terrain_id: max_health_type,
            destroyed_type_terrain_id: destroyed,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    fn set_var(kwd: &mut KwdFile, kind: MiscType, value: f32) {
        let variable_id = kind.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value,
                ..Default::default()
            },
        );
    }

    /// 5×3, y=0 сверху:
    /// - комната 3×1 у левого края подряд со скалами (секция стен);
    /// - земля игрока, чужая земля, путь без владельца;
    /// - своя повреждённая стена и тайл со случайной текстурой.
    fn test_world() -> (KwdFile, World) {
        let layout: [(u8, u8); 15] = [
            (LAND, PLAYER),
            (LAND, PLAYER),
            (LAND, PLAYER),
            (PATH, NEUTRAL_PLAYER_ID),
            (LAND, PLAYER),
            (ROOM, PLAYER),
            (ROOM, PLAYER),
            (ROOM, PLAYER),
            (LAND, OTHER),
            (WALL, PLAYER),
            (ROCK, NEUTRAL_PLAYER_ID),
            (ROCK, NEUTRAL_PLAYER_ID),
            (ROCK, NEUTRAL_PLAYER_ID),
            (RANDOM, NEUTRAL_PLAYER_ID),
            (ROCK, NEUTRAL_PLAYER_ID),
        ];
        let tiles = layout
            .iter()
            .map(|&(terrain_id, player_id)| Tile {
                terrain_id,
                player_id,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            })
            .collect();

        let mut random_terrain = terrain(RANDOM, terrain_flag::RANDOM_TEXTURE, RANDOM, RANDOM);
        random_terrain.texture_frames = 4;
        random_terrain.starting_health = 10;
        random_terrain.max_health = 20;
        let mut path_terrain = terrain(PATH, terrain_flag::ATTACKABLE, LAND, PATH);
        path_terrain.starting_health = 50;

        let terrains: BTreeMap<u8, Terrain> = [
            (
                ROCK,
                terrain(
                    ROCK,
                    terrain_flag::SOLID | terrain_flag::ALLOW_ROOM_WALLS | terrain_flag::ATTACKABLE,
                    ROCK,
                    PATH,
                ),
            ),
            (
                LAND,
                terrain(LAND, terrain_flag::OWNABLE | terrain_flag::ATTACKABLE, LAND, ROCK),
            ),
            (PATH, path_terrain),
            (
                ROOM,
                terrain(
                    ROOM,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                    ROOM,
                    ROCK,
                ),
            ),
            (
                WALL,
                terrain(
                    WALL,
                    terrain_flag::SOLID
                        | terrain_flag::OWNABLE
                        | terrain_flag::ALLOW_ROOM_WALLS
                        | terrain_flag::ATTACKABLE,
                    WALL,
                    ROCK,
                ),
            ),
            (RANDOM, random_terrain),
        ]
        .into_iter()
        .collect();

        let rooms_by_terrain: BTreeMap<u8, Room> = [(
            ROOM,
            Room {
                room_id: ROOM_ID,
                terrain_id: ROOM,
                flags: room_flag::PLACEABLE_ON_LAND,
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
                width: 5,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms_by_terrain_id: Some(rooms_by_terrain),
            ..KwdFile::default()
        };
        // Работа с тайлами: 300 единиц в секунду при 30 тиках — 10 за тик/удар.
        set_var(&mut kwd, MiscType::ClaimTileHealth, 300.0);
        set_var(&mut kwd, MiscType::RepairWallHealth, 300.0);
        set_var(&mut kwd, MiscType::ReinforceWallHealth, 300.0);
        set_var(&mut kwd, MiscType::RepairTileHealth, 300.0);
        set_var(&mut kwd, MiscType::DigRockHealth, 300.0);
        set_var(&mut kwd, MiscType::DigOwnWallHealth, 300.0);
        set_var(&mut kwd, MiscType::DigEnemyWallHealth, 300.0);

        let world = World::new(&kwd, &[PLAYER, OTHER]).expect("world");
        (kwd, world)
    }

    /// `RoomInstance.getReferenceTile`: у Портала и Сердца тайл смещён от
    /// первого, у ворот героев это первый тайл, у прочих комнат — среднее,
    /// а если его нет среди тайлов, ближайший по спирали.
    #[test]
    fn reference_tile_matches_java() {
        let mut room = RoomInstance {
            room_id: 3,
            terrain_id: 0,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(4, 5), (5, 5), (4, 6), (5, 6)],
            owner_id: 0,
            health: 0,
            max_health: 0,
            destroyed: false,
            wall_sections: Vec::new(),
        };
        assert_eq!(room.reference_tile(), Some((5, 6)));
        room.room_id = 25;
        assert_eq!(room.reference_tile(), Some((5, 6)));
        room.room_id = 5;
        assert_eq!(room.reference_tile(), Some((7, 8)));
        room.room_id = 18;
        assert_eq!(room.reference_tile(), Some((4, 5)));
        room.room_id = 24;
        assert_eq!(room.reference_tile(), Some((4, 5)));
        // Среднее (4, 5) есть среди тайлов.
        room.room_id = 1;
        assert_eq!(room.reference_tile(), Some((4, 5)));
        // Среднее (11, 11) отсутствует: спираль идёт восток -> (12, 11),
        // поворот на юг -> (12, 12) есть.
        room.coordinates = vec![(10, 10), (12, 12)];
        assert_eq!(room.reference_tile(), Some((12, 12)));
        // Пустая комната.
        room.coordinates.clear();
        assert_eq!(room.reference_tile(), None);
    }

    #[test]
    fn tile_work_math() {
        assert_eq!(tile_work::per_swing(300, 100), 300);
        assert_eq!(tile_work::per_swing(-130, 100), 130);
        assert_eq!(tile_work::gold_released(1000, 100, 50), 500);
        let m = tile_work::mine(1000, 100, 100, 1000, 25);
        assert_eq!(m.released, 250);
        assert_eq!(m.health, 75);
    }

    #[test]
    fn wall_neighbour_matches_java() {
        // WallSection.getWallNeighbour: NORTH -> y + 1 и т.д.
        let p = (10, 20);
        assert_eq!(wall_neighbour(p, WallDirection::North), (10, 21));
        assert_eq!(wall_neighbour(p, WallDirection::East), (9, 20));
        assert_eq!(wall_neighbour(p, WallDirection::South), (10, 19));
        assert_eq!(wall_neighbour(p, WallDirection::West), (11, 20));
    }

    #[test]
    fn next_wall_point_matches_java() {
        // WallSection.getNextWallPoint: вдоль стены «вправо».
        let p = (10, 20);
        assert_eq!(next_wall_point(p, WallDirection::North), (11, 20));
        assert_eq!(next_wall_point(p, WallDirection::South), (11, 20));
        assert_eq!(next_wall_point(p, WallDirection::East), (10, 21));
        assert_eq!(next_wall_point(p, WallDirection::West), (10, 21));
    }

    #[test]
    fn wall_direction_angles_match_java() {
        assert!((WallDirection::East.angle() + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(WallDirection::North.angle(), 0.0);
        assert!((WallDirection::West.angle() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((WallDirection::South.angle() - std::f32::consts::PI).abs() < 1e-6);
    }

    #[test]
    fn random_texture_index_and_selection_flashing_per_player() {
        let (kwd, mut world) = test_world();

        // Порт `setAttributesFromTerrain`: индекс в диапазоне кадров,
        // у террейна без RANDOM_TEXTURE остаётся 0.
        let random = world.tile(3, 2).unwrap();
        assert!(
            (0..4).contains(&random.random_texture_index),
            "random texture index {}",
            random.random_texture_index
        );
        assert_eq!(world.tile(0, 0).unwrap().random_texture_index, 0);

        // setSelected / setFlashed хранятся по игрокам.
        let tile = world.tile_mut(0, 0).unwrap();
        assert!(!tile.is_selected(PLAYER));
        assert!(!tile.is_flashed(PLAYER));
        tile.set_selected(true, PLAYER);
        tile.set_flashed(true, PLAYER);
        assert!(tile.is_selected(PLAYER));
        assert!(tile.is_flashed(PLAYER));
        assert!(!tile.is_selected(OTHER));
        assert!(!tile.is_flashed(OTHER));
        tile.set_selected(false, PLAYER);
        tile.set_flashed(false, PLAYER);
        assert!(!tile.is_selected(PLAYER));
        assert!(!tile.is_flashed(PLAYER));

        // changeTerrain тоже разыгрывает случайную текстуру.
        world.alter_terrain(&kwd, 0, 0, RANDOM, OTHER);
        let tile = world.tile(0, 0).unwrap();
        assert_eq!(tile.terrain_id, RANDOM);
        assert!((0..4).contains(&tile.random_texture_index));
    }

    #[test]
    fn load_room_finds_continuous_wall_sections() {
        let (_kwd, world) = test_world();
        let room_index = world.tile(0, 1).unwrap().room_id.expect("room instance");
        let room = &world.rooms[room_index as usize];

        assert_eq!(room.owner_id, PLAYER);
        assert_eq!(room.wall_sections.len(), 1);
        let section = &room.wall_sections[0];
        assert_eq!(section.direction, WallDirection::North);
        assert_eq!(section.coordinates, vec![(0, 1), (1, 1), (2, 1)]);
    }

    #[test]
    fn reinforcing_a_room_wall_refreshes_plain_rooms_without_wall_furniture() {
        let (mut kwd, _) = test_world();
        const RAW_WALL: u8 = 30;
        kwd.terrain_tiles.as_mut().unwrap().insert(
            RAW_WALL,
            terrain(RAW_WALL, terrain_flag::SOLID, WALL, PATH),
        );
        kwd.map.as_mut().unwrap().tiles[2 * 5 + 1].terrain_id = RAW_WALL;
        kwd.rooms_by_terrain_id.as_mut().unwrap().get_mut(&ROOM).unwrap().flags |=
            room_flag::HAS_WALLS;
        set_var(&mut kwd, MiscType::ReinforceWallHealth, -300.0);
        let mut world = World::new(&kwd, &[PLAYER, OTHER]).unwrap();
        let index = world.tile(1, 1).unwrap().room_id.unwrap() as usize;
        let point = (1, 1);
        let contains_north_side = |world: &World| {
            world.rooms[index].wall_sections.iter().any(|section| {
                section.direction == WallDirection::North && section.coordinates.contains(&point)
            })
        };
        assert!(!contains_north_side(&world));
        world.heal_tile(&kwd, 1, 2, PLAYER);
        assert_eq!(world.tile(1, 2).unwrap().terrain_id, WALL);
        assert!(contains_north_side(&world), "no decorated wall after reinforcement");
        assert_eq!(world.rooms[index].wall_sections[0].coordinates, [(0, 1), (1, 1), (2, 1)]);

        world.apply_terrain_damage(&kwd, 1, 2, 100);
        assert_eq!(world.tile(1, 2).unwrap().terrain_id, ROCK);
        assert!(contains_north_side(&world));
        world.apply_terrain_damage(&kwd, 1, 2, 100);
        assert_eq!(world.tile(1, 2).unwrap().terrain_id, PATH);
        assert!(!contains_north_side(&world), "digging the wall did not split the section");
    }

    #[test]
    fn alter_terrain_matches_java() {
        let (kwd, mut world) = test_world();

        // Владелец ставится до смены местности; атрибуты — из нового террейна.
        world.alter_terrain(&kwd, 0, 0, ROOM, OTHER);
        let tile = world.tile(0, 0).unwrap();
        assert_eq!(tile.terrain_id, ROOM);
        assert_eq!(tile.owner_id, OTHER);
        assert_eq!(tile.health, 100);
        assert_eq!(tile.max_health, 100);

        // playerId == 0 не меняет владельца; не-ownable террейн всё равно
        // становится нейтральным.
        world.alter_terrain(&kwd, 1, 0, PATH, 0);
        let tile = world.tile(1, 0).unwrap();
        assert_eq!(tile.terrain_id, PATH);
        assert_eq!(tile.owner_id, NEUTRAL_PLAYER_ID);
    }

    #[test]
    fn owned_only_room_ignores_sold_instance_when_final_live_room_is_captured() {
        use ok_assets::kwd::variables::{Availability, AvailabilityType, AvailabilityValue};

        let (mut kwd, _) = test_world();
        let room = kwd.rooms_by_terrain_id.as_mut().unwrap().get_mut(&ROOM).unwrap();
        room.flags |= room_flag::BUILDABLE;
        kwd.rooms = Some([(ROOM_ID, room.clone())].into());
        let sold = (4, 0);
        let tiles = &mut kwd.map.as_mut().unwrap().tiles;
        tiles[4].terrain_id = ROOM;
        tiles[4].player_id = PLAYER;
        for player in [PLAYER, OTHER] {
            kwd.vars.availabilities.push(Availability {
                r#type: AvailabilityType::Room as u16,
                player_id: u16::from(player),
                type_id: i32::from(ROOM_ID),
                value: AvailabilityValue::UnavailableRoom as i32,
            });
        }
        let mut world = World::new(&kwd, &[PLAYER, OTHER]).unwrap();
        let is_open = |world: &World, owner| {
            world.keeper(owner).unwrap().available_rooms().iter()
                .any(|entry| entry.id() == i16::from(ROOM_ID) && entry.is_discovered())
        };
        assert_eq!(world.room_type_count(PLAYER, ROOM_ID), 2);
        assert!(is_open(&world, PLAYER));
        assert!(!is_open(&world, OTHER));
        let sold_index = world.tile(sold.0, sold.1).unwrap().room_id.unwrap();
        assert_eq!(world.sell_tiles(&kwd, &[(i32::from(sold.0), i32::from(sold.1))], PLAYER), [sold]);
        assert!(world.rooms[sold_index as usize].destroyed);
        assert_eq!(world.rooms[sold_index as usize].owner_id, PLAYER);
        assert_eq!(world.room_type_count(PLAYER, ROOM_ID), 1);
        assert!(is_open(&world, PLAYER));

        world.change_room_owner(&kwd, 0, 1, OTHER);
        assert_eq!(world.room_type_count(PLAYER, ROOM_ID), 0);
        assert!(!is_open(&world, PLAYER), "a former owner's destroyed slot is not a room");
        assert!(is_open(&world, OTHER));
    }

    #[test]
    fn transfer_room_changes_owner_without_healing_and_capture_heals() {
        let (kwd, mut world) = test_world();
        let room_index = world.tile(0, 1).unwrap().room_id.expect("room instance");
        let coordinates = world.rooms[room_index as usize].coordinates.clone();
        for &(x, y) in &coordinates {
            world.tile_mut(x, y).unwrap().health = 40;
        }

        // U34: `transferRoom` в Java `ROOM_CAPTURED` не шлёт.
        world.take_game_events();
        // Порт `transferRoom`: владелец меняется, здоровье тайлов — нет.
        world.transfer_room(&kwd, room_index, OTHER);
        assert!(world
            .take_game_events()
            .iter()
            .all(|event| event.event_type != GameEventType::RoomCaptured));
        for &(x, y) in &coordinates {
            let tile = world.tile(x, y).unwrap();
            assert_eq!(tile.owner_id, OTHER);
            assert_eq!(tile.health, 40);
        }
        assert_eq!(world.rooms[room_index as usize].owner_id, OTHER);

        // Порт `captureRoom`: владелец и полное здоровье.
        world.change_room_owner(&kwd, 0, 1, PLAYER);
        for &(x, y) in &coordinates {
            let tile = world.tile(x, y).unwrap();
            assert_eq!(tile.owner_id, PLAYER);
            assert_eq!(tile.health, tile.max_health);
        }
        let room = &world.rooms[room_index as usize];
        assert_eq!(room.owner_id, PLAYER);
        assert_eq!(room.health, room.max_health);
        // `MapController.captureRoom`: `ROOM_CAPTURED` новому владельцу.
        let captured: Vec<_> = world
            .take_game_events()
            .into_iter()
            .filter(|event| event.event_type == GameEventType::RoomCaptured)
            .collect();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].player, Some(PLAYER));
        assert_eq!(
            captured[0].entity,
            Some(GameEventEntity::Room(room_index))
        );
        assert_eq!(captured[0].subject_id, i32::from(ROOM_ID));
    }

    #[test]
    fn repair_claim_and_dig_arithmetic_matches_java() {
        let (kwd, mut world) = test_world();

        // Ремонт своей стены: REPAIR_WALL_HEALTH / ticks = 10 за тик.
        world.tile_mut(4, 1).unwrap().health = 50;
        world.heal_tile(&kwd, 4, 1, PLAYER);
        assert_eq!(world.tile(4, 1).unwrap().health, 60);

        // Захват ничейной тропы: 5 тиков по 10 доводят до 100 и превращают
        // в LAND, владелец — заявитель (порт convertsAtFullHealth).
        assert_eq!(world.tile(3, 0).unwrap().health, 50);
        for _ in 0..5 {
            world.heal_tile(&kwd, 3, 0, PLAYER);
        }
        let tile = world.tile(3, 0).unwrap();
        assert_eq!(tile.terrain_id, LAND);
        assert_eq!(tile.owner_id, PLAYER);
        assert!(tile.is_at_full_health());

        // Копание нейтральной скалы: 10 урона за удар, затем destroyed-тип.
        world.tile_mut(0, 2).unwrap().health = 10;
        assert_eq!(world.damage_tile(&kwd, 0, 2, PLAYER), 0);
        let tile = world.tile(0, 2).unwrap();
        assert_eq!(tile.terrain_id, PATH);
        assert_eq!(tile.owner_id, NEUTRAL_PLAYER_ID);
    }

    /// `ClaimTileTask`: захват ничейной земли рабочим публикует
    /// `CREATURE_CLAIM_TILE` о его типе на тайле.
    #[test]
    fn claiming_ground_emits_creature_claim_tile() {
        let (kwd, mut world) = test_world();
        world.take_game_events();
        let worker = world.push_test_creature([3.0, 0.0], PLAYER, true, false);

        for _ in 0..5 {
            world.heal_tile_with_worker(&kwd, 3, 0, PLAYER, Some(worker));
        }

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::CreatureClaimTile);
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Creature));
        assert_eq!(events[0].subject_id, 1);
        assert_eq!(
            events[0].entity,
            Some(GameEventEntity::Creature(worker))
        );
        assert_eq!(events[0].tile, Some((3, 0)));
    }

    /// `ClaimWallTileTask`/`RepairWallTileTask`: доделанная стена публикует
    /// `CREATURE_REINFORCE_WALL` о рабочем на тайле.
    #[test]
    fn finished_wall_emits_creature_reinforce_wall() {
        let (kwd, mut world) = test_world();
        world.tile_mut(4, 1).unwrap().health = 50;
        world.take_game_events();
        let worker = world.push_test_creature([4.0, 1.0], PLAYER, true, false);

        for _ in 0..5 {
            world.heal_tile_with_worker(&kwd, 4, 1, PLAYER, Some(worker));
        }

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event_type,
            GameEventType::CreatureReinforceWall
        );
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Creature));
        assert_eq!(
            events[0].entity,
            Some(GameEventEntity::Creature(worker))
        );
        assert_eq!(events[0].tile, Some((4, 1)));
    }

    /// `MapController.damageTile`: разрушенный террейн публикует
    /// `TERRAIN_DESTROYED` с типом прежнего террейна до его смены.
    #[test]
    fn destroyed_terrain_emits_terrain_destroyed() {
        let (kwd, mut world) = test_world();
        world.tile_mut(0, 2).unwrap().health = 10;
        world.take_game_events();

        assert_eq!(world.damage_tile(&kwd, 0, 2, PLAYER), 0);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::TerrainDestroyed);
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Terrain));
        assert_eq!(events[0].subject_id, i32::from(ROCK));
        assert_eq!(events[0].tile, Some((0, 2)));
    }

    /// `GameWorldController.notifyBuildEvents`: одно `ROOM_TILES_LAID` на
    /// закладку в верхнем левом тайле и `ROOM_TILE_BUILT` на каждый тайл.
    #[test]
    fn room_build_events_are_published() {
        let (_kwd, mut world) = test_world();
        world.take_game_events();

        world.notify_room_build_events(
            ROOM_ID,
            &[(0, 1), (1, 1)],
            &[(0, 1), (1, 1)],
            true,
        );

        let events = world.take_game_events();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].event_type, GameEventType::RoomTilesLaid);
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Room));
        assert_eq!(events[0].subject_id, i32::from(ROOM_ID));
        assert_eq!(events[0].tile, Some((0, 1)));
        assert_eq!(events[1].event_type, GameEventType::RoomTileBuilt);
        assert_eq!(events[1].tile, Some((0, 1)));
        assert_eq!(events[2].event_type, GameEventType::RoomTileBuilt);
        assert_eq!(events[2].tile, Some((1, 1)));
    }

    // ---- D1: правила руки (`EntityPickupValidator`/`DropValidator`) ----

    use ok_assets::kwd::catalog::Player;
    use ok_assets::kwd::catalog2::Door;

    const WATER: u8 = 11;
    const LAVA: u8 = 12;
    const TREASURY: u8 = 14;
    const HEART: u8 = 15;
    const DOOR_ID: u8 = 7;

    /// 8×8: строка y=0 — тайлы для правил сброса, Сердце 5×5 в (1..=5)².
    fn hand_world() -> (KwdFile, World) {
        let width = 8;
        let height = 8;
        let layout = |x: u16, y: u16| -> (u8, u8) {
            if (1..=5).contains(&x) && (1..=5).contains(&y) {
                return (HEART, PLAYER);
            }
            match (x, y) {
                (0, 0) => (LAND, PLAYER),
                (1, 0) => (LAND, OTHER),
                (2, 0) => (PATH, NEUTRAL_PLAYER_ID),
                (3, 0) => (ROCK, NEUTRAL_PLAYER_ID),
                (4, 0) => (WATER, NEUTRAL_PLAYER_ID),
                (5, 0) => (LAVA, NEUTRAL_PLAYER_ID),
                (6, 0) => (TREASURY, PLAYER),
                // Дверь между двумя скалами: (3,6) и (5,6) — стены.
                (3, 6) | (5, 6) => (ROCK, NEUTRAL_PLAYER_ID),
                (4, 6) => (LAND, PLAYER),
                _ => (LAND, PLAYER),
            }
        };

        let mut tiles = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                let (terrain_id, player_id) = layout(x, y);
                tiles.push(Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }

        let terrains: BTreeMap<u8, Terrain> = [
            (ROCK, terrain(ROCK, terrain_flag::SOLID | terrain_flag::ATTACKABLE, ROCK, PATH)),
            (LAND, terrain(LAND, terrain_flag::OWNABLE | terrain_flag::ATTACKABLE, LAND, ROCK)),
            (PATH, terrain(PATH, terrain_flag::ATTACKABLE, LAND, PATH)),
            (WATER, terrain(WATER, terrain_flag::WATER, WATER, WATER)),
            (LAVA, terrain(LAVA, terrain_flag::LAVA, LAVA, LAVA)),
            (
                TREASURY,
                terrain(
                    TREASURY,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                    TREASURY,
                    ROCK,
                ),
            ),
            (
                HEART,
                terrain(
                    HEART,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                    HEART,
                    ROCK,
                ),
            ),
        ]
        .into_iter()
        .collect();

        let rooms: BTreeMap<u8, Room> = [
            (
                TREASURY,
                Room {
                    room_id: 9,
                    name: "Treasury".into(),
                    terrain_id: TREASURY,
                    tile_construction: TileConstruction::Normal,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                },
            ),
            (
                HEART,
                Room {
                    room_id: 5,
                    name: "Dungeon Heart".into(),
                    terrain_id: HEART,
                    tile_construction: TileConstruction::FiveByFiveRotated,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                },
            ),
        ]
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
            players: Some(
                [
                    Player {
                        player_id: PLAYER,
                        starting_gold: 0,
                        ..Player::default()
                    },
                    Player {
                        player_id: OTHER,
                        starting_gold: 0,
                        ..Player::default()
                    },
                ]
                .into_iter()
                .map(|player| (player.player_id, player))
                .collect(),
            ),
            doors: Some(
                [(
                    DOOR_ID,
                    Door {
                        health: 100,
                        ..Door::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        set_var(&mut kwd, MiscType::MaxGoldPerTreasuryTile, 1000.0);
        set_var(&mut kwd, MiscType::MaxGoldPerDungeonHeartTile, 1000.0);
        let world = World::new(&kwd, &[PLAYER, OTHER]).expect("world");
        (kwd, world)
    }

    fn hand_gold(owner_id: u8, x: u16, y: u16, amount: i32) -> WorldObject {
        WorldObject {
            object_id: OBJECT_GOLD_ID,
            owner_id,
            position: [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: Some(amount),
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        }
    }

    fn gold_piles_on(world: &World, tile: (u16, u16)) -> Vec<i32> {
        world
            .objects()
            .filter_map(|(_, object)| {
                let point = crate::movement::position_tile([
                    object.position[0],
                    object.position[2],
                ])?;
                (point == tile).then_some(object.loose_gold?)
            })
            .collect()
    }

    #[test]
    fn owned_gold_bag_does_not_inherit_loose_coin_land_restriction() {
        // Java EntityPickupValidator singles out OBJECT_GOLD_ID (1), not
        // OBJECT_TYPE_GOLD: a keeper-owned bag on another keeper's land is valid.
        for (kind,owner,point,view,pickup) in [
            (2, PLAYER, (1,0), true, true), (1, PLAYER, (1,0),false,false),
            (2, NEUTRAL_PLAYER_ID, (1,0), false,false), (2, NEUTRAL_PLAYER_ID, (0,0),true,true),
            (2, OTHER, (0,0),true,false), (1, NEUTRAL_PLAYER_ID,(0,0),true,true),
        ] {
            let (_, mut world) = hand_world();
            let mut object = hand_gold(owner,point.0,point.1,57);
            object.object_id = kind;
            // Real Objects.kwd marks both 1 and 2 pickable.
            world.hand_catalog.object_flags.insert(kind, object_flag::CAN_BE_PICKED_UP | object_flag::OBJECT_TYPE_GOLD);
            let id = world.push_object(object);
            assert_eq!(world.hand_object_view_pickable(PLAYER,id),view,"{kind}/{owner}/{point:?}");
            assert_eq!(world.take_hand_object_by_id(PLAYER,id).is_some(),pickup);
        }
    }

    #[test]
    fn foreign_and_neutral_gold_pickup_follows_land_ownership() {
        let (kwd, mut world) = hand_world();

        // Чужое золото на своей земле: владелец не тот — нельзя.
        world.push_object(hand_gold(OTHER, 0, 0, 100));
        assert!(world.take_hand_object_at_for_player(&kwd, (0, 0), PLAYER).is_none());
        // Даже владелец не поднимает золото с чужой земли (isValidLocation).
        assert!(world.take_hand_object_at_for_player(&kwd, (0, 0), OTHER).is_none());

        // Нейтральное золото на чужой земле — нельзя.
        world.push_object(hand_gold(NEUTRAL_PLAYER_ID, 1, 0, 100));
        assert!(world.take_hand_object_at_for_player(&kwd, (1, 0), PLAYER).is_none());

        // Нейтральное золото на своей земле — можно.
        world.push_object(hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 50));
        assert!(world.take_hand_object_at_for_player(&kwd, (0, 0), PLAYER).is_some());
    }

    /// Подъём по id берёт именно наведённый объект, а не первый
    /// подходящий на тайле.
    #[test]
    fn take_hand_object_by_id_takes_exact_object() {
        let (_kwd, mut world) = hand_world();
        let first = world.push_object(hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 50));
        let second = world.push_object(hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 70));

        let taken = world
            .take_hand_object_by_id(PLAYER, second)
            .expect("второй стос поднят");
        assert_eq!(taken.loose_gold, Some(70));
        assert!(world.object(first).is_some(), "первый стос остался на карте");
        assert!(world.object(second).is_none());
    }

    #[test]
    fn pickup_creature_requires_own_mobile_pickable_and_not_falling() {
        let (_kwd, mut world) = hand_world();
        // Чужое существо.
        world.push_test_creature([0.0, 0.0], OTHER, false, true);
        assert!(world.take_hand_creature_at((0, 0), PLAYER).is_none());
        // Без CAN_BE_PICKED_UP.
        world.push_test_creature([7.0, 1.0], PLAYER, false, false);
        assert!(world.take_hand_creature_at((7, 1), PLAYER).is_none());
        // Падающее.
        let falling = world.push_test_creature([7.0, 2.0], PLAYER, false, true);
        world.creatures[falling.0].falling = true;
        assert!(world.take_hand_creature_at((7, 2), PLAYER).is_none());
        // Своё, живое и поднимаемое.
        world.push_test_creature([7.0, 3.0], PLAYER, false, true);
        assert!(world.take_hand_creature_at((7, 3), PLAYER).is_some());
    }

    #[test]
    fn hand_drop_preview_matches_real_rmb_including_door_and_owner() {
        for (point, expected) in [((0,0),true),((1,0),false),((3,0),false),((4,0),false),((5,0),false),((4,6),false)] {
            let (kwd, mut world) = hand_world();
            let door = world.add_door_blueprint(&kwd,(4,6),DOOR_ID,PLAYER).unwrap();
            assert!(world.build_door(door));
            let gold = hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 10);
            assert_eq!(world.hand_object_drop_valid(&gold,point,PLAYER),expected);
            assert_eq!(world.drop_hand_object_at_for_player(gold,point,PLAYER),expected);
        }
        for (worker,point,expected) in [(true,(2,0),true),(false,(2,0),false),(false,(1,0),false),(false,(0,0),true)] {
            let (_, mut world) = hand_world();
            let id = world.push_test_creature([0.0,0.0],PLAYER,worker,true);
            world.creatures[id.0].hand_carried = true;
            assert_eq!(world.hand_creature_drop_valid(id,point,PLAYER),expected);
            assert_eq!(world.drop_hand_creature_at_for_player(id,point,PLAYER),expected);
            assert_eq!(world.creatures[id.0].hand_carried,!expected);
        }
    }

    #[test]
    fn object_drop_forbidden_on_solid_water_lava_and_door() {
        let (kwd, mut world) = hand_world();
        let door = world
            .add_door_blueprint(&kwd, (4, 6), DOOR_ID, PLAYER)
            .expect("door blueprint");
        assert!(world.build_door(door));

        for tile in [(3, 0), (4, 0), (5, 0), (4, 6)] {
            assert!(
                !world.drop_hand_object_at_for_player(hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 10), tile, PLAYER),
                "tile {tile:?} must be blocked"
            );
        }
        // Своя земля — можно.
        assert!(world.drop_hand_object_at_for_player(
            hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 10),
            (0, 0),
            PLAYER
        ));
    }

    #[test]
    fn worker_drops_on_unclaimed_land_but_fighter_does_not() {
        let (_kwd, mut world) = hand_world();
        // Рабочий: ничейная (не-OWNABLE) земля разрешена.
        let worker = world.push_test_creature([2.0, 0.0], PLAYER, true, true);
        assert_eq!(world.take_hand_creature_at((2, 0), PLAYER), Some(worker));
        assert!(world.drop_hand_creature_at_for_player(worker, (2, 0), PLAYER));

        // Не-рабочий: только своя земля.
        let fighter = world.push_test_creature([0.0, 0.0], PLAYER, false, false);
        world.creatures[fighter.0].hand_carried = true;
        assert!(!world.drop_hand_creature_at_for_player(fighter, (2, 0), PLAYER));
        assert!(world.drop_hand_creature_at_for_player(fighter, (0, 0), PLAYER));
    }

    #[test]
    fn fighter_cannot_be_dropped_in_heart_center_but_worker_can() {
        let (_kwd, mut world) = hand_world();
        // Центр 3×3 Сердца (3,3).
        let fighter = world.push_test_creature([0.0, 0.0], PLAYER, false, false);
        world.creatures[fighter.0].hand_carried = true;
        assert!(!world.drop_hand_creature_at_for_player(fighter, (3, 3), PLAYER));

        let worker = world.push_test_creature([0.0, 0.0], PLAYER, true, false);
        world.creatures[worker.0].hand_carried = true;
        assert!(world.drop_hand_creature_at_for_player(worker, (3, 3), PLAYER));
    }

    #[test]
    fn gold_drop_on_treasury_credits_owner() {
        let (_kwd, mut world) = hand_world();
        let before = world.keeper(PLAYER).expect("keeper").gold();
        assert!(world.drop_hand_object_at_for_player(
            hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 250),
            (6, 0),
            PLAYER
        ));
        assert_eq!(world.keeper(PLAYER).expect("keeper").gold(), before + 250);
        let room = world.tile(6, 0).and_then(|tile| tile.room_id).expect("treasury room");
        assert_eq!(world.treasury(room).expect("treasury").used_capacity(), 250);
        // Исходный объект не остался кучей.
        assert!(gold_piles_on(&world, (6, 0)).is_empty());
    }

    #[test]
    fn gold_drop_merges_with_existing_pile() {
        let (_kwd, mut world) = hand_world();
        assert!(world.drop_hand_object_at_for_player(
            hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 100),
            (0, 0),
            PLAYER
        ));
        assert!(world.drop_hand_object_at_for_player(
            hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 50),
            (0, 0),
            PLAYER
        ));
        assert_eq!(gold_piles_on(&world, (0, 0)), vec![150]);
    }

    #[test]
    fn gold_dropped_on_paid_creature_is_take_pay() {
        let (kwd, mut world) = hand_world();
        let not_pointed = world.push_test_creature([0.0, 0.0], PLAYER, false, false);
        world.creatures[not_pointed.0].pay = 30;
        world.creatures[not_pointed.0].max_gold = 500;
        let creature_id = world.push_test_creature([0.2, 0.0], PLAYER, false, false);
        let creature = &mut world.creatures[creature_id.0];
        creature.gold = 100;
        creature.max_gold = 1000;
        creature.pay = 50;
        creature.creature_pay = Some(CreaturePay {
            unpaid: 30,
            attempts: 1,
            next_attempt_time: 5.0,
            skip_next_pay_day: false,
        });
        creature.mood = Some(CreatureMood {
            counters: [0, 0, 0, 0, 1234, 0],
        });

        assert!(world.drop_hand_object_at_position_for_player(
            &kwd, hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 101), (0, 0), [0.2, 0.0], Some(creature_id), PLAYER,
        ));

        assert_eq!(world.creatures[not_pointed.0].gold, 0);
        let creature = &world.creatures[creature_id.0];
        assert_eq!(creature.gold, 150, "половина от 101 — 50 (целочисленно)");
        assert_eq!(creature.creature_pay, None, "долг снят");
        assert_eq!(creature.mood.expect("mood").get(REASON_NO_PAY), 0, "гнев без жалованья снят");
        assert!(gold_piles_on(&world, (0, 0)).is_empty(), "кучи нет");
    }

    #[test]
    fn hand_gold_not_pointed_at_a_creature_is_placed_at_the_hit() {
        let (kwd, mut world) = hand_world();
        let bystander = world.push_test_creature([0.0, 0.0], PLAYER, false, false);
        world.creatures[bystander.0].pay = 30;
        let point = [0.25, 0.125];
        assert!(world.drop_hand_object_at_position_for_player(
            &kwd, hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 25), (0, 0), point, None, PLAYER,
        ));
        let pile = world.objects().find(|(_, object)| object.loose_gold == Some(25)).unwrap().1;
        assert_eq!(pile.position, [point[0], FLOOR_HEIGHT, point[1]]);
        assert_eq!(world.creatures[bystander.0].gold, 0);
        assert_eq!(world.take_game_events().last().unwrap().position, Some([point[0], 0.0, point[1]]));
    }

    #[test]
    fn hand_food_only_feeds_the_pointed_creature() {
        let (mut kwd, mut world) = hand_world();
        const FOOD: u8 = 9;
        kwd.objects.get_or_insert_with(Default::default).insert(FOOD, ok_assets::kwd::catalog::GameObject {
            object_id: FOOD,
            flags: object_flag::OBJECT_TYPE_FOOD,
            hp: 10,
            ..Default::default()
        });
        let bystander = world.push_test_creature([0.0, 0.0], PLAYER, false, false);
        let pointed = world.push_test_creature([0.25, 0.0], OTHER, false, false);
        for id in [bystander, pointed] {
            world.creatures[id.0].hunger_fill = 2;
            world.creatures[id.0].hunger = Some(CreatureHunger::new(0.0, 2));
        }
        let mut food = hand_gold(PLAYER, 0, 0, 25);
        food.loose_gold = None;
        food.object_id = FOOD;
        food.health = Some(Health { current: 10, maximum: 10 });
        assert!(world.drop_hand_object_at_position_for_player(
            &kwd, food.clone(), (0, 0), [0.25, 0.0], Some(pointed), PLAYER,
        ));
        assert_eq!(world.creatures[bystander.0].hunger.unwrap().amount_needed, 2);
        assert_eq!(world.creatures[pointed.0].hunger.unwrap().amount_needed, 1);
        assert!(!world.objects().any(|(_, object)| object.object_id == FOOD));
        assert!(world.drop_hand_object_at_position_for_player(
            &kwd, food, (0, 0), [0.125, 0.25], None, PLAYER,
        ));
        let dropped = world.objects().find(|(_, object)| object.object_id == FOOD).unwrap().1;
        assert_eq!(dropped.position, [0.125, FLOOR_HEIGHT, 0.25]);
    }

    /// U34: рука публикует `PICKED_UP`/`DROPPED` с типом предмета и местом,
    /// как `GameWorldController.putToKeeperHand`/`drop`.
    #[test]
    fn hand_object_events_carry_type_and_position() {
        let (kwd, mut world) = hand_world();
        world.push_object(hand_gold(NEUTRAL_PLAYER_ID, 0, 0, 50));

        let gold = world
            .take_hand_object_at_for_player(&kwd, (0, 0), PLAYER)
            .expect("pick up neutral gold on own land");
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::PickedUp);
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Object));
        assert_eq!(events[0].subject_id, i32::from(OBJECT_GOLD_ID));
        assert_eq!(events[0].tile, Some((0, 0)));

        assert!(world.drop_hand_object_at_for_player(gold, (0, 0), PLAYER));
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::Dropped);
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Object));
        assert_eq!(events[0].subject_id, i32::from(OBJECT_GOLD_ID));
        assert_eq!(events[0].tile, Some((0, 0)));
    }

    // ---- U7: сброс существа в особые места ----

    const PORTAL: u8 = 20;
    const PRISON: u8 = 21;
    const TEMPLE: u8 = 22;
    const TORTURE: u8 = 23;
    const PIT: u8 = 24;

    /// 16×10: обычная земля и комнаты Portal (3×3), Prison, Temple, Pit
    /// (5×5) и Torture Chamber (3×3). Все комнаты своей земли.
    fn special_drop_world() -> (KwdFile, World) {
        let width = 16;
        let height = 10;
        let layout = |x: u16, y: u16| -> (u8, u8) {
            if x <= 2 && y <= 2 {
                (PORTAL, PLAYER)
            } else if (4..=8).contains(&x) && y <= 4 {
                (PRISON, PLAYER)
            } else if (10..=14).contains(&x) && y <= 4 {
                (TEMPLE, PLAYER)
            } else if x <= 2 && (4..=6).contains(&y) {
                (TORTURE, PLAYER)
            } else if (4..=8).contains(&x) && (5..=9).contains(&y) {
                (PIT, PLAYER)
            } else {
                (LAND, PLAYER)
            }
        };

        let mut tiles = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                let (terrain_id, player_id) = layout(x, y);
                tiles.push(Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }

        let room_terrain = |terrain_id: u8| {
            terrain(
                terrain_id,
                terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                terrain_id,
                ROCK,
            )
        };
        let terrains: BTreeMap<u8, Terrain> = [
            (LAND, terrain(LAND, terrain_flag::OWNABLE | terrain_flag::ATTACKABLE, LAND, ROCK)),
            (PORTAL, room_terrain(PORTAL)),
            (PRISON, room_terrain(PRISON)),
            (TEMPLE, room_terrain(TEMPLE)),
            (TORTURE, room_terrain(TORTURE)),
            (PIT, room_terrain(PIT)),
        ]
        .into_iter()
        .collect();

        let rooms: BTreeMap<u8, Room> = [
            (
                PORTAL,
                Room {
                    room_id: 1,
                    name: "Portal".into(),
                    terrain_id: PORTAL,
                    tile_construction: TileConstruction::ThreeByThree,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                },
            ),
            (
                PRISON,
                Room {
                    room_id: 11,
                    name: "Prison".into(),
                    terrain_id: PRISON,
                    tile_construction: TileConstruction::DoubleQuad,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                },
            ),
            (
                TEMPLE,
                Room {
                    room_id: 14,
                    name: "Temple".into(),
                    terrain_id: TEMPLE,
                    tile_construction: TileConstruction::DoubleQuad,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                },
            ),
            (
                TORTURE,
                Room {
                    room_id: 13,
                    name: "Torture Chamber".into(),
                    terrain_id: TORTURE,
                    tile_construction: TileConstruction::Normal,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                },
            ),
            (
                PIT,
                Room {
                    room_id: 17,
                    name: "Combat Pit".into(),
                    terrain_id: PIT,
                    tile_construction: TileConstruction::DoubleQuad,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                },
            ),
        ]
        .into_iter()
        .collect();

        let kwd = KwdFile {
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
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[PLAYER, OTHER]).expect("world");
        (kwd, world)
    }

    /// Существо в руке, сброшенное в клетку чужой тюрьмы, становится
    /// пленником: `imprisoned`, `controlId` — владелец комнаты.
    #[test]
    fn prison_drop_imprisons_enemy_creature() {
        let (_kwd, mut world) = special_drop_world();
        let prisoner = world.push_test_creature([0.0, 0.0], OTHER, false, true);
        world.creatures[prisoner.0].hand_carried = true;

        assert!(world.drop_hand_creature_at_for_player(prisoner, (6, 2), PLAYER));

        let creature = world.creature(prisoner).expect("creature");
        assert!(creature.is_imprisoned());
        assert_eq!(creature.control_id(), PLAYER);
        assert!(!creature.is_falling());
        assert!(!creature.is_tortured());
    }

    /// Своя тюрьма пленника освобождает: `imprisoned` снят, контроль
    /// возвращён владельцу (`Owner(ownerId, ownerId)`).
    #[test]
    fn prison_drop_of_own_creature_releases_control() {
        let (_kwd, mut world) = special_drop_world();
        let prisoner = world.push_test_creature([0.0, 0.0], PLAYER, false, true);
        world.creatures[prisoner.0].hand_carried = true;
        world.creatures[prisoner.0].imprisoned = true;
        world.creatures[prisoner.0].control_id = OTHER;

        assert!(world.drop_hand_creature_at_for_player(prisoner, (6, 2), PLAYER));

        let creature = world.creature(prisoner).expect("creature");
        assert!(!creature.is_imprisoned());
        assert_eq!(creature.control_id(), PLAYER);
    }

    /// Центр своего Портала — `CreatureFall(PORTAL_DROP)`, существо
    /// проваливается и удаляется из мира (C6).
    #[test]
    fn portal_center_drop_falls_through_and_removes_creature() {
        let (kwd, mut world) = special_drop_world();
        let id = world.push_test_creature([0.0, 0.0], PLAYER, false, true);
        world.creatures[id.0].hand_carried = true;

        assert!(world.drop_hand_creature_at_for_player(id, (1, 1), PLAYER));
        let creature = world.creature(id).expect("creature");
        assert!(creature.is_falling());
        assert_eq!(
            creature.fall.map(|fall| fall.fall_type),
            Some(super::creatures::FallType::PortalDrop)
        );

        for _ in 0..600 {
            world.tick_creature_fall(&kwd, 0.1);
            if world.creature(id).expect("creature").removed {
                break;
            }
        }
        assert!(world.creature(id).expect("creature").removed);
    }

    /// Бассейн Храма: сброс принимается, существо помечается
    /// жертвой (`pending_sacrifice`, исполняется `tick_sacrifice`).
    #[test]
    fn temple_pool_drop_sacrifices_creature() {
        let (_kwd, mut world) = special_drop_world();
        let id = world.push_test_creature([0.0, 0.0], PLAYER, false, true);
        world.creatures[id.0].hand_carried = true;

        assert!(world.drop_hand_creature_at_for_player(id, (12, 2), PLAYER));
        let creature = world.creature(id).expect("creature");
        assert!(!creature.hand_carried());
        assert!(world.creatures[id.0].pending_sacrifice);
        assert!(!creature.is_imprisoned());
        assert!(!creature.is_tortured());
    }

    /// A torture room with no available device uses the usual drop.
    #[test]
    fn torture_room_without_devices_drops_creature_normally() {
        let (_kwd, mut world) = special_drop_world();
        let id = world.push_test_creature([0.0, 0.0], OTHER, false, true);
        world.creatures[id.0].hand_carried = true;

        assert!(world.drop_hand_creature_at_for_player(id, (1, 5), PLAYER));

        let creature = world.creature(id).expect("creature");
        assert!(!creature.is_tortured());
        assert!(!creature.is_imprisoned());
        assert_eq!(creature.control_id(), OTHER);
        assert!(creature.is_falling());
    }

    /// Арена: флаг `CombatPitFighter` и контроль хранителя ямы; падение
    /// обычное (система боёв Арены пока TODO на Java 1448).
    #[test]
    fn combat_pit_drop_marks_fighter() {
        let (_kwd, mut world) = special_drop_world();
        let id = world.push_test_creature([0.0, 0.0], OTHER, false, true);
        world.creatures[id.0].hand_carried = true;

        assert!(world.drop_hand_creature_at_for_player(id, (6, 7), PLAYER));

        let creature = world.creature(id).expect("creature");
        assert!(creature.is_combat_pit_fighter());
        assert_eq!(creature.control_id(), PLAYER);
        assert!(creature.is_falling());
    }

    #[test]
    fn combat_pit_capture_and_removal_restore_control_even_off_the_pit() {
        for capture in [false, true] {
            let (kwd, mut world) = special_drop_world();
            let fighter = world.push_test_creature([0.0, 0.0], OTHER, false, true);
            world.creatures[fighter.0].hand_carried = true;
            let room = world.tile(6, 7).unwrap().room_id.unwrap();
            assert!(world.drop_hand_creature_at_for_player(fighter, (6, 7), PLAYER));
            assert_eq!(world.creatures[fighter.0].combat_pit_room, Some(room));
            assert_eq!(world.creatures[fighter.0].control_id(), PLAYER);

            world.creatures[fighter.0].pose.position = [9.0, 7.0];
            if capture {
                world.capture_room(&kwd, room, OTHER);
            } else {
                world.remove_room_instance(&kwd, room, &[]);
            }
            assert!(!world.creatures[fighter.0].is_combat_pit_fighter());
            assert_eq!(world.creatures[fighter.0].control_id(), OTHER);
        }
    }

    /// Обычная земля не трогает особые ветки: обычное падение, контроль
    /// владельца, без плена/пыток/арены.
    #[test]
    fn normal_land_drop_does_not_hit_special_branches() {
        let (_kwd, mut world) = special_drop_world();
        let id = world.push_test_creature([0.0, 0.0], PLAYER, false, true);
        world.creatures[id.0].hand_carried = true;

        assert!(world.drop_hand_creature_at_for_player(id, (9, 7), PLAYER));

        let creature = world.creature(id).expect("creature");
        assert!(creature.is_falling());
        assert_eq!(
            creature.fall.map(|fall| fall.fall_type),
            Some(super::creatures::FallType::Dropped)
        );
        assert!(!creature.is_imprisoned());
        assert!(!creature.is_tortured());
        assert!(!creature.is_combat_pit_fighter());
        assert_eq!(creature.control_id(), PLAYER);
    }

    // ---- R3/N9/U23: туман войны ----

    const FOG_TEST_OBJECT_ID: u8 = 250;

    fn fog_object(position: [f32; 3], owner_id: u8) -> WorldObject {
        WorldObject {
            object_id: FOG_TEST_OBJECT_ID,
            owner_id,
            position,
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
        }
    }

    fn fog_creature(
        distance_can_see: f32,
        perception_range: f32,
    ) -> ok_assets::kwd::creatures::Creature {
        let mut creature = ok_assets::kwd::creatures::Creature {
            creature_id: 1,
            ..ok_assets::kwd::creatures::Creature::default()
        };
        creature.attributes.distance_can_see = distance_can_see;
        creature.attributes.perception_range = perception_range;
        creature
    }

    fn set_observers(kwd: &mut KwdFile, distance_can_see: f32, perception_range: f32) {
        kwd.creatures = Some(
            [(1i16, fog_creature(distance_can_see, perception_range))]
                .into_iter()
                .collect(),
        );
    }

    fn explored_count(world: &World) -> usize {
        let fog = world.fog_of_war().expect("fog");
        (0..world.width)
            .flat_map(|x| (0..world.height).map(move |y| (x, y)))
            .filter(|&(x, y)| fog.is_explored((x, y)))
            .count()
    }

    #[test]
    fn sight_of_evil_does_not_reveal_for_a_nonlocal_caster() {
        let (kwd, mut world) = test_world();
        world.enable_fog_of_war(&kwd, PLAYER);
        world.reveal_sight_of_evil((0, 0), 2, 10, PLAYER + 1);
        world.fog_of_war_mut().unwrap().tick_sight(1.0);
        assert!(!world.fog_of_war().unwrap().state().is_sight_revealed(0, 0));
        world.reveal_sight_of_evil((0, 0), 2, 10, PLAYER);
        world.fog_of_war_mut().unwrap().tick_sight(1.0);
        assert!(world.fog_of_war().unwrap().state().is_sight_revealed(0, 0));
    }

    #[test]
    fn fog_seed_explores_owned_interior_and_hides_borders() {
        let (kwd, mut world) = test_world();
        assert!(world.is_visible(0, 2), "без тумана видно всё");

        world.enable_fog_of_war(&kwd, PLAYER);

        // Своя комната и её соседи внутри карты исследованы.
        assert!(world.is_visible(1, 1));
        assert!(world.is_explored(3, 1));
        // Граница (`clearBorder`) всегда скрыта.
        assert!(!world.is_visible(0, 2));
        assert!(!world.is_visible(3, 0));
        assert!(!world.is_explored(0, 1));

        // Неисследованная тропа рисуется простым камнем, а не собой.
        assert_eq!(world.render_terrain_id(3, 0), Some(ROCK));
        assert_eq!(world.render_terrain_id(1, 1), Some(ROOM));

        // N9/U23: скрытый тайл останавливает пикинг; открытый пол — нет.
        assert!(world.is_block((3, 0)));
        assert!(world.is_block((-1, 0)));
        assert!(!world.is_block((1, 1)));
        assert!(world.is_pick_blocked((3, 0)));

        // U23: неисследованный тайл можно подсветить (pending), ROOM — нет.
        assert!(world.is_highlightable(0, 2));
        assert!(!world.is_highlightable(1, 1));
    }

    /// §6.4: тайл, перешедший во владение наблюдателя, раскрывается
    /// (`FogOfWarController.onTileOwnerChanged`); чужой не раскрывается.
    #[test]
    fn fog_explores_tiles_owned_by_the_viewer() {
        let (kwd, mut world) = test_world();
        world.enable_fog_of_war(&kwd, PLAYER);
        assert!(!world.is_explored(3, 0));
        // Владелец тайла не наблюдатель — остаётся скрытым.
        world.on_tile_owner_changed(&[(3, 0)]);
        assert!(!world.is_explored(3, 0));
        // Тайл стал своим — раскрыт, и тайл попал в перерисовку: от
        // исследованности зависят факелы, свет и террейн.
        world.drain_dirty_tiles();
        world.tile_mut(3, 0).unwrap().owner_id = PLAYER;
        world.on_tile_owner_changed(&[(3, 0)]);
        assert!(world.is_explored(3, 0));
        assert_eq!(world.drain_dirty_tiles(), vec![(3, 0)]);
    }

    /// §6.1: особая комната наблюдателя раскрывается целиком при постройке.
    #[test]
    fn fog_explores_special_room_of_the_viewer() {
        let (kwd, mut world) = test_world();
        world.enable_fog_of_war(&kwd, PLAYER);
        let room_index = 0u32;
        let owner = world.rooms[room_index as usize].owner_id;
        // Первый непроверенный тайл комнаты.
        let tile = world.rooms[room_index as usize].coordinates[0];
        world.fog_of_war_mut().unwrap().unexplore(i32::from(tile.0), i32::from(tile.1));
        assert!(!world.is_explored(tile.0, tile.1));
        // Чужой владелец не раскрывает.
        world.on_room_built_fog(if owner == PLAYER { OTHER } else { PLAYER }, room_index);
        assert!(!world.is_explored(tile.0, tile.1));
        world.drain_dirty_tiles();
        world.on_room_built_fog(owner, room_index);
        // Раскрытые тайлы перерисовываются.
        let revealed = world.is_explored(tile.0, tile.1);
        assert_eq!(world.drain_dirty_tiles().contains(&tile), revealed);
        // Только особые раскладки раскрываются целиком; тестовый мир
        // строит комнату обычной раскладки, поэтому проверяем её целиком
        // на комнате с `FiveByFiveRotated`-террейном не здесь, а через
        // прямой вызов для комнаты `ROOM`-типа.
        let construction = world
            .hand_catalog
            .room_defs_by_terrain
            .get(&world.rooms[room_index as usize].terrain_id)
            .map(|def| def.tile_construction);
        assert_eq!(
            world.is_explored(tile.0, tile.1),
            matches!(
                construction,
                Some(
                    ok_assets::kwd::catalog::TileConstruction::ThreeByThree
                        | ok_assets::kwd::catalog::TileConstruction::ThreeByThreeRotated
                        | ok_assets::kwd::catalog::TileConstruction::FiveByFiveRotated
                )
            )
        );
    }

    #[test]
    fn fog_reveal_makes_hidden_tile_pickable_and_renders_real_terrain() {
        let (kwd, mut world) = test_world();
        world.enable_fog_of_war(&kwd, PLAYER);
        assert!(!world.is_visible(3, 0));
        assert!(world.is_block((3, 0)));

        world.fog_of_war_mut().expect("fog").explore(3, 0);

        assert!(world.is_visible(3, 0));
        assert!(world.is_explored(3, 0));
        assert_eq!(world.render_terrain_id(3, 0), Some(PATH));
        assert!(!world.is_block((3, 0)), "тропа не SOLID");
    }

    #[test]
    fn picking_hidden_object_is_blocked_for_the_fog_viewer_only() {
        let (kwd, mut world) = test_world();
        // Поднимаемый предмет без ограничения на владельца клетки:
        // здесь проверяем только туман, не правила подбора золота.
        world
            .hand_catalog
            .object_flags
            .insert(FOG_TEST_OBJECT_ID, object_flag::CAN_BE_PICKED_UP);
        world.enable_fog_of_war(&kwd, PLAYER);
        world.push_object(fog_object([3.0, 0.0, 0.0], PLAYER));

        // Наблюдатель PLAYER не видит тайл — поднять нельзя.
        assert!(world.take_hand_object_at_for_player(&kwd, (3, 0), PLAYER).is_none());
        assert!(world.is_pick_blocked((3, 0)));

        // Чужой наблюдатель (другой viewer) не скрывает тайл от PLAYER.
        world.enable_fog_of_war(&kwd, OTHER);
        assert!(world
            .take_hand_object_at_for_player(&kwd, (3, 0), PLAYER)
            .is_some());
    }

    #[test]
    fn render_queries_hide_objects_creatures_and_rooms_behind_fog() {
        let (kwd, mut world) = test_world();
        world.enable_fog_of_war(&kwd, PLAYER);
        world.push_object(fog_object([3.0, 0.0, 0.0], PLAYER));
        let creature = world.push_test_creature([3.0, 0.0], PLAYER, false, false);

        assert_eq!(world.visible_objects().count(), 0);
        assert_eq!(world.visible_creatures().count(), 0);
        assert!(world
            .visible_creatures()
            .all(|(id, _)| id != creature));

        world.fog_of_war_mut().expect("fog").explore(3, 0);
        assert_eq!(world.visible_objects().count(), 1);
        assert!(world.visible_creatures().any(|(id, _)| id == creature));

        // Комната скрыта целиком, когда не виден ни один её тайл.
        world.fog_of_war_mut().expect("fog").clear();
        assert_eq!(world.visible_rooms().count(), 0);
        assert!(world.rooms.iter().all(|room| !world.room_visible(room)));
    }

    #[test]
    fn observer_creature_reveals_using_radius_from_creature_data() {
        let (mut kwd, mut world) = test_world();
        set_observers(&mut kwd, 2.0, 0.0);
        world.enable_fog_of_war(&kwd, PLAYER);
        world.push_test_creature([1.0, 1.0], PLAYER, false, false);

        assert!(!world.is_visible(1, 2));
        world.fog_of_war_mut().expect("fog").clear();
        world.update_fog_of_war(&kwd, 0.0);
        assert!(world.is_explored(1, 2), "видно стену под существом");
        let explored_r2 = explored_count(&world);

        world.fog_of_war_mut().expect("fog").clear();
        set_observers(&mut kwd, 3.0, 4.0);
        world.update_fog_of_war(&kwd, 0.0);
        let explored_r3 = explored_count(&world);
        assert!(
            explored_r3 > explored_r2,
            "радиус из данных: {explored_r3} > {explored_r2}"
        );
        assert!(world.is_perceived(3, 1), "perceptionRange из данных");

        // Чужое существо туман не раскрывает.
        let before = explored_count(&world);
        world.push_test_creature([0.0, 2.0], OTHER, false, false);
        world.update_fog_of_war(&kwd, 0.0);
        assert_eq!(explored_count(&world), before);
    }

    /// `GameWorldController.turnLevelIndicator(entity, 1)`: клик по
    /// индикатору уровня My Pet Dungeon поворачивает его (уровень в
    /// `additional_mesh`, шаг `rotation` — 1/10 оборота) и предмет не
    /// уходит в руку. Владелец тайла не важен: поворачивает любой
    /// игрок (гейт по владельцу в порте был лишним).
    #[test]
    fn level_indicator_click_turns_for_any_player() {
        const INDICATOR_OBJECT_ID: u8 = 55;
        const MPD_LEVEL_INDICATOR_START_STATE: u8 = 51;
        let (mut kwd, mut world) = hand_world();
        kwd.objects = Some(BTreeMap::from([(
            INDICATOR_OBJECT_ID,
            ok_assets::kwd::catalog::GameObject {
                object_id: INDICATOR_OBJECT_ID,
                start_state: MPD_LEVEL_INDICATOR_START_STATE,
                ..Default::default()
            },
        )]));
        let indicator = world.push_object(WorldObject {
            object_id: INDICATOR_OBJECT_ID,
            owner_id: PLAYER,
            position: [0.0, FLOOR_HEIGHT, 0.0],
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

        // Чужой клик: индикатор поворачивается (гейта владельца нет),
        // но предмет в руку не уходит.
        assert!(world.take_hand_object_at_for_player(&kwd, (0, 0), OTHER).is_none());
        let object = world.object(indicator).expect("индикатор остался на карте");
        assert_eq!(object.additional_mesh, Some(1), "уровень 2 от чужого клика");
        assert!((object.rotation - std::f32::consts::TAU / 10.0).abs() < 1e-6);

        // Прямой поворот по id вниз (путь шлёпка): уровень 2 -> 1, шаг назад.
        assert!(world.turn_level_indicator(&kwd, indicator, -1));
        let object = world.object(indicator).expect("индикатор остался на карте");
        assert_eq!(object.additional_mesh, Some(0), "уровень 1 после поворота вниз");
        assert!(object.rotation.abs() < 1e-6);

        // Ещё десять кликов: полный цикл 1→2→…→10→1.
        for _ in 0..10 {
            assert!(world.take_hand_object_at_for_player(&kwd, (0, 0), PLAYER).is_none());
        }
        let object = world.object(indicator).expect("индикатор остался на карте");
        assert_eq!(object.additional_mesh, Some(0), "после полного цикла снова уровень 1");
        assert!((object.rotation - std::f32::consts::TAU).abs() < 1e-5);
    }

    /// `GameWorldController.turnLevelIndicator` + `levelUpTools`: клик
    /// поворачивает индикатор на уровень 2, и tool-герой (Good, владелец
    /// 1 — не кликающий хранитель) на Hero Lair получает уровень 2;
    /// не-tool на Hero Lair и tool вне Hero Lair остаются на 1.
    #[test]
    fn level_indicator_turn_levels_tools_on_hero_lair() {
        const INDICATOR_OBJECT_ID: u8 = 55;
        const MPD_LEVEL_INDICATOR_START_STATE: u8 = 51;
        const HERO_LAIR: u8 = 35;
        const GOOD: u8 = 1;
        let (mut kwd, mut world) = hand_world();
        kwd.objects = Some(BTreeMap::from([(
            INDICATOR_OBJECT_ID,
            ok_assets::kwd::catalog::GameObject {
                object_id: INDICATOR_OBJECT_ID,
                start_state: MPD_LEVEL_INDICATOR_START_STATE,
                ..Default::default()
            },
        )]));
        kwd.creatures = Some(BTreeMap::from([(
            1,
            ok_assets::kwd::creatures::Creature {
                creature_id: 1,
                ..Default::default()
            },
        )]));
        let indicator = world.push_object(WorldObject {
            object_id: INDICATOR_OBJECT_ID,
            owner_id: PLAYER,
            position: [0.0, FLOOR_HEIGHT, 0.0],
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

        let tool_on_lair = world.push_test_creature([2.0, 0.0], GOOD, false, false);
        world.creatures[tool_on_lair.0].tool = true;
        world.tile_mut(2, 0).unwrap().terrain_id = HERO_LAIR;
        let plain_on_lair = world.push_test_creature([3.0, 0.0], GOOD, false, false);
        world.tile_mut(3, 0).unwrap().terrain_id = HERO_LAIR;
        let tool_off_lair = world.push_test_creature([0.0, 2.0], GOOD, false, false);
        world.creatures[tool_off_lair.0].tool = true;

        assert!(world.take_hand_object_at_for_player(&kwd, (0, 0), PLAYER).is_none());

        let object = world.object(indicator).expect("индикатор остался на карте");
        assert_eq!(object.additional_mesh, Some(1), "уровень 2");
        assert_eq!(world.creatures[tool_on_lair.0].level, 2);
        assert_eq!(world.creatures[plain_on_lair.0].level, 1);
        assert_eq!(world.creatures[tool_off_lair.0].level, 1);
    }
}
