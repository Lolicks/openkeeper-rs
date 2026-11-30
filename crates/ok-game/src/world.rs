//! Порт игрового мира: `MapData`, `MapTileController`, `MapController`,
//! `TileWork`, `RoomInstance`, `WallSection`
//! (`toniarts.openkeeper.game.map`, `game.controller`, `game.controller.map`).
//!
//! Этап 1: чистая логика без ECS (унификация с ECS — отдельный этап,
//! как и сетевые слушатели; события пока колбэки-замыкания).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::HashSet;

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::{BridgeTerrainType, KwdFile};

/// Порт `Player.NEUTRAL_PLAYER_ID`.
pub const NEUTRAL_PLAYER_ID: u8 = 2;

/// Порт `TileWork.FULL_EFFICIENCY`.
pub const FULL_EFFICIENCY: i32 = 100;

/// Порт `MapData.BRIDGE_MANA_GAIN` — мост даёт ману как построенный.
const BRIDGE_MANA_GAIN: i16 = 15;

/// Идентификаторы `Variable.MiscVariable.MiscType`, используемые картой
/// (значения = id переменных в VARIABLES).
pub mod misc_var {
    pub const CLAIM_TILE_HEALTH: i32 = 4;
    pub const ATTACK_TILE_HEALTH: i32 = 5;
    pub const REPAIR_TILE_HEALTH: i32 = 6;
    pub const MINE_GOLD_HEALTH: i32 = 7;
    pub const DIG_ROCK_HEALTH: i32 = 8;
    pub const DIG_OWN_WALL_HEALTH: i32 = 9;
    pub const DIG_ENEMY_WALL_HEALTH: i32 = 10;
    pub const REINFORCE_WALL_HEALTH: i32 = 12;
    pub const REPAIR_WALL_HEALTH: i32 = 13;
    pub const CONVERT_ROOM_HEALTH: i32 = 14;
    pub const GOLD_MINED_FROM_GEMS: i32 = 20;
    pub const CONVERT_NEUTRAL_ROOM_HEALTH: i32 = 136;
}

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
        rate_per_tick.abs() * (efficiency_percentage * 4096 / 100) >> 12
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
    /// Порт `MapTile.roomId` (id инстанса комнаты).
    pub room_id: Option<u32>,
    /// Выделение тайлов игроками (порты setSelected): бит = игрок.
    pub selected_by: u16,
}

impl TileState {
    pub fn is_at_full_health(&self) -> bool {
        self.max_health <= 0 || self.health >= self.max_health
    }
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

/// Порт `WallSection`: сторона стены комнаты.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallSectionType {
    North,
    East,
    South,
    West,
}

/// Порт `WallSection` (координаты сектора стены).
#[derive(Debug, Clone, Copy)]
pub struct WallSection {
    pub section_type: WallSectionType,
    /// Координаты тайла, к которому примыкает стена.
    pub x: u16,
    pub y: u16,
    /// Длина секции (в тайлах).
    pub length: u16,
}

/// Событие изменения тайлов (порт notifyTileChange — для рендера/звука).
pub type TileChangeCallback<'a> = Box<dyn FnMut(&[(u16, u16)]) + 'a>;

/// Порт `MapData` + `MapController` (мир уровня).
pub struct World {
    pub width: u16,
    pub height: u16,
    pub tiles: Vec<TileState>,
    /// Игроки, участвующие в уровне (id из Players.kld).
    pub players: HashSet<u8>,
    /// Комнаты по id инстанса.
    pub rooms: Vec<RoomInstance>,
    ticks_per_sec: u16,
    /// Переменные уровня (MiscVariable по id).
    level_variables: std::collections::BTreeMap<i32, i32>,
    /// Слушатель breach'ей подземелья (владелец).
    on_dungeon_breach: Option<Box<dyn FnMut(u8) + 'static>>,
    /// Слушатель breach'ей врага (работник).
    on_enemy_breach: Option<Box<dyn FnMut(u8) + 'static>>,
    /// Изменённые тайлы с прошлого слива уведомлений.
    dirty_tiles: Vec<(u16, u16)>,
}

