//! Полы комнат: порт `toniarts.openkeeper.view.map.RoomFactory` и
//! `toniarts.openkeeper.view.map.construction.*` (этап: пол, без мебели).
//!
//! Соответствие один-в-один:
//! - `RoomFactory.constructRoom` выбирает конструктор по `TileConstruction`
//!   и имени комнаты;
//! - каждый конструктор возвращает куски (`model` + поворот + смещение),
//!   которые затем загружаются из Meshes.WAD и ставятся в мир.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::catalog::{Room, TileConstruction};
use ok_game::world::RoomInstance;

use std::f32::consts::{FRAC_PI_2, PI};

/// Один кусок пола: имя KMF-модели, поворот вокруг Y и мировое смещение.
/// Вершины модели уже в Y-up; поворот применяется до смещения.
#[derive(Debug, Clone)]
pub struct FloorPiece {
    pub model: String,
    pub rotation: f32,
    /// Смещение в мировых координатах (тайл + локальный сдвиг куска).
    pub translation: [f32; 3],
}

/// Матрица комнаты (порт `EntityInstance.getCoordinatesAsMatrix`).
struct RoomMatrix {
    /// Ширина (`max_x - min_x + 1`).
    width: usize,
    /// Высота (`max_y - min_y + 1`).
    height: usize,
    /// Верхний левый угол матрицы в мировых координатах.
    start_x: i32,
    start_y: i32,
    cells: Vec<bool>,
}

impl RoomMatrix {
    fn from_room(room: &RoomInstance) -> Option<Self> {        let (mut min_x, mut min_y) = (i32::MAX, i32::MAX);
        let (mut max_x, mut max_y) = (i32::MIN, i32::MIN);
        for (x, y) in &room.coordinates {
            let (x, y) = (*x as i32, *y as i32);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        if min_x == i32::MAX {
            return None;
        }
        let width = (max_x - min_x + 1) as usize;
        let height = (max_y - min_y + 1) as usize;
        let mut cells = vec![false; width * height];
        for (x, y) in &room.coordinates {
            let lx = *x as i32 - min_x;
            let ly = *y as i32 - min_y;
            cells[ly as usize * width + lx as usize] = true;
        }
        Some(Self {
            width,
            height,
            start_x: min_x,
            start_y: min_y,
            cells,
        })
    }

    /// Порт `RoomConstructor.hasSameTile(map, x, y)`.
    fn has(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return false;
        }
        self.cells[y as usize * self.width + x as usize]
    }

    /// Порт `DoubleQuadConstructor.isTileInside`.
    fn is_inside(&self, x: i32, y: i32) -> bool {
        if !self.has(x, y) {
            return false;
        }
        self.has(x, y - 1)
            && self.has(x + 1, y - 1)
            && self.has(x + 1, y)
            && self.has(x + 1, y + 1)
            && self.has(x, y + 1)
            && self.has(x - 1, y + 1)
            && self.has(x - 1, y)
            && self.has(x - 1, y - 1)
    }

    /// Соседи тайла (N, NE, E, SE, S, SW, W, NW).
    fn neighbours(&self, x: i32, y: i32) -> [bool; 8] {
        [
            self.has(x, y - 1),
            self.has(x + 1, y - 1),
            self.has(x + 1, y),
            self.has(x + 1, y + 1),
            self.has(x, y + 1),
            self.has(x - 1, y + 1),
            self.has(x - 1, y),
            self.has(x - 1, y - 1),
        ]
    }
}

/// Координаты в порядке Java `TreeSet` (сначала y, затем x).
fn sorted_coordinates(instance: &RoomInstance) -> Vec<(u16, u16)> {
    let mut coords = instance.coordinates.clone();
    coords.sort_unstable_by_key(|&(x, y)| (y, x));
    coords
}

