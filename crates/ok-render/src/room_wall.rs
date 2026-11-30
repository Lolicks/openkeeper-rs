//! Стены комнат: порт `RoomConstructor.getWallSpatial`,
//! `createWallEnd` и `createWallMiddle`.
//!
//! Оригинал: `toniarts.openkeeper.view.map.construction.RoomConstructor`,
//! Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
//!
//! Стена строится на SOLID-тайле, соседнем с тайлом комнаты. Модели берутся
//! из `Room.complete_resource` с суффиксами 4..8:
//! - конец секции — две модели (4/5 или 6), повёрнутые на PI и сдвинутые
//!   на ±TILE_WIDTH/4 и -3*TILE_WIDTH/4;
//! - середина — модель 7/8 (чередование по индексу в секции), повёрнутая
//!   на PI и сдвинутая на тайл в сторону стены.
//!
//! Поворот всей стены на `WallDirection.angle()` делает `MapViewController`,
//! поэтому здесь он сразу складывается с локальным поворотом PI.

use ok_assets::kwd::catalog::Room;
use ok_game::world::{RoomInstance, WallDirection};

use std::f32::consts::PI;

/// Порт `WALL_INDEXES = {7, 8}`.
const WALL_INDEXES: [u8; 2] = [7, 8];

/// Один кусок стены комнаты: модель, поворот вокруг Y и смещение
/// относительно SOLID-тайла, на котором стоит стена.
#[derive(Debug, Clone)]
pub struct WallPiece {
    pub model: String,
    pub rotation: f32,
    pub translation: [f32; 3],
}

/// Порт `RoomConstructor.getWallSpatial(Point, WallDirection)`.
///
/// `p` — тайл комнаты, `direction` — сторона, в которую смотрит стена
/// (та же `WallDirection`, что и у секции).
pub fn build_wall(
    instance: &RoomInstance,
    room: &Room,
    p: (u16, u16),
    direction: WallDirection,
) -> Vec<WallPiece> {
    let Some(resource) = room.complete_resource.as_ref() else {
        return Vec::new();
    };
    let name = resource.name.as_str();

    for section in &instance.wall_sections {
        if section.direction != direction {
            continue;
        }
        let Some(index) = section.coordinates.iter().position(|&c| c == p) else {
            continue;
        };
        let section_size = section.coordinates.len();
        if index == 0 || index == section_size - 1 {
            return create_wall_end(
                name,
                direction,
                index == 0,
                index == section_size - 1,
            );
        }
        // Порт `resource + getWallIndex(index)`: 7, 8, 7, 8...
        let wall_index = WALL_INDEXES[index % WALL_INDEXES.len()];
        return create_wall_middle(&format!("{name}{wall_index}"), direction);
    }

    Vec::new()
}

/// Порт `RoomConstructor.createWallEnd`.
fn create_wall_end(
    resource: &str,
    direction: WallDirection,
    first: bool,
    last: bool,
) -> Vec<WallPiece> {
    let flipped = direction == WallDirection::East || direction == WallDirection::North;
    let quarter = 0.25;
    let back = -0.75;
    let move_first = [if flipped { -quarter } else { quarter }, 0.0, back];
    let move_second = [if flipped { quarter } else { -quarter }, 0.0, back];

    // Порядок сортировки заставляет менять местами концевые куски.
    let first_piece = if first {
        if flipped {
            5
        } else {
            4
        }
    } else {
        6
    };
    let second_piece = if last {
        if flipped {
            4
        } else {
            5
        }
    } else {
        6
    };

    vec![
        load_wall_part(&format!("{resource}{first_piece}"), direction, move_first),
        load_wall_part(
            &format!("{resource}{second_piece}"),
            direction,
            move_second,
        ),
    ]
}

/// Порт `RoomConstructor.loadWallPart`: модель поворачивается на PI,
/// затем сдвигается в локальных координатах стены.
fn load_wall_part(model: &str, direction: WallDirection, offset: [f32; 3]) -> WallPiece {
    let (translation, rotation) = compose_wall_transform(direction, offset);
    WallPiece {
        model: model.to_string(),
        rotation,
        translation,
    }
}

/// Порт `RoomConstructor.createWallMiddle`.
fn create_wall_middle(model: &str, direction: WallDirection) -> Vec<WallPiece> {
    let offset = match direction {
        WallDirection::West => [-1.0, 0.0, 0.0],
        WallDirection::South => [0.0, 0.0, 1.0],
        WallDirection::East => [1.0, 0.0, 0.0],
        WallDirection::North => [0.0, 0.0, -1.0],
    };
    let (translation, rotation) = compose_wall_transform(direction, offset);
    vec![WallPiece {
        model: model.to_string(),
        rotation,
        translation,
    }]
}

/// jME: `Spatial.rotate(0, angle, 0)` всей стены после локального
/// `rotate(0, PI, 0)` и `move(offset)`. Итоговый поворот — `angle + PI`,
/// итоговое смещение — `offset`, повёрнутый на `angle`.
fn compose_wall_transform(direction: WallDirection, offset: [f32; 3]) -> ([f32; 3], f32) {
    let angle = direction.angle();
    let (sin_a, cos_a) = angle.sin_cos();
    let rx = offset[0] * cos_a + offset[2] * sin_a;
    let rz = -offset[0] * sin_a + offset[2] * cos_a;
    ([rx, offset[1], rz], angle + PI)
}
