//! Факелы на стенах: порт `TorchPlacement` и `MapViewController.addTorch`.
//!
//! Направление и позиция зависят от чётности координат тайла, модель —
//! `Torch1` (или модель комнаты), высота — стена/комната (`light_height`,
//! `torch_height`, fallback 1.5).

use std::collections::HashMap;

use ok_assets::kwd::art::ArtResource;
use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;
use ok_game::world::{find_wall_furniture_tiles, RoomInstance, WallDirection};

/// Порт `LightConstants.DEFAULT_TORCH_LIGHT_HEIGHT_TILES_FALLBACK`.
const DEFAULT_TORCH_LIGHT_HEIGHT: f32 = 1.5;

/// Направление взгляда на стену из `MapViewController` (NORTH — y - 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TorchDirection {
    North,
    West,
    South,
    East,
}

impl TorchDirection {
    fn neighbour(self) -> (i32, i32) {
        match self {
            Self::North => (0, -1),
            Self::West => (-1, 0),
            Self::South => (0, 1),
            Self::East => (1, 0),
        }
    }

    /// Порт `addTorch`: `angleY` и смещение от центра тайла.
    fn placement(self) -> (f32, (f32, f32)) {
        match self {
            Self::North => (-std::f32::consts::FRAC_PI_2, (0.0, -0.5)),
            Self::West => (0.0, (-0.5, 0.0)),
            Self::South => (std::f32::consts::FRAC_PI_2, (0.0, 0.5)),
            Self::East => (std::f32::consts::PI, (0.5, 0.0)),
        }
    }
}

const ALL: [TorchDirection; 4] = [
    TorchDirection::North,
    TorchDirection::West,
    TorchDirection::South,
    TorchDirection::East,
];
const HORIZONTAL: [TorchDirection; 2] = [TorchDirection::North, TorchDirection::South];
const VERTICAL: [TorchDirection; 2] = [TorchDirection::West, TorchDirection::East];

/// Порт `TorchPlacement.getTorchDirections(x, y)`.
fn base_directions(x: u16, y: u16) -> Vec<TorchDirection> {
    let horizontal = x % 2 != 0;
    let vertical = y % 2 == 0;
    match (horizontal, vertical) {
        (true, true) => ALL.to_vec(),
        (true, false) => HORIZONTAL.to_vec(),
        (false, true) => VERTICAL.to_vec(),
        (false, false) => Vec::new(),
    }
}

/// Порт `TorchPlacement.getTorchDirections(x, y, roomInstance)`.
fn torch_directions(
    x: u16,
    y: u16,
    room: Option<&RoomInstance>,
    kwd: &KwdFile,
) -> Vec<TorchDirection> {
    let base = base_directions(x, y);
    let Some(room) = room else {
        return base;
    };
    // Torture Chamber и Casino: факелы между настенной мебелью.
    if room.room_id != 12 && room.room_id != 15 {
        return base;
    }
    let Some(room_def) = kwd
        .rooms_by_terrain_id
        .as_ref()
        .and_then(|rooms| rooms.get(&room.terrain_id))
    else {
        return base;
    };

    let mut x_parity: Option<u16> = None;
    let mut y_parity: Option<u16> = None;
    for ((px, py), direction) in find_wall_furniture_tiles(room, room_def) {
        if matches!(direction, WallDirection::North | WallDirection::South) {
            x_parity = Some(px & 1);
        } else {
            y_parity = Some(py & 1);
        }
    }

    let mut directions = Vec::with_capacity(4);
    for direction in ALL {
        let north_or_south =
            matches!(direction, TorchDirection::North | TorchDirection::South);
        let parity = if north_or_south { x_parity } else { y_parity };
        if let Some(parity) = parity {
            let value = if north_or_south { x } else { y };
            if value & 1 != parity {
                directions.push(direction);
            }
        }
    }
    directions
}

/// Порт `TorchPlacement.hasTorches`.
fn has_torches(terrain: &Terrain) -> bool {
    if !terrain.has_flag(terrain_flag::TORCH) {
        return false;
    }
    if terrain.has_flag(terrain_flag::IMPENETRABLE) {
        return true;
    }
    !(has_resource(&terrain.side_resource) && has_resource(&terrain.top_resource))
}