/// Порт `RoomFactory.constructRoom`: пол по типу конструкции.
///
/// `room` — каталог комнат (terrain id → Room), `instance` — инстанс на карте.
pub fn build_floor(instance: &RoomInstance, room: &Room) -> Vec<FloorPiece> {
    let Some(resource) = room.complete_resource.as_ref() else {
        return Vec::new();
    };
    let name = resource.name.as_str();

    match room.tile_construction {
        TileConstruction::ThreeByThree => three_by_three(instance, name),
        TileConstruction::FiveByFiveRotated => five_by_five(instance, room, name),
        TileConstruction::DoubleQuad => {
            if room.name.eq_ignore_ascii_case("Prison") {
                prison(instance, name)
            } else {
                double_quad(instance, name)
            }
        }
        TileConstruction::Quad => {
            if room.name.eq_ignore_ascii_case("Hero Stone Bridge")
                || room.name.eq_ignore_ascii_case("Stone Bridge")
            {
                stone_bridge(instance, name)
            } else {
                quad(instance, name)
            }
        }
        TileConstruction::Normal => normal(instance, name),
        // Остальные конструкции (HeroGate*) — следующий этап.
        _ => Vec::new(),
    }
}

/// Порт `ThreeByThreeConstructor.constructFloor`.
fn three_by_three(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let mut pieces = Vec::with_capacity(instance.coordinates.len());
    // Java: `start` = первая (верхняя левая) координата; кусок i ставится
    // в `p - start`, потом весь узел переносится в `start`, итого — в `p`.
    for (i, (x, y)) in sorted_coordinates(instance).into_iter().enumerate() {
        pieces.push(FloorPiece {
            model: format!("{name}{i}"),
            rotation: 0.0,
            translation: [x as f32, 0.0, y as f32],
        });
    }
    pieces
}

/// Порт `FiveByFiveRotatedConstructor.constructFloor`.
fn five_by_five(instance: &RoomInstance, room: &Room, name: &str) -> Vec<FloorPiece> {
    let Some(matrix) = RoomMatrix::from_room(instance) else {
        return Vec::new();
    };
    // Java: `resource = destroyed ? "Dungeon_Destroyed" : artResource.getName()`.
    let resource = if instance.destroyed {
        "Dungeon_Destroyed"
    } else {
        name
    };
    let mut pieces = Vec::new();

    for (px, py) in sorted_coordinates(instance) {
        let x = px as i32 - matrix.start_x;
        let y = py as i32 - matrix.start_y;
        let mut angle = 0.0f32;
        let piece = if x == 0 && y == 0 {
            angle = FRAC_PI_2;
            3
        } else if x == 4 && y == 0 {
            3
        } else if x == 0 && y == 4 {
            angle = -PI;
            3
        } else if x == 4 && y == 4 {
            angle = -FRAC_PI_2;
            3
        } else if x == 0 {
            angle = -PI;
            2
        } else if x == 4 {
            2
        } else if y == 0 {
            angle = FRAC_PI_2;
            2
        } else if y == 4 {
            angle = -FRAC_PI_2;
            2
        } else if x == 1 && y == 1 {
            0
        } else if x == 3 && y == 1 {
            angle = -FRAC_PI_2;
            0
        } else if x == 1 && y == 3 {
            angle = FRAC_PI_2;
            0
        } else if x == 3 && y == 3 {
            angle = -PI;
            0
        } else if x == 1 {
            angle = FRAC_PI_2;
            1
        } else if x == 3 {
            angle = -FRAC_PI_2;
            1
        } else if y == 1 {
            1
        } else if y == 3 {
            angle = -PI;
            1
        } else {
            // Центр 5x5 — объект сердца, не пол (см. оригинал).
            continue;
        };

        pieces.push(FloorPiece {
            model: format!("{resource}{piece}"),
            rotation: angle,
            translation: [px as f32, 0.0, py as f32],
        });
    }

    pieces
}

/// Порт `QuadConstructor.constructFloor`.
fn quad(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let mut pieces = Vec::new();
    let coords = sorted_coordinates(instance);
    for (x, y) in &coords {
        let n = instance.coordinates.contains(&(*x, y.wrapping_sub(1)));
        let ne = instance
            .coordinates
            .contains(&(x.wrapping_add(1), y.wrapping_sub(1)));
        let e = instance.coordinates.contains(&(x.wrapping_add(1), *y));
        let se = instance
            .coordinates
            .contains(&(x.wrapping_add(1), y.wrapping_add(1)));
        let s = instance.coordinates.contains(&(*x, y.wrapping_add(1)));
        let sw = instance
            .coordinates
            .contains(&(x.wrapping_sub(1), y.wrapping_add(1)));
        let w = instance.coordinates.contains(&(x.wrapping_sub(1), *y));
        let nw = instance
            .coordinates
            .contains(&(x.wrapping_sub(1), y.wrapping_sub(1)));

        quad_pieces(
            &mut pieces,
            name,
            [*x as f32, 0.0, *y as f32],
            [n, ne, e, se, s, sw, w, nw],
            false,
        );
    }
    pieces
}

