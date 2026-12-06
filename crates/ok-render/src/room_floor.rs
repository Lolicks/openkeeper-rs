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
            } else if room.name.eq_ignore_ascii_case("Combat Pit") {
                // Порт `RoomFactory`: Combat Pit -> `CombatPitConstructor`.
                combat_pit(instance, name)
            } else {
                // Temple: пол строится как у `DoubleQuadConstructor`; водоёмы
                // отдельно — `build_temple_pools`.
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
        TileConstruction::Normal => {
            // Порт `RoomFactory`: "Work Shop" -> `WorkshopConstructor`.
            if room.name.eq_ignore_ascii_case("Work Shop") {
                workshop(instance, name)
            } else {
                normal(instance, name)
            }
        }
        // Порт `RoomFactory`: HeroGate* -> отдельные конструкторы R8.
        TileConstruction::HeroGate => hero_gate(instance, room, name),
        TileConstruction::HeroGateTwoByTwo => hero_gate_two_by_two(instance, name),
        TileConstruction::HeroGateThreeByOne => hero_gate_three_by_one(instance, name),
        TileConstruction::HeroGateFrontEnd => hero_gate_front_end(instance, name),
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

/// Порт `CombatPitConstructor.constructFloor`: пол `DoubleQuadConstructor`
/// плюс дверь `14` на первом тайле, у которого южный сосед полностью внутри.
fn combat_pit(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let Some(matrix) = RoomMatrix::from_room(instance) else {
        return Vec::new();
    };
    let mut pieces = Vec::new();
    let mut door = false;
    // Java: внешний цикл по y, внутренний по x.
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

/// Один связный водоём внутри комнаты (порт `EntityInstance<Terrain>` из
/// `TempleConstructor`). Координаты — мировые, в порядке `TreeSet` (y, x).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaterPool {
    pub coordinates: Vec<(u16, u16)>,
}

/// Порт `TempleConstructor.constructFloor`: водоёмы — связные (N/E/S/W)
/// области полностью внутренних тайлов. Пол строится как `double_quad`.
pub fn build_temple_pools(instance: &RoomInstance) -> Vec<WaterPool> {
    let Some(matrix) = RoomMatrix::from_room(instance) else {
        return Vec::new();
    };
    let mut visited = std::collections::HashSet::new();
    let mut pools = Vec::new();
    // Java: внешний цикл по y, внутренний по x.
    for y in 0..matrix.height as i32 {
        for x in 0..matrix.width as i32 {
            if !matrix.has(x, y) || visited.contains(&(x, y)) {
                continue;
            }
            if !matrix.is_inside(x, y) {
                continue;
            }
            let mut batch = Vec::new();
            find_inside_batch(&matrix, x, y, &mut visited, &mut batch);
            if batch.is_empty() {
                continue;
            }
            batch.sort_unstable_by_key(|&(x, y)| (y, x));
            pools.push(WaterPool {
                coordinates: batch
                    .into_iter()
                    .map(|(x, y)| {
                        (
                            (matrix.start_x + x) as u16,
                            (matrix.start_y + y) as u16,
                        )
                    })
                    .collect(),
            });
        }
    }
    pools
}

/// Порт `TempleConstructor.findInsideBatch`: заливка только по полностью
/// внутренним тайлам, четыре стороны.
fn find_inside_batch(
    matrix: &RoomMatrix,
    x: i32,
    y: i32,
    visited: &mut std::collections::HashSet<(i32, i32)>,
    out: &mut Vec<(i32, i32)>,
) {
    if visited.contains(&(x, y)) || !matrix.is_inside(x, y) {
        return;
    }
    visited.insert((x, y));
    out.push((x, y));
    find_inside_batch(matrix, x, y - 1, visited, out);
    find_inside_batch(matrix, x + 1, y, visited, out);
    find_inside_batch(matrix, x, y + 1, visited, out);
    find_inside_batch(matrix, x - 1, y, visited, out);
}

/// Порт `HeroGateConstructor.constructFloor` (R8).
fn hero_gate(instance: &RoomInstance, room: &Room, name: &str) -> Vec<FloorPiece> {
    let mut pieces = Vec::new();
    let has = |x: u16, y: u16| instance.coordinates.contains(&(x, y));
    for (x, y) in sorted_coordinates(instance) {
        let n = y > 0 && has(x, y - 1);
        let e = has((x as i32 + 1) as u16, y);
        let s = has(x, (y as i32 + 1) as u16);
        let w = x > 0 && has(x - 1, y);

        let mut piece = 2;
        let mut angle = 0.0f32;
        if !n && e && w {
            piece = 1;
        } else if !s && !e && !w {
            // Тупик: сначала кладётся `cap_resource`, затем обычный кусок 9.
            if let Some(cap) = room.cap_resource.as_ref() {
                pieces.push(FloorPiece {
                    model: cap.name.clone(),
                    rotation: 0.0,
                    translation: [x as f32, 0.0, y as f32],
                });
            }
            piece = 9;
        } else if !w {
            piece = 3;
        } else if !e {
            piece = 3;
            angle = -PI;
        }

        pieces.push(FloorPiece {
            model: format!("{name}{piece}"),
            rotation: angle,
            translation: [x as f32, 0.0, y as f32],
        });
    }
    pieces
}

/// Порт `HeroGateTwoByTwoConstructor.constructFloor` (R8): куски 0..n по
/// порядку координат.
fn hero_gate_two_by_two(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    sorted_coordinates(instance)
        .into_iter()
        .enumerate()
        .map(|(i, (x, y))| FloorPiece {
            model: format!("{name}{i}"),
            rotation: 0.0,
            translation: [x as f32, 0.0, y as f32],
        })
        .collect()
}

/// Порт `HeroGateThreeByOneConstructor.constructFloor` (R8).
///
/// `Thing.Room.Direction`: NORTH = 0, EAST = 2, SOUTH = 4, WEST = 6.
fn hero_gate_three_by_one(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let direction = instance.direction;
    let west_or_south = matches!(direction, Some(6) | Some(4));
    let angle = match direction {
        Some(0) => -FRAC_PI_2, // NORTH
        Some(2) => PI,        // EAST
        Some(4) => FRAC_PI_2, // SOUTH
        _ => 0.0,             // WEST (и отсутствие направления)
    };
    sorted_coordinates(instance)
        .into_iter()
        .enumerate()
        .map(|(j, (x, y))| {
            let piece = if west_or_south { j as i32 + 3 } else { 5 - j as i32 };
            FloorPiece {
                model: format!("{name}{piece}"),
                rotation: angle,
                translation: [x as f32, 0.0, y as f32],
            }
        })
        .collect()
}

/// Порт `HeroGateFrontEndConstructor.constructFloor` (R8): только пол
/// (кампанейский стол/уровни — UI, в мир не переносится). Куски 1..n,
/// для 13 и 15 — копия тайла на один назад (фикс широкого экрана).
fn hero_gate_front_end(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    let mut pieces = Vec::new();
    for (i, (x, y)) in sorted_coordinates(instance).into_iter().enumerate() {
        let piece = i + 1;
        pieces.push(FloorPiece {
            model: format!("{name}{piece}"),
            rotation: 0.0,
            translation: [x as f32, 0.0, y as f32],
        });
        if piece == 13 || piece == 15 {
            pieces.push(FloorPiece {
                model: format!("{name}{piece}"),
                rotation: 0.0,
                translation: [x as f32, 0.0, y as f32 + 1.0],
            });
        }
    }
    pieces
}

/// Порт `NormalConstructor.constructFloor` (обычная комната).
fn normal(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    normal_floor(instance, name, false)
}

/// Порт `WorkshopConstructor` (R10): большие плиты не касаются даже
/// сторонами (диагональ разрешена). Состояние `bigTiles` ведётся в том же
/// порядке обхода, что и Java (x снаружи, y внутри).
fn workshop(instance: &RoomInstance, name: &str) -> Vec<FloorPiece> {
    normal_floor(instance, name, true)
}

fn normal_floor(instance: &RoomInstance, name: &str, workshop: bool) -> Vec<FloorPiece> {
    let Some(matrix) = RoomMatrix::from_room(instance) else {
        return Vec::new();
    };
    let mut pieces = Vec::new();
    let mut big_tiles = if workshop {
        Some(vec![false; matrix.width * matrix.height])
    } else {
        None
    };
    // Java: внешний цикл по x, внутренний по y.
    for x in 0..matrix.width as i32 {
        for y in 0..matrix.height as i32 {
            if !matrix.has(x, y) {
                continue;
            }
            let wx = matrix.start_x as f32 + x as f32;
            let wz = matrix.start_y as f32 + y as f32;
            let [n, ne, e, se, s, sw, w, nw] = matrix.neighbours(x, y);
            let all_neighbours = n && ne && e && se && s && sw && w && nw;
            let use_big = all_neighbours
                && big_tiles
                    .as_mut()
                    .map_or(true, |state| {
                        workshop_use_big(state, matrix.width, matrix.height, x, y)
                    });
            if use_big {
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

/// Порт `WorkshopConstructor.useBigFloorTile`.
fn workshop_use_big(
    state: &mut [bool],
    width: usize,
    height: usize,
    x: i32,
    y: i32,
) -> bool {
    let at = |x: i32, y: i32| -> bool {
        if x < 0 || y < 0 || x as usize >= width || y as usize >= height {
            return false;
        }
        state[y as usize * width + x as usize]
    };
    let n = at(x, y - 1);
    let e = at(x + 1, y);
    let s = at(x, y + 1);
    let w = at(x - 1, y);
    if !n && !e && !s && !w {
        state[y as usize * width + x as usize] = true;
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::art::{ArtResource, ArtResourceData};

    fn art(name: &str) -> ArtResource {
        ArtResource {
            name: name.into(),
            flags: 0,
            type_raw: 0,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::Sprite {
                width: 1.0,
                height: 1.0,
                frames: 1,
            },
        }
    }

    fn room(name: &str, tile_construction: TileConstruction) -> Room {
        Room {
            name: name.into(),
            complete_resource: Some(art(name)),
            cap_resource: Some(art("GateCap")),
            tile_construction,
            ..Room::default()
        }
    }

    fn instance(coordinates: &[(u16, u16)], direction: Option<u8>) -> RoomInstance {
        RoomInstance {
            room_id: 1,
            terrain_id: 1,
            has_thing: false,
            direction,
            initial_health: 100,
            coordinates: coordinates.to_vec(),
            owner_id: 1,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        }
    }

    fn rect(width: u16, height: u16) -> Vec<(u16, u16)> {
        let mut coordinates = Vec::new();
        for y in 0..height {
            for x in 0..width {
                coordinates.push((x, y));
            }
        }
        coordinates
    }

    #[test]
    fn hero_gate_floor_pieces_match_constructor() {
        // R8: ветки `HeroGateConstructor.constructFloor` для 1x3 коридора.
        let gate = room("Gate", TileConstruction::HeroGate);
        let pieces = build_floor(&instance(&[(0, 0), (1, 0), (2, 0)], None), &gate);
        let models: Vec<&str> = pieces.iter().map(|p| p.model.as_str()).collect();
        assert_eq!(models, ["Gate3", "Gate1", "Gate3"]);
        // Восточный край поворачивается на -PI (`!E`).
        assert_eq!(pieces[2].rotation, -PI);
        // Куски стоят в мировых координатах тайла.
        assert_eq!(pieces[1].translation, [1.0, 0.0, 0.0]);
    }

    #[test]
    fn hero_gate_dead_end_emits_cap_before_piece_9() {
        // R8: `!S && !E && !W` — cap_resource + обычный кусок 9 на том же тайле.
        let gate = room("Gate", TileConstruction::HeroGate);
        let pieces = build_floor(&instance(&[(5, 5)], None), &gate);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].model, "GateCap");
        assert_eq!(pieces[1].model, "Gate9");
        assert_eq!(pieces[0].translation, [5.0, 0.0, 5.0]);
        assert_eq!(pieces[1].translation, [5.0, 0.0, 5.0]);
    }

    #[test]
    fn hero_gate_two_by_two_floor_uses_coordinate_order() {
        // R8: `HeroGateTwoByTwoConstructor` — модель = имя + индекс.
        let gate = room("Gate2x2", TileConstruction::HeroGateTwoByTwo);
        let pieces = build_floor(&instance(&rect(2, 2), None), &gate);
        let models: Vec<&str> = pieces.iter().map(|p| p.model.as_str()).collect();
        assert_eq!(models, ["Gate2x20", "Gate2x21", "Gate2x22", "Gate2x23"]);
        assert_eq!(pieces[2].translation, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn hero_gate_three_by_one_floor_rotates_by_direction() {
        // R8: NORTH -> 5-j и -HALF_PI.
        let gate = room("Gate3x1", TileConstruction::HeroGateThreeByOne);
        let north = build_floor(
            &instance(&[(0, 0), (1, 0), (2, 0)], Some(0)),
            &gate,
        );
        let models: Vec<&str> = north.iter().map(|p| p.model.as_str()).collect();
        assert_eq!(models, ["Gate3x15", "Gate3x14", "Gate3x13"]);
        assert!(north.iter().all(|p| p.rotation == -FRAC_PI_2));

        // WEST -> j+3 и без поворота.
        let west = build_floor(
            &instance(&[(0, 0), (1, 0), (2, 0)], Some(6)),
            &gate,
        );
        let models: Vec<&str> = west.iter().map(|p| p.model.as_str()).collect();
        assert_eq!(models, ["Gate3x13", "Gate3x14", "Gate3x15"]);
        assert!(west.iter().all(|p| p.rotation == 0.0));
    }

    #[test]
    fn combat_pit_places_door_on_first_tile_with_south_inside() {
        // R9: 3x3, первый тайл с полностью внутренним южным соседом — (1,0).
        let pit = room("Combat Pit", TileConstruction::DoubleQuad);
        let pieces = build_floor(&instance(&rect(3, 3), None), &pit);
        let doors: Vec<&FloorPiece> = pieces
            .iter()
            .filter(|p| p.model == "Combat Pit14")
            .collect();
        assert_eq!(doors.len(), 1);
        assert_eq!(doors[0].translation, [0.75, 0.0, -0.25]);
        // 1 дверь + 8 тайлов по 4 куска `DoubleQuad`.
        assert_eq!(pieces.len(), 1 + 8 * 4);
    }

    #[test]
    fn temple_pools_cover_fully_inside_tiles() {
        // R9: у 5x5 полностью внутренние — 3x3 = 9 тайлов, один водоём.
        let temple = room("Temple", TileConstruction::DoubleQuad);
        let pools = build_temple_pools(&instance(&rect(5, 5), None));
        assert_eq!(pools.len(), 1);
        assert_eq!(pools[0].coordinates.len(), 9);
        assert!(pools[0].coordinates.contains(&(1, 1)));
        assert!(pools[0].coordinates.contains(&(3, 3)));
        assert!(!pools[0].coordinates.contains(&(0, 0)));
    }

    #[test]
    fn temple_floor_is_still_double_quad() {
        // R9: водоёмы не заменяют пол — он строится для всех тайлов.
        let temple = room("Temple", TileConstruction::DoubleQuad);
        let pieces = build_floor(&instance(&rect(3, 3), None), &temple);
        assert_eq!(pieces.len(), 9 * 4);
    }

    #[test]
    fn workshop_big_tiles_never_touch_orthogonally() {
        // R10: в обычной комнате 4 больших плиты (2x2 внутри), в Work Shop —
        // только две, и они соприкасаются лишь по диагонали.
        let normal_room = room("Lair", TileConstruction::Normal);
        let normal_pieces = build_floor(&instance(&rect(4, 4), None), &normal_room);
        let normal_big: Vec<[f32; 3]> = normal_pieces
            .iter()
            .filter(|p| p.model == "Lair9")
            .map(|p| p.translation)
            .collect();
        assert_eq!(normal_big.len(), 4);

        let workshop = room("Work Shop", TileConstruction::Normal);
        let pieces = build_floor(&instance(&rect(4, 4), None), &workshop);
        let big: Vec<[f32; 3]> = pieces
            .iter()
            .filter(|p| p.model == "Work Shop9")
            .map(|p| p.translation)
            .collect();
        assert_eq!(big.len(), 2);
        // Все пары больших плит — не соседи по стороне.
        for (i, a) in big.iter().enumerate() {
            for b in &big[i + 1..] {
                let manhattan = (a[0] - b[0]).abs() + (a[2] - b[2]).abs();
                assert!(manhattan > 1.0, "big tiles touch: {a:?} {b:?}");
            }
        }
    }
}
