//! Порт `toniarts.openkeeper.view.control.TorchControl`.
//!
//! Факел — это модель `Torch1` плюс отдельный billboard-квад пламени:
//! 0.3×0.3, смещение `(0.17, 0.2, 0)` в локальных координатах факела,
//! `Alignment.AxialY` (поворот вокруг мировой Y к камере), additive,
//! без записи Z и без отсечения граней. Текстура — горизонтальный атлас
//! `ktorch0..19` (20 кадров, 20 кадров/с), как `LightingSprite.vert`.

use crate::scene::{argb, Vertex};
use crate::torch::TorchPlacement;

/// Порт `TorchControl.FRAMES`.
pub const FRAMES: usize = 20;
/// Порт `TorchControl.FLAME_SIZE`.
pub const FLAME_SIZE: f32 = 0.3;
/// Порт `TorchControl.FLAME_WALL_OFFSET`.
pub const FLAME_WALL_OFFSET: f32 = 0.17;
/// Порт `TorchControl` `result.move(FLAME_WALL_OFFSET, 0.2f, 0)`.
pub const FLAME_Y_OFFSET: f32 = 0.2;
/// Порт `LightingSprite.j3md`: `Speed = FRAMES`.
pub const SPEED: f32 = FRAMES as f32;
/// Имя синтетической текстуры-атласа в `TextureCache`.
pub const ATLAS_NAME: &str = "ktorch_atlas";

/// Добавить billboard-квад пламени факела в вершины группы.
///
/// `camera_eye` — мировая позиция камеры (jME `Camera.location`),
/// `time` — `g_Time` в секундах.
pub fn append(
    vertices: &mut Vec<Vertex>,
    torch: &TorchPlacement,
    camera_eye: [f32; 3],
    time: f32,
) {
    // Порт шейдера: selectedTile = int(g_Time * Speed), mod FRAMES.
    let frame = ((time * SPEED) as i32).rem_euclid(FRAMES as i32) as f32;

    // Смещение пламени в локальных координатах факела; сам факел повёрнут
    // на `torch.rotation` вокруг Y (порт `spatial.rotate(0, angleY, 0)`).
    let (sin_t, cos_t) = torch.rotation.sin_cos();
    let origin_x = torch.position[0] + FLAME_WALL_OFFSET * cos_t;
    let origin_y = torch.position[1] + FLAME_Y_OFFSET;
    let origin_z = torch.position[2] - FLAME_WALL_OFFSET * sin_t;

    // Billboard AxialY: локальная +Z квада смотрит на камеру, Y остаётся
    // мировым. Для поворота вокруг Y локальная +Z → (sin a, 0, cos a).
    let dx = camera_eye[0] - origin_x;
    let dz = camera_eye[2] - origin_z;
    let (sin_b, cos_b) = dx.atan2(dz).sin_cos();

    let half = FLAME_SIZE * 0.5;
    // (x, y, u, v): квад снизу вверх, центр по X.
    let corners = [
        (-half, 0.0, 0.0, 0.0),
        (half, 0.0, 1.0, 0.0),
        (half, FLAME_SIZE, 1.0, 1.0),
        (-half, FLAME_SIZE, 0.0, 1.0),
    ];
    let order = [0usize, 1, 2, 0, 2, 3];
    for i in order {
        let (x, y, u, v) = corners[i];
        vertices.push(Vertex {
            x: origin_x + x * cos_b,
            y: origin_y + y,
            z: origin_z - x * sin_b,
            color: argb(255, 255, 255, 255),
            // Порт LightingSprite.vert: (u + tile) / NumberOfTiles.
            u: (u + frame) / FRAMES as f32,
            v,
        });
    }
}