/// Порт `StoneBridgeConstructor.constructFloor`.
fn stone_bridge(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let mut pieces = Vec::new();
    let coords = sorted_coordinates(instance);
    for (x, y) in &coords {
        let n = instance.coordinates.contains(&(*x, y.wrapping_sub(1)));
        let ne = instance
            .coordinates
            .contains(&(x.wrapping_add(1), y.wrapping_sub(1)));
        let e = instance.coordinates.contains(&(x.wrapping_add(1), *y));
        let se = instance
            .coordinates
            .contains(&(x.wrapping_add(1), y.wrapping_add(1)));
        let s = instance.coordinates.contains(&(*x, y.wrapping_add(1)));
        let sw = instance
            .coordinates
            .contains(&(x.wrapping_sub(1), y.wrapping_add(1)));
        let w = instance.coordinates.contains(&(x.wrapping_sub(1), *y));
        let nw = instance
            .coordinates
            .contains(&(x.wrapping_sub(1), y.wrapping_sub(1)));

        quad_pieces(
            &mut pieces,
            name,
            [*x as f32, 0.0, *y as f32],
            [n, ne, e, se, s, sw, w, nw],
            true,
        );
    }
    pieces
}

/// Общая часть `QuadConstructor.constructQuad` и
/// `StoneBridgeConstructor` (различаются углами в 4 ветках).
fn quad_pieces(
    out: &mut Vec<FloorPiece>,
    name: &str,
    tile: [f32; 3],
    [n, ne, e, se, s, sw, w, nw]: [bool; 8],
    stone_bridge: bool,
) {
    const Q: f32 = 0.25;
    for i in 0..2 {
        for k in 0..2 {
            let (piece, angle, dx, dz) = match (i, k) {
                (0, 0) => {
                    let (p, a) = if n && w && nw {
                        (3, -FRAC_PI_2)
                    } else if n && w && !nw {
                        (2, -FRAC_PI_2)
                    } else if !n && w {
                        (0, if stone_bridge { PI } else { 0.0 })
                    } else if n && !w {
                        (0, FRAC_PI_2)
                    } else {
                        (1, FRAC_PI_2)
                    };
                    (p, a, -Q, -Q)
                }
                (1, 0) => {
                    let (p, a) = if n && e && ne {
                        (3, PI)
                    } else if n && e && !ne {
                        (2, PI)
                    } else if !n && e {
                        (0, 0.0)
                    } else if n && !e {
                        (0, if stone_bridge { FRAC_PI_2 } else { -FRAC_PI_2 })
                    } else {
                        (1, 0.0)
                    };
                    (p, a, Q, -Q)
                }
                (0, 1) => {
                    let (p, a) = if s && w && sw {
                        (3, 0.0)
                    } else if s && w && !sw {
                        (2, 0.0)
                    } else if !s && w {
                        (0, PI)
                    } else if s && !w {
                        (0, if stone_bridge { -FRAC_PI_2 } else { FRAC_PI_2 })
                    } else {
                        (1, PI)
                    };
                    (p, a, -Q, Q)
                }
                _ => {
                    let (p, a) = if s && e && se {
                        (3, FRAC_PI_2)
                    } else if s && e && !se {
                        (2, FRAC_PI_2)
                    } else if !s && e {
                        (0, if stone_bridge { 0.0 } else { PI })
                    } else if s && !e {
                        (0, -FRAC_PI_2)
                    } else {
                        (1, -FRAC_PI_2)
                    };
                    (p, a, Q, Q)
                }
            };
            out.push(FloorPiece {
                model: format!("{name}{piece}"),
                rotation: angle,
                translation: [tile[0] + dx, tile[1], tile[2] + dz],
            });
        }
    }
}