impl World {
    /// Порт `new MapData(kwdFile, entityData, players)` + `loadRooms()`.
    pub fn new(kwd: &KwdFile, player_ids: &[u8]) -> Option<World> {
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
                mana_gain: t_final.mana_gain as i16,
                room_id: None,
                selected_by: 0,
            });
        }

        let mut world = World {
            width,
            height,
            tiles,
            players,
            rooms: Vec::new(),
            ticks_per_sec: kwd
                .level
                .as_ref()
                .map(|l| l.ticks_per_sec)
                .unwrap_or(30),
            level_variables: kwd
                .vars
                .variables
                .iter()
                .map(|(id, v)| (*id, v.value))
                .collect(),
            on_dungeon_breach: None,
            on_enemy_breach: None,
            dirty_tiles: Vec::new(),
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

        Some(world)
    }

    pub fn tile(&self, x: u16, y: u16) -> Option<&TileState> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.tiles.get(y as usize * self.width as usize + x as usize)
    }

    pub fn tile_mut(&mut self, x: u16, y: u16) -> Option<&mut TileState> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let w = self.width as usize;
        self.tiles.get_mut(y as usize * w + x as usize)
    }

    fn terrain<'a>(&self, kwd: &'a KwdFile, tile: &TileState) -> Option<&'a ok_assets::kwd::terrain::Terrain> {
        kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id)
    }

    fn level_variable(&self, id: i32) -> i32 {
        self.level_variables.get(&id).copied().unwrap_or(0)
    }

    fn has_flag(kwd: &KwdFile, terrain_id: u8, flag: u32) -> bool {
        kwd.terrain_tiles
            .as_ref()
            .and_then(|t| t.get(&terrain_id))
            .map(|t| t.has_flag(flag))
            .unwrap_or(false)
    }

    /// Порт `loadRooms`/`loadRoom`: flood-fill комнат (без диагоналей).
    pub fn load_room(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        thing: Option<&ok_assets::kwd::things::RoomThing>,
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

        self.find_room(kwd, x, y, &mut instance);
        instance.wall_sections = self.find_wall_sections(kwd, &instance);

        let room_index = self.rooms.len() as u32;
        for (cx, cy) in &instance.coordinates {
            if let Some(t) = self.tile_mut(*cx, *cy) {
                instance.health += t.health;
                instance.max_health += t.max_health;
                t.room_id = Some(room_index);
            }
        }
        self.rooms.push(instance);
    }

    /// Порт `findRoom`: рекурсивный flood-fill по 4 сторонам.
    fn find_room(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        instance: &mut RoomInstance,
    ) {
        let Some(tile) = self.tile(x, y) else {
            return;
        };
        if !Self::has_flag(kwd, tile.terrain_id, terrain_flag::ROOM) {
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
            self.find_room(kwd, x, y - 1, instance);
        }
        if x + 1 < self.width {
            self.find_room(kwd, x + 1, y, instance);
        }
        if y + 1 < self.height {
            self.find_room(kwd, x, y + 1, instance);
        }
        if x > 0 {
            self.find_room(kwd, x - 1, y, instance);
        }
    }

    /// Порт `WallSection.findWallSections`: стороны комнаты по периметру.
    fn find_wall_sections(&self, kwd: &KwdFile, instance: &RoomInstance) -> Vec<WallSection> {
        let coords: HashSet<(u16, u16)> = instance.coordinates.iter().copied().collect();
        let is_wall = |x: i32, y: i32| -> bool {
            if x < 0 || y < 0 {
                return false;
            }
            let (x, y) = (x as u16, y as u16);
            if let Some(t) = self.tile(x, y) {
                Self::has_flag(kwd, t.terrain_id, terrain_flag::SOLID)
            } else {
                false
            }
        };

        let mut sections = Vec::new();
        // Север: для каждого x — непрерывная серия стен сверху
        let mut scan = |axis: WallSectionType, coords_iter: &[(u16, u16)]| {
            for &(x, y) in coords_iter {
                let (wx, wy) = match axis {
                    WallSectionType::North => (x as i32, y as i32 - 1),
                    WallSectionType::South => (x as i32, y as i32 + 1),
                    WallSectionType::West => (x as i32 - 1, y as i32),
                    WallSectionType::East => (x as i32 + 1, y as i32),
                };
                if !is_wall(wx, wy) {
                    continue;
                }
                // Не расширять уже начатую секцию: старт только если сосед
                // вдоль оси не образует стену с его же стороны
                let (px, py) = match axis {
                    WallSectionType::North | WallSectionType::South => (wx - 1, wy),
                    WallSectionType::West | WallSectionType::East => (wx, wy - 1),
                };
                if is_wall(px, py) {
                    continue; // продолжение секции
                }
                // Считаем длину
                let mut length = 1u16;
                loop {
                    let (nx, ny) = match axis {
                        WallSectionType::North | WallSectionType::South => (wx + length as i32, wy),
                        WallSectionType::West | WallSectionType::East => (wx, wy + length as i32),
                    };
                    if is_wall(nx, ny) {
                        // Убедимся, что это та же сторона той же комнаты
                        let (bx, by) = match axis {
                            WallSectionType::North | WallSectionType::South => (nx, y as i32),
                            WallSectionType::West | WallSectionType::East => (x as i32, ny),
                        };
                        if coords.contains(&(bx as u16, by as u16)) {
                            length += 1;
                            continue;
                        }
                    }
                    break;
                }
                sections.push(WallSection {
                    section_type: axis,
                    x: wx as u16,
                    y: wy as u16,
                    length,
                });
            }
        };
        for axis in [
            WallSectionType::North,
            WallSectionType::South,
            WallSectionType::West,
            WallSectionType::East,
        ] {
            scan(axis, &instance.coordinates);
        }
        sections
    }

    fn efficiency(_creature: Option<&()>) -> i32 {
        // Существа и их эффективность подключаются на этапе существ
        FULL_EFFICIENCY
    }

    fn apply_damage(tile: &mut TileState, damage: i32) -> bool {
        tile.health = (tile.health - damage).max(0);
        tile.health == 0
    }

    fn apply_healing(tile: &mut TileState, healing: i32) -> bool {
        tile.health = ((tile.health as i64 + healing as i64).min(tile.max_health as i64)) as i32;
        tile.is_at_full_health()
    }

    fn mark_dirty(&mut self, x: u16, y: u16) {
        self.dirty_tiles.push((x, y));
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
        tile.terrain_id = terrain_id;
        let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&terrain_id)) else {
            return;
        };
        tile.health = terrain.starting_health as i32;
        tile.max_health = terrain.max_health as i32;
        tile.gold = terrain.gold_value as i32;
        tile.mana_gain = terrain.mana_gain as i16;
        if !terrain.has_flag(terrain_flag::OWNABLE) {
            tile.owner_id = NEUTRAL_PLAYER_ID;
        }
    }

    /// Порт `applyClaimTile`.
    pub fn apply_claim_tile(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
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
                self.damage_room(kwd, x, y, player_id);
            } else {
                self.damage_tile(kwd, x, y, player_id);
            }
        } else {
            self.heal_tile(kwd, x, y, player_id);
        }
    }

    /// Порт `damageTile` — возвращает добытое золото.
    pub fn damage_tile(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> i32 {
        let Some(tile) = self.tile(x, y).cloned() else {
            return 0;
        };
        let Some(terrain) = self.terrain(kwd, &tile).cloned() else {
            return 0;
        };
        let t = &terrain;
        if !(t.has_flag(terrain_flag::SOLID)
            || (t.has_flag(terrain_flag::OWNABLE) && tile.owner_id != player_id))
        {
            return 0; // порт исключения canDamageTile
        }

        let efficiency = Self::efficiency(None);
        let mut multiplier = 1i32;
        let rate = if tile.gold > 0 {
            misc_var::MINE_GOLD_HEALTH
        } else if t.has_flag(terrain_flag::OWNABLE) {
            if tile.owner_id == player_id {
                misc_var::DIG_OWN_WALL_HEALTH
            } else {
                misc_var::DIG_ENEMY_WALL_HEALTH
            }
        } else {
            misc_var::DIG_ROCK_HEALTH
        };
        // Прочие землекопы бьют в 6 раз сильнее (пока существа не портированы — имп)
        if tile.gold == 0 && !t.has_flag(terrain_flag::OWNABLE) {
            multiplier = 6;
        }
        let damage = tile_work::per_swing(
            multiplier * (self.level_variable(rate) / self.ticks_per_sec as i32),
            efficiency,
        );
        let mut returned_gold = 0i32;

        let tile_destroyed;
        if tile.gold > 0 {
            // Шахта
            if t.has_flag(terrain_flag::IMPENETRABLE) {
                // Самоцветы бесконечны
                tile_destroyed = false;
                returned_gold = self.level_variable(misc_var::GOLD_MINED_FROM_GEMS);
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
                if let Some(cb) = &mut self.on_dungeon_breach {
                    cb(tile.owner_id);
                }
                if let Some(cb) = &mut self.on_enemy_breach {
                    cb(player_id);
                }
            }
            let destroyed_id = t.destroyed_type_terrain_id;
            self.change_terrain(kwd, x, y, destroyed_id);
            self.mark_dirty(x, y);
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
            self.mark_dirty(x, y);
        }
    }

    /// Порт `healTile` (ремонт, усиление, claim).
    pub fn heal_tile(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let Some(terrain) = self.terrain(kwd, &tile).cloned() else {
            return;
        };

        let t = &terrain;
        let mut rate;
        let mut one_ticks_worth = false;
        if t.has_flag(terrain_flag::SOLID) {
            if t.has_flag(terrain_flag::OWNABLE) && tile.owner_id == player_id {
                // Ремонт
                rate = self.level_variable(misc_var::REPAIR_WALL_HEALTH) as f32;
                one_ticks_worth = true;
            } else {
                // Усиление скалы
                rate = self.level_variable(misc_var::REINFORCE_WALL_HEALTH) as f32;
                one_ticks_worth = true;
            }
        } else if tile_work::converts_at_full_health(t) {
            // Claim земли без владельца
            rate = self.level_variable(misc_var::CLAIM_TILE_HEALTH) as f32;
            one_ticks_worth = true;
        } else {
            rate = self.level_variable(misc_var::REPAIR_TILE_HEALTH) as f32;
        }

        let healing = if one_ticks_worth {
            tile_work::per_tick(
                rate as i32 / self.ticks_per_sec as i32,
                Self::efficiency(None),
            )
        } else {
            tile_work::per_application(rate, Self::efficiency(None))
        };

        let converted = tile_work::converts_at_full_health(t);
        let healed = Self::apply_healing(self.tile_mut(x, y).unwrap(), healing);
        if healed {
            if converted {
                let max_type = t.max_health_type_terrain_id;
                self.change_terrain(kwd, x, y, max_type);
                self.tile_mut(x, y).unwrap().owner_id = player_id;
            }
            if t.has_flag(terrain_flag::SOLID) {
                self.reinforce_corners(kwd, x, y, player_id);
            }
            self.mark_dirty(x, y);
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
                    self.reinforce_corner(kwd, x, ny, player_id);
                    self.reinforce_corner(kwd, nx, y, player_id);
                }
            }
        }
    }

    /// Порт `reinforceCorner`.
    fn reinforce_corner(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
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
        self.mark_dirty(x, y);
    }

    /// Порт `damageRoom`: урон делится по всем тайлам комнаты.
    fn damage_room(&mut self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let owner = tile.owner_id;
        let rate = if owner == NEUTRAL_PLAYER_ID {
            misc_var::CONVERT_NEUTRAL_ROOM_HEALTH
        } else {
            misc_var::CONVERT_ROOM_HEALTH
        };
        let damage = tile_work::per_swing(
            self.level_variable(rate) / self.ticks_per_sec as i32,
            Self::efficiency(None),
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
            self.mark_dirty(*cx, *cy);
        }
        if let Some(room) = self.rooms.get_mut(room_index as usize) {
            room.owner_id = player_id;
            room.health = room.max_health;
        }
        let _ = kwd;
    }

    /// Порт `isClaimableTile` (упрощённо, через флаги — порт MapInformation).
    pub fn is_claimable_tile(&self, kwd: &KwdFile, x: u16, y: u16, player_id: u8) -> bool {
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&tile.terrain_id)) else {
            return false;
        };
        if terrain.has_flag(terrain_flag::OWNABLE) && tile.owner_id != player_id {
            return !terrain.has_flag(terrain_flag::SOLID);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_work_math() {
        assert_eq!(tile_work::per_swing(300, 100), 300);
        assert_eq!(tile_work::per_swing(-130, 100), 130);
        assert_eq!(tile_work::gold_released(1000, 100, 50), 500);
        let m = tile_work::mine(1000, 100, 100, 1000, 25);
        assert_eq!(m.released, 250);
        assert_eq!(m.health, 75);
    }
}