fn has_resource(resource: &Option<ArtResource>) -> bool {
    resource
        .as_ref()
        .map(|r| !r.name.is_empty())
        .unwrap_or(false)
}

/// Порт `MapViewController.getTorchTerrain`.
fn torch_terrain<'a>(
    kwd: &'a KwdFile,
    world: &ok_game::World,
    x: i32,
    y: i32,
) -> Option<&'a Terrain> {
    if x < 0 || y < 0 {
        return None;
    }
    let tile = world.tile(x as u16, y as u16)?;
    let terrain = kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id)?;
    if has_torches(terrain) {
        Some(terrain)
    } else {
        None
    }
}

/// Готовый факел: модель, мировая позиция и поворот.
#[derive(Debug, Clone)]
pub struct TorchPlacement {
    pub model: String,
    pub position: [f32; 3],
    pub rotation: f32,
}

/// Порт `handleTorch`/`addTorch` для всех тайлов карты.
pub fn build(world: &ok_game::World, kwd: &KwdFile) -> Vec<TorchPlacement> {
    // Тайл → инстанс комнаты (порт `roomCoordinates`).
    let mut room_by_coord: HashMap<(u16, u16), usize> = HashMap::new();
    for (index, room) in world.rooms.iter().enumerate() {
        for &coordinate in &room.coordinates {
            room_by_coord.insert(coordinate, index);
        }
    }

    let mut result = Vec::new();
    for tile in &world.tiles {
        let Some(terrain) = kwd
            .terrain_tiles
            .as_ref()
            .and_then(|t| t.get(&tile.terrain_id))
        else {
            continue;
        };
        // Факелы только на не-SOLID полу (fog of war считаем исследованным).
        if terrain.has_flag(terrain_flag::SOLID) {
            continue;
        }
        let room = room_by_coord
            .get(&(tile.x, tile.y))
            .and_then(|index| world.rooms.get(*index));
        for direction in torch_directions(tile.x, tile.y, room, kwd) {
            let (dx, dy) = direction.neighbour();
            let Some(wall_terrain) =
                torch_terrain(kwd, world, tile.x as i32 + dx, tile.y as i32 + dy)
            else {
                continue;
            };
            if let Some(placement) = add_torch(tile.x, tile.y, direction, wall_terrain, terrain, room, kwd)
            {
                result.push(placement);
            }
            // DKII: не более одного факела на тайл.
            break;
        }
    }
    result
}

/// Порт `MapViewController.addTorch` (без источника света).
fn add_torch(
    tile_x: u16,
    tile_y: u16,
    direction: TorchDirection,
    wall_terrain: &Terrain,
    tile_terrain: &Terrain,
    room: Option<&RoomInstance>,
    kwd: &KwdFile,
) -> Option<TorchPlacement> {
    // Модель `Torch1`, если комната не задаёт свою.
    let mut model = Some("Torch1".to_string());
    let mut height = wall_terrain.light_height;
    let (angle, offset) = direction.placement();

    if tile_terrain.has_flag(terrain_flag::ROOM) {
        let Some(room_def) = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&tile_terrain.terrain_id))
        else {
            return None;
        };
        model = room_def
            .torch
            .as_ref()
            .filter(|r| !r.name.is_empty())
            .map(|r| r.name.clone());
        // Флаги TORCH_COLOR_* добавляют полный канал (LightConstants.withBonus).
        let bonus = |channel: u8, flag: u32| -> u8 {
            if room_def.flags & flag != 0 {
                channel.saturating_add(0xFF)
            } else {
                channel
            }
        };
        let red = bonus(room_def.torch_color.red, room_flag::TORCH_COLOR_RED);
        let green = bonus(room_def.torch_color.green, room_flag::TORCH_COLOR_GREEN);
        let blue = bonus(room_def.torch_color.blue, room_flag::TORCH_COLOR_BLUE);
        // Нулевой цвет комнаты = свет по умолчанию (fallback-высота 1.5).
        height = if red == 0 && green == 0 && blue == 0 {
            DEFAULT_TORCH_LIGHT_HEIGHT
        } else {
            room_def.torch_height
        };
        // `room` нужен только для специальных комнат (уже разобран выше).
        let _ = room;
    }

    model.map(|model| TorchPlacement {
        model,
        position: [
            tile_x as f32 + offset.0,
            height,
            tile_y as f32 + offset.1,
        ],
        rotation: angle,
    })
}