/// Порт `DoubleQuadConstructor.constructFloor` (без особых комнат).
fn double_quad(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let Some(matrix) = RoomMatrix::from_room(instance) else {
        return Vec::new();
    };
    let mut pieces = Vec::new();
    for y in 0..matrix.height as i32 {
        for x in 0..matrix.width as i32 {
            if !matrix.has(x, y) {
                continue;
            }
            let wx = matrix.start_x as f32 + x as f32;
            let wz = matrix.start_y as f32 + y as f32;
            double_quad_tile(&mut pieces, &matrix, name, x, y, [wx, 0.0, wz]);
        }
    }
    pieces
}

/// Порт `PrisonConstructor.constructFloor`: дверь `PRISON14` на первом
/// тайле, у которого южный сосед полностью внутри комнаты.
fn prison(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let Some(matrix) = RoomMatrix::from_room(instance) else {
        return Vec::new();
    };
    let mut pieces = Vec::new();
    let mut door = false;
    for y in 0..matrix.height as i32 {
        for x in 0..matrix.width as i32 {
            if !matrix.has(x, y) {
                continue;
            }
            let wx = matrix.start_x as f32 + x as f32;
            let wz = matrix.start_y as f32 + y as f32;
            if !door && matrix.is_inside(x, y + 1) {
                pieces.push(FloorPiece {
                    model: format!("{name}14"),
                    rotation: 0.0,
                    translation: [wx - 0.25, 0.0, wz - 0.25],
                });
                door = true;
                continue;
            }
            double_quad_tile(&mut pieces, &matrix, name, x, y, [wx, 0.0, wz]);
        }
    }
    pieces
}

/// Порт `DoubleQuadConstructor.constructQuad` для одного тайла.
fn double_quad_tile(
    out: &mut Vec<FloorPiece>,
    matrix: &RoomMatrix,
    name: &str,
    x: i32,
    y: i32,
    tile: [f32; 3],
) {
    let [n, ne, e, se, s, sw, w, nw] = matrix.neighbours(x, y);
    let north_inside = matrix.is_inside(x, y - 1);
    let north_east_inside = matrix.is_inside(x + 1, y - 1);
    let east_inside = matrix.is_inside(x + 1, y);
    let south_east_inside = matrix.is_inside(x + 1, y + 1);
    let south_inside = matrix.is_inside(x, y + 1);
    let south_west_inside = matrix.is_inside(x - 1, y + 1);
    let west_inside = matrix.is_inside(x - 1, y);
    let north_west_inside = matrix.is_inside(x - 1, y - 1);
    let inside = n && ne && nw && e && se && s && sw && w;

    const Q: f32 = 0.25;
    for i in 0..2 {
        for k in 0..2 {
            let (piece, angle, dx, dz) = match (i, k) {
                (0, 0) => {
                    if inside {
                        (13, 0.0, -Q, -Q)
                    } else if north_inside && west_inside {
                        (12, FRAC_PI_2, -Q, -Q)
                    } else if north_west_inside && west_inside {
                        (10, -FRAC_PI_2, -Q, -Q)
                    } else if north_west_inside && north_inside {
                        (10, PI, -Q, -Q)
                    } else if west_inside && n && nw {
                        (10, -FRAC_PI_2, -Q, -Q)
                    } else if north_inside && w && nw {
                        (10, PI, -Q, -Q)
                    } else if north_west_inside && n && w {
                        (11, -FRAC_PI_2, -Q, -Q)
                    } else if n && nw && w {
                        (3, 0.0, -Q, -Q)
                    } else if n && w {
                        (2, FRAC_PI_2, -Q, -Q)
                    } else if !n && !w {
                        (1, FRAC_PI_2, -Q, -Q)
                    } else if n && !w {
                        (0, FRAC_PI_2, -Q, -Q)
                    } else {
                        (0, 0.0, -Q, -Q)
                    }
                }
                (1, 0) => {
                    if inside {
                        (13, 0.0, Q, -Q)
                    } else if north_inside && east_inside {
                        (12, 0.0, Q, -Q)
                    } else if north_east_inside && east_inside {
                        (10, FRAC_PI_2, Q, -Q)
                    } else if north_east_inside && north_inside {
                        (10, PI, Q, -Q)
                    } else if east_inside && n && ne {
                        (10, FRAC_PI_2, Q, -Q)
                    } else if north_inside && e && ne {
                        (10, PI, Q, -Q)
                    } else if north_east_inside && n && ne {
                        (11, PI, Q, -Q)
                    } else if n && ne && e {
                        (3, 0.0, Q, -Q)
                    } else if n && e {
                        (2, 0.0, Q, -Q)
                    } else if !n && !e {
                        (1, 0.0, Q, -Q)
                    } else if n && !e {
                        (0, -FRAC_PI_2, Q, -Q)
                    } else {
                        (0, 0.0, Q, -Q)
                    }
                }
                (0, 1) => {
                    if inside {
                        (13, 0.0, -Q, Q)
                    } else if south_inside && west_inside {
                        (12, PI, -Q, Q)
                    } else if south_west_inside && west_inside {
                        (10, -FRAC_PI_2, -Q, Q)
                    } else if south_west_inside && south_inside {
                        (10, 0.0, -Q, Q)
                    } else if west_inside && s && sw {
                        (10, -FRAC_PI_2, -Q, Q)
                    } else if south_inside && w && sw {
                        (10, 0.0, -Q, Q)
                    } else if south_west_inside && s && w {
                        (11, 0.0, -Q, Q)
                    } else if s && sw && w {
                        (3, 0.0, -Q, Q)
                    } else if s && w {
                        (2, PI, -Q, Q)
                    } else if !s && !w {
                        (1, PI, -Q, Q)
                    } else if !w && s {
                        (0, FRAC_PI_2, -Q, Q)
                    } else {
                        (0, PI, -Q, Q)
                    }
                }
                _ => {
                    if inside {
                        (13, 0.0, Q, Q)
                    } else if south_inside && east_inside {
                        (12, -FRAC_PI_2, Q, Q)
                    } else if south_east_inside && east_inside {
                        (10, FRAC_PI_2, Q, Q)
                    } else if south_east_inside && south_inside {
                        (10, 0.0, Q, Q)
                    } else if east_inside && s && se {
                        (10, FRAC_PI_2, Q, Q)
                    } else if south_inside && e && se {
                        (10, 0.0, Q, Q)
                    } else if south_east_inside && s && se {
                        (11, FRAC_PI_2, Q, Q)
                    } else if s && se && e {
                        (3, 0.0, Q, Q)
                    } else if s && e {
                        (2, -FRAC_PI_2, Q, Q)
                    } else if !s && !e {
                        (1, -FRAC_PI_2, Q, Q)
                    } else if !e && s {
                        (0, -FRAC_PI_2, Q, Q)
                    } else {
                        (0, PI, Q, Q)
                    }
                }
            };
            out.push(FloorPiece {
                model: format!("{name}{piece}"),
                rotation: angle,
                translation: [tile[0] + dx, tile[1], tile[2] + dz],
            });
        }
    }
}

/// Порт `NormalConstructor.constructFloor`.
fn normal(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let Some(matrix) = RoomMatrix::from_room(instance) else {
        return Vec::new();
    };
    let mut pieces = Vec::new();
    // Java: внешний цикл по x, внутренний по y.
    for x in 0..matrix.width as i32 {
        for y in 0..matrix.height as i32 {
            if !matrix.has(x, y) {
                continue;
            }
            let wx = matrix.start_x as f32 + x as f32;
            let wz = matrix.start_y as f32 + y as f32;
            let [n, ne, e, se, s, sw, w, nw] = matrix.neighbours(x, y);
            if n && ne && e && se && s && sw && w && nw {
                // `useBigFloorTile` по умолчанию true.
                pieces.push(FloorPiece {
                    model: format!("{name}9"),
                    rotation: 0.0,
                    translation: [wx, 0.0, wz],
                });
            } else {
                quad_pieces(
                    &mut pieces,
                    name,
                    [wx, 0.0, wz],
                    [n, ne, e, se, s, sw, w, nw],
                    false,
                );
            }
        }
    }
    pieces
}
