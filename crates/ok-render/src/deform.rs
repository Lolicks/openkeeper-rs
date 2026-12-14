//! Деформация рельефа: порт `toniarts.openkeeper.view.map.TerrainDeformer`
//! (`view/map/TerrainDeformer.java:60-108,228-303,331-344,450-491`).
//!
//! Оригинал изгибает «вырезанные вручную» тайлы и комнаты значениями
//! `wibble`, `lean` и `swell` из строк Terrain.kwd. Поле смещений задано на
//! решётке с точкой в каждом углу тайла, середине ребра и центре (шаг полтайла)
//! и тремя подвижными уровнями высоты: пол, середина и верх стены. Вершина
//! проходит через поле по своей мировой позиции, поэтому соседние куски,
//! встречающиеся в одной точке, после деформации по-прежнему сходятся.
//!
//! * `lean` толкает точки на границе твёрдого/открытого тайла в сторону
//!   твёрдого, чтобы стены наклонялись от коридоров и комнат;
//! * `wibble` — детерминированный шум, сдвинутый в сторону твёрдого, чтобы
//!   бугры никогда не заходили на проходимые тайлы;
//! * `swell` — синусоида по всей карте, поднимающая только верхний уровень
//!   (она применяется и к точкам, пришпиленным дверью, но не колонной).
//!
//! Пины [`DeformPins::doors`] не двигают точки тайла двери: рама двери должна
//! совпадать со своей стеной. Пины [`DeformPins::straight`] (колонны) не
//! двигают точки тайла вообще, включая `swell`: стены должны стыковаться с
//! прямой колонной.
//!
//! В отличие от Java-класса здесь нет изменяемого кеша: [`Deformer`]
//! неизменяем после сборки, а смещения — чистая функция тайлов, пинов и
//! масштаба. Поэтому одну деформацию можно применять к мешам тайлов, стен,
//! комнат и поверхности воды через [`deform_vertices`], не расходясь между
//! ними.
//!
//! Мировая система координат: тайл `(x, y)` занимает `x - 0.5 .. x + 0.5`
//! по X и Z, пол на `y = FLOOR_Y` (1.0), верх стены на `y = 2.0`.

use std::collections::HashSet;

use ok_assets::kwd::terrain::{terrain_flag, Terrain};

/// Высота пола, `WorldUtils.FLOOR_HEIGHT`.
pub const FLOOR_Y: f32 = 1.0;
/// Подвижные уровни решётки: пол, середина, верх стены (уровни 1..=3).
pub const LEVELS: usize = 3;
/// Зерно детерминированного `wibble`, `TerrainDeformer.SEED`.
pub const SEED: u32 = 0x4F4B_3250;

const WIBBLE_STRENGTH: f32 = 0.8;
const LEAN_STRENGTH: f32 = 0.8;
const SWELL_BASE: f32 = 0.15;
const SWELL_AMPLITUDE: f32 = 0.125;

/// Что деформации нужно знать о тайле. Значения в тайлах, `lean_*`
/// индексируются как верх, середина, пол — так же, как в Java-записи.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileShape {
    pub solid: bool,
    pub wibble_h: f32,
    pub wibble_v: f32,
    pub lean_h: [f32; 3],
    pub lean_v: [f32; 3],
}

impl TileShape {
    /// Всё за границей карты: твёрдое, стандартный `wibble` правил игры и
    /// никакого `lean`, чтобы край карты оставался ровным.
    pub const OFF_MAP: Self = Self {
        solid: true,
        wibble_h: 0.1875,
        wibble_v: 0.094,
        lean_h: [0.0; 3],
        lean_v: [0.0; 3],
    };

    pub const fn new(
        solid: bool,
        wibble_h: f32,
        wibble_v: f32,
        lean_h: [f32; 3],
        lean_v: [f32; 3],
    ) -> Self {
        Self {
            solid,
            wibble_h,
            wibble_v,
            lean_h,
            lean_v,
        }
    }

    /// Порт `TileShape.of(Terrain)`: сырой `wibble` — 1/1024 тайла,
    /// `lean` — 1/512 тайла.
    pub fn from_terrain(terrain: &Terrain) -> Self {
        fn scale(raw: [u8; 3]) -> [f32; 3] {
            [
                raw[0] as f32 / 512.0,
                raw[1] as f32 / 512.0,
                raw[2] as f32 / 512.0,
            ]
        }
        Self {
            solid: terrain.has_flag(terrain_flag::SOLID),
            wibble_h: terrain.wibble_h as f32 / 1024.0,
            wibble_v: terrain.wibble_v as f32 / 1024.0,
            lean_h: scale(terrain.lean_h),
            lean_v: scale(terrain.lean_v),
        }
    }
}

/// Тайлы, чьи решёточные точки нельзя двигать.
///
/// Дверь исключает из смещения свои 3 x 3 точки (углы, середины рёбер и
/// центр тайла), но не отменяет `swell`. Колонна исключает свои точки
/// полностью, включая `swell`. Тайлы вне карты игнорируются, как в Java.
#[derive(Debug, Clone, Default)]
pub struct DeformPins {
    pub doors: HashSet<(i32, i32)>,
    pub straight: HashSet<(i32, i32)>,
}

impl DeformPins {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_door(&mut self, x: i32, y: i32) {
        self.doors.insert((x, y));
    }

    pub fn add_straight(&mut self, x: i32, y: i32) {
        self.straight.insert((x, y));
    }
}

/// Минимумы `wibble`/`lean` по тайлам, касающимся решёточной точки.
#[derive(Clone, Copy)]
struct Params {
    wibble_h: f32,
    wibble_v: f32,
    lean_h: [f32; 3],
    lean_v: [f32; 3],
}

impl Params {
    fn empty() -> Self {
        Self {
            wibble_h: f32::MAX,
            wibble_v: f32::MAX,
            lean_h: [f32::MAX; 3],
            lean_v: [f32::MAX; 3],
        }
    }
}

/// Неизменяемое поле на время сборки [`Deformer`].
struct Field<'a> {
    width: usize,
    height: usize,
    points_x: usize,
    shapes: &'a [TileShape],
    door_points: &'a [bool],
    straight_points: &'a [bool],
    scale: f32,
}

impl Field<'_> {
    fn tile(&self, x: i32, y: i32) -> TileShape {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return TileShape::OFF_MAP;
        }
        self.shapes[y as usize * self.width + x as usize]
    }

    /// Наименьшие `wibble` и `lean` касающихся тайлов: открытый тайл решает,
    /// насколько отступит соседняя скала (у скалы их много), а тайл с нулями
    /// пришпиливает свои точки.
    fn touching_minimum(&self, i: i32, j: i32) -> Params {
        let mut params = Params::empty();
        // Угол касаются 4 тайла, середина ребра — 2, центр — 1.
        let first_x = if i % 2 == 0 { i / 2 - 1 } else { (i - 1) / 2 };
        let last_x = i / 2;
        let first_y = if j % 2 == 0 { j / 2 - 1 } else { (j - 1) / 2 };
        let last_y = j / 2;
        for y in first_y..=last_y {
            for x in first_x..=last_x {
                let shape = self.tile(x, y);
                params.wibble_h = params.wibble_h.min(shape.wibble_h);
                params.wibble_v = params.wibble_v.min(shape.wibble_v);
                for k in 0..3 {
                    params.lean_h[k] = params.lean_h[k].min(shape.lean_h[k]);
                    params.lean_v[k] = params.lean_v[k].min(shape.lean_v[k]);
                }
            }
        }
        params
    }

    fn solid(&self, x: i32, y: i32) -> i32 {
        i32::from(self.tile(x, y).solid)
    }

    /// Куда смотрит твёрдая сторона, по X и Z (тайловый Y). На диагоналях
    /// вектор длиннее (sqrt 2): каждая ось двигается на столько же, сколько
    /// соседние рёбра, иначе конец туннеля шириной в тайл раздувается.
    fn solid_direction(&self, i: i32, j: i32) -> [f32; 3] {
        let even_i = i % 2 == 0;
        let even_j = j % 2 == 0;
        if even_i && even_j {
            let a = i / 2;
            let b = j / 2;
            let dx = signum(
                (self.solid(a, b - 1) + self.solid(a, b))
                    - (self.solid(a - 1, b - 1) + self.solid(a - 1, b)),
            );
            let dz = signum(
                (self.solid(a - 1, b) + self.solid(a, b))
                    - (self.solid(a - 1, b - 1) + self.solid(a, b - 1)),
            );
            [dx, 0.0, dz]
        } else if !even_i && even_j {
            // Ребро между тайлами сверху и снизу.
            let a = (i - 1) / 2;
            let b = j / 2;
            [0.0, 0.0, signum(self.solid(a, b) - self.solid(a, b - 1))]
        } else if even_i {
            // Ребро между тайлами слева и справа.
            let a = i / 2;
            let b = (j - 1) / 2;
            [signum(self.solid(a, b) - self.solid(a - 1, b)), 0.0, 0.0]
        } else {
            // Центр — среднее своих рёбер.
            let mut sum = [0.0, 0.0, 0.0];
            for direction in [
                self.solid_direction(i, j - 1),
                self.solid_direction(i, j + 1),
                self.solid_direction(i - 1, j),
                self.solid_direction(i + 1, j),
            ] {
                for k in 0..3 {
                    sum[k] += direction[k];
                }
            }
            [sum[0] * 0.25, sum[1] * 0.25, sum[2] * 0.25]
        }
    }

    /// Толчок точки к твёрдой стороне на уровне высоты. Точка использует
    /// `lean` своих касающихся тайлов.
    fn lean(&self, i: i32, j: i32, level: usize) -> [f32; 3] {
        let even_i = i % 2 == 0;
        let even_j = j % 2 == 0;
        if !even_i && !even_j {
            // Центр — среднее своих рёбер.
            let mut sum = [0.0, 0.0, 0.0];
            for edge in [
                self.lean(i, j - 1, level),
                self.lean(i, j + 1, level),
                self.lean(i - 1, j, level),
                self.lean(i + 1, j, level),
            ] {
                for k in 0..3 {
                    sum[k] += edge[k];
                }
            }
            return [sum[0] * 0.25, sum[1] * 0.25, sum[2] * 0.25];
        }

        let params = self.touching_minimum(i, j);
        let index = 3 - level;
        let lean_h = params.lean_h[index];
        let lean_v = params.lean_v[index];
        let direction = self.solid_direction(i, j);
        let mut result = [
            direction[0] * lean_h,
            if direction[0] != 0.0 || direction[2] != 0.0 {
                lean_v
            } else {
                0.0
            },
            direction[2] * lean_h,
        ];

        // Ребро тоже плавно изгибается между своими углами.
        if even_i != even_j {
            let (di, dj) = if even_i { (0, 1) } else { (1, 0) };
            let first = self.lean(i - di, j - dj, level);
            let second = self.lean(i + di, j + dj, level);
            if even_i {
                result[2] += (first[2] + second[2]) / 2.0;
            } else {
                result[0] += (first[0] + second[0]) / 2.0;
            }
        }
        result
    }

    /// Смещение решёточной точки на уровне 1..=3.
    fn displacement(&self, i: i32, j: i32, level: usize) -> [f32; 3] {
        let params = self.touching_minimum(i, j);
        let wibble_h = params.wibble_h * WIBBLE_STRENGTH * self.scale;
        let wibble_v = params.wibble_v * WIBBLE_STRENGTH * self.scale;
        let index = 3 - level;
        let point_index = j as usize * self.points_x + i as usize;
        let pinned = self.door_points[point_index]
            || (wibble_h == 0.0
                && wibble_v == 0.0
                && params.lean_h[index] == 0.0
                && params.lean_v[index] == 0.0);

        let mut result = [0.0; 3];
        if !pinned {
            let lean = self.lean(i, j, level);
            let direction = self.solid_direction(i, j);
            // Шум центрируется и сдвигается в твёрдую сторону.
            result[0] = lean[0] * LEAN_STRENGTH * self.scale
                + (random(i, j, level, 0) - 0.5) * wibble_h
                + direction[0] * wibble_h / 2.0;
            result[2] = lean[2] * LEAN_STRENGTH * self.scale
                + (random(i, j, level, 1) - 0.5) * wibble_h
                + direction[2] * wibble_h / 2.0;
            result[1] = lean[1] * LEAN_STRENGTH * self.scale - random(i, j, level, 2) * wibble_v;
        }

        if self.straight_points[point_index] {
            // Колонна: ни `lean`, ни `wibble`, ни `swell`.
            result = [0.0; 3];
        } else if level == LEVELS {
            // Верх скалы не плоский: синусоида по всей карте, не зависящая от
            // рельефа. Поэтому она поднимает и точки, пришпиленные дверью.
            result[1] += self.scale * (SWELL_BASE + SWELL_AMPLITUDE * ((i + j) as f32 * 0.5).sin());
        }
        result
    }
}

/// Детерминированное значение в `[0, 1)`, одинаковое для одинакового входа.
fn random(i: i32, j: i32, level: usize, channel: u32) -> f32 {
    let mut h = SEED;
    h = mix(h ^ (i as u32).wrapping_mul(0x85EB_CA6B));
    h = mix(h ^ (j as u32).wrapping_mul(0xC2B2_AE35));
    h = mix(h
        ^ (level as u32)
            .wrapping_mul(0x27D4_EB2F)
            .wrapping_add(channel.wrapping_mul(0x1656_67B1)));
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h
}

fn signum(value: i32) -> f32 {
    if value > 0 {
        1.0
    } else if value < 0 {
        -1.0
    } else {
        0.0
    }
}

/// Готовое поле деформации. Строится один раз на набор тайлов и пинов и
/// дальше только читается; все ответы — чистая функция от конфигурации.
pub struct Deformer {
    points_x: usize,
    points_y: usize,
    /// x, y, z для каждого уровня 1..=3 каждой решёточной точки.
    displacements: Vec<[f32; 3]>,
}

impl Deformer {
    /// Порт конструктора `TerrainDeformer`, масштаб по умолчанию 1.0.
    pub fn new<F>(width: usize, height: usize, tiles: F, pins: &DeformPins) -> Self
    where
        F: Fn(i32, i32) -> TileShape,
    {
        Self::with_scale(width, height, tiles, pins, 1.0)
    }

    /// `scale` — аналог `-Dopenkeeper.deformScale`: 0 даёт плоскую карту.
    pub fn with_scale<F>(
        width: usize,
        height: usize,
        tiles: F,
        pins: &DeformPins,
        scale: f32,
    ) -> Self
    where
        F: Fn(i32, i32) -> TileShape,
    {
        let points_x = 2 * width + 1;
        let points_y = 2 * height + 1;
        let mut shapes = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                shapes.push(tiles(x as i32, y as i32));
            }
        }
        let door_points = pin_grid(width, height, points_x, points_y, &pins.doors);
        let straight_points = pin_grid(width, height, points_x, points_y, &pins.straight);
        let field = Field {
            width,
            height,
            points_x,
            shapes: &shapes,
            door_points: &door_points,
            straight_points: &straight_points,
            scale,
        };

        let mut displacements = vec![[0.0; 3]; points_x * points_y * LEVELS];
        for j in 0..points_y as i32 {
            for i in 0..points_x as i32 {
                for level in 1..=LEVELS {
                    let index = (j as usize * points_x + i as usize) * LEVELS + (level - 1);
                    displacements[index] = field.displacement(i, j, level);
                }
            }
        }

        Self {
            points_x,
            points_y,
            displacements,
        }
    }

    /// Порт `TerrainDeformer.deform`: двигает мировую позицию через поле.
    /// Позиции вне решётки (выше верха стены или за картой) не меняются.
    pub fn deform(&self, p: [f32; 3]) -> [f32; 3] {
        self.deform_impl(p, None)
    }

    /// Порт `TerrainDeformer.deform(Vector3f, Vector3f)`: двигает позицию и
    /// нормаль поверхности. Нормаль переносится обратно-транспонированной
    /// матрицей Якоби поля и снова нормализуется.
    pub fn deform_with_normal(
        &self,
        p: [f32; 3],
        normal: [f32; 3],
    ) -> ([f32; 3], [f32; 3]) {
        let mut jacobian = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let position = self.deform_impl(p, Some(&mut jacobian));
        (position, normal_through_jacobian(jacobian, normal))
    }

    /// Общая часть `deform`: заодно копит якобиан, если он нужен.
    fn deform_impl(&self, p: [f32; 3], mut jacobian: Option<&mut [[f32; 3]; 3]>) -> [f32; 3] {
        if let Some(j) = jacobian.as_deref_mut() {
            *j = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        }
        if self.points_x < 2 || self.points_y < 2 {
            return p;
        }
        let u = 2.0 * (p[0] + 0.5);
        let v = 2.0 * (p[2] + 0.5);
        let w = 2.0 * (p[1] - FLOOR_Y) + 1.0;
        if u < 0.0
            || v < 0.0
            || u > (self.points_x - 1) as f32
            || v > (self.points_y - 1) as f32
            || w < 0.0
            || w >= 4.0
        {
            return p;
        }

        let i0 = (u as usize).min(self.points_x - 2);
        let j0 = (v as usize).min(self.points_y - 2);
        let k0 = (w as usize).min(3);
        let fu = u - i0 as f32;
        let fv = v - j0 as f32;
        let fw = w - k0 as f32;

        let mut displacement = [0.0; 3];
        for b in 0..2 {
            for a in 0..2 {
                let lu = if a == 0 { 1.0 - fu } else { fu };
                let lv = if b == 0 { 1.0 - fv } else { fv };
                let du = if a == 0 { -1.0 } else { 1.0 };
                let dv = if b == 0 { -1.0 } else { 1.0 };
                for c in 0..2 {
                    let level = k0 + c;
                    if !(1..=LEVELS).contains(&level) {
                        continue; // Уровни-якоря не двигаются.
                    }
                    let lw = if c == 0 { 1.0 - fw } else { fw };
                    let dw = if c == 0 { -1.0 } else { 1.0 };
                    let weight = lu * lv * lw;
                    let i = i0 + a;
                    let j = j0 + b;
                    let point = self.displacements[(j * self.points_x + i) * LEVELS + (level - 1)];
                    for k in 0..3 {
                        displacement[k] += weight * point[k];
                    }
                    if let Some(jacobian) = jacobian.as_deref_mut() {
                        // d/dx = 2 d/du, d/dy = 2 d/dw, d/dz = 2 d/dv.
                        let gx = 2.0 * du * lv * lw;
                        let gy = 2.0 * lu * lv * dw;
                        let gz = 2.0 * lu * dv * lw;
                        jacobian[0][0] += gx * point[0];
                        jacobian[0][1] += gy * point[0];
                        jacobian[0][2] += gz * point[0];
                        jacobian[1][0] += gx * point[1];
                        jacobian[1][1] += gy * point[1];
                        jacobian[1][2] += gz * point[1];
                        jacobian[2][0] += gx * point[2];
                        jacobian[2][1] += gy * point[2];
                        jacobian[2][2] += gz * point[2];
                    }
                }
            }
        }

        [
            p[0] + displacement[0],
            p[1] + displacement[1],
            p[2] + displacement[2],
        ]
    }
}

/// `inverse(transpose(jacobian)) * normal` с повторной нормализацией —
/// ровно как `TerrainDeformer.deform(position, normal)`. Вырожденный
/// якобиан оставляет нормаль как есть.
fn normal_through_jacobian(jacobian: [[f32; 3]; 3], normal: [f32; 3]) -> [f32; 3] {
    let inv = invert3(jacobian);
    let [n0, n1, n2] = normal;
    // (J^-1)^T * n: строка i — i-й столбец J^-1.
    let mut result = [
        inv[0][0] * n0 + inv[1][0] * n1 + inv[2][0] * n2,
        inv[0][1] * n0 + inv[1][1] * n1 + inv[2][1] * n2,
        inv[0][2] * n0 + inv[1][2] * n1 + inv[2][2] * n2,
    ];
    let length =
        (result[0] * result[0] + result[1] * result[1] + result[2] * result[2]).sqrt();
    if length > 1e-8 {
        result[0] /= length;
        result[1] /= length;
        result[2] /= length;
        result
    } else {
        normal
    }
}

/// Обратная матрица 3×3 (метод присоединённой матрицы). Вырожденную
/// матрицу возвращает единичной: нормаль тогда не меняется.
fn invert3(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-8 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let inv_det = 1.0 / det;
    [
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * inv_det,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_det,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_det,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * inv_det,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_det,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_det,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * inv_det,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_det,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_det,
        ],
    ]
}

/// Тайлы пинов раскрываются в 3 x 3 решёточных точки каждого тайла.
fn pin_grid(
    width: usize,
    height: usize,
    points_x: usize,
    points_y: usize,
    tiles: &HashSet<(i32, i32)>,
) -> Vec<bool> {
    let mut grid = vec![false; points_x * points_y];
    for &(x, y) in tiles {
        if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
            continue;
        }
        for j in 2 * y..=2 * y + 2 {
            for i in 2 * x..=2 * x + 2 {
                grid[j as usize * points_x + i as usize] = true;
            }
        }
    }
    grid
}

/// Вершина, у которой деформация меняет только позицию. UV, цвет и нормали
/// остаются как были — это чисто визуальный изгиб геометрии.
pub trait DeformVertex {
    fn position(&self) -> [f32; 3];
    fn set_position(&mut self, position: [f32; 3]);
}

impl DeformVertex for [f32; 3] {
    fn position(&self) -> [f32; 3] {
        *self
    }

    fn set_position(&mut self, position: [f32; 3]) {
        *self = position;
    }
}

impl DeformVertex for crate::scene::Vertex {
    fn position(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    fn set_position(&mut self, position: [f32; 3]) {
        self.x = position[0];
        self.y = position[1];
        self.z = position[2];
    }
}

impl DeformVertex for crate::water::SurfaceVertex {
    fn position(&self) -> [f32; 3] {
        self.position
    }

    fn set_position(&mut self, position: [f32; 3]) {
        self.position = position;
    }
}

/// Применить деформацию к вершинам меша (тайлы, стены, полы комнат,
/// поверхность воды) в мировых координатах. Геометрия должна уже стоять на
/// своём месте: поле выбирается по мировой позиции вершины.
pub fn deform_vertices<V: DeformVertex>(deformer: &Deformer, vertices: &mut [V]) {
    for vertex in vertices {
        vertex.set_position(deformer.deform(vertex.position()));
    }
}

/// Порт деформации поверхности воды/лавы (`Water.createMesh`): поле
/// сэмплируется на уровне пола (`WorldUtils.FLOOR_HEIGHT`), меняются только
/// X и Z. Сама поверхность остаётся ровной — `wibble` не делает воду
/// волнистой.
pub fn deform_surface_xz<V: DeformVertex>(deformer: &Deformer, vertices: &mut [V]) {
    for vertex in vertices {
        let position = vertex.position();
        let bank = deformer.deform([position[0], FLOOR_Y, position[2]]);
        vertex.set_position([bank[0], position[1], bank[2]]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f32 = 1e-4;

    fn close(actual: [f32; 3], expected: [f32; 3]) {
        for k in 0..3 {
            assert!(
                (actual[k] - expected[k]).abs() <= TOL,
                "component {k}: {} != {}",
                actual[k],
                expected[k]
            );
        }
    }

    fn constant(shape: TileShape) -> impl Fn(i32, i32) -> TileShape {
        move |_, _| shape
    }

    /// Все тайлы твёрдые, `lean` нулевой: остаются только `wibble` и `swell`.
    fn solid_wibble() -> Deformer {
        let shape = TileShape::new(true, 0.25, 0.125, [0.0; 3], [0.0; 3]);
        Deformer::new(3, 3, constant(shape), &DeformPins::new())
    }

    /// Слева твёрдая скала, справа открытые тайлы, у всех ненулевой `lean`.
    fn lean_boundary(pins: &DeformPins) -> Deformer {
        let solid = TileShape::new(true, 0.0, 0.0, [0.2, 0.3, 0.4], [0.05, 0.06, 0.07]);
        let open = TileShape::new(false, 0.0, 0.0, [0.2, 0.3, 0.4], [0.05, 0.06, 0.07]);
        Deformer::new(3, 3, move |x, _| if x == 0 { solid } else { open }, pins)
    }

    #[test]
    fn wibble_moves_lattice_points_by_expected_offsets() {
        let deformer = solid_wibble();
        // Точные решёточные позиции: пол, середина, верх стены.
        close(
            deformer.deform([1.0, 1.0, 1.0]),
            [1.0446821, 0.91640854, 0.9771529],
        );
        close(
            deformer.deform([1.0, 1.5, 1.0]),
            [1.0047852, 1.4289323, 0.9785221],
        );
        close(
            deformer.deform([1.0, 2.0, 1.0]),
            [1.006054, 2.079956, 1.08499],
        );
        close(
            deformer.deform([1.5, 1.0, 1.0]),
            [1.463894, 0.9853085, 0.9393814],
        );
        // Значение детерминировано между вызовами.
        assert_eq!(
            deformer.deform([1.0, 1.0, 1.0]),
            deformer.deform([1.0, 1.0, 1.0])
        );
    }

    #[test]
    fn lean_pushes_boundary_toward_the_solid_side() {
        let pins = DeformPins::new();
        let deformer = lean_boundary(&pins);
        // Точка на границе x = 0.5: -leanH * 0.8 по X, leanV * 0.8 по Y.
        close(deformer.deform([0.5, 1.0, 0.5]), [0.18, 1.056, 0.5]);
        close(deformer.deform([0.5, 1.5, 0.5]), [0.26, 1.548, 0.5]);
        // Верх стены: тот же lean плюс swell 0.15 + 0.125 * sin((i + j) / 2).
        close(deformer.deform([0.5, 2.0, 0.5]), [0.34, 2.3036622, 0.5]);
        // Центр открытого тайла сглаживает lean своих рёбер.
        close(deformer.deform([1.0, 1.0, 1.0]), [0.84, 1.014, 1.0]);
    }

    #[test]
    fn deformation_interpolates_between_points_and_levels() {
        let deformer = solid_wibble();
        close(
            deformer.deform([1.0, 1.25, 1.0]),
            [1.0247336, 1.1726704, 0.9778375],
        );
        close(
            deformer.deform([1.25, 1.0, 0.75]),
            [1.2514882, 0.9639817, 0.7371044],
        );
        close(
            deformer.deform([0.75, 1.75, 1.25]),
            [0.7455661, 1.7750876, 1.2753241],
        );
    }

    #[test]
    fn door_pin_excludes_wibble_and_lean_but_keeps_swell() {
        let mut pins = DeformPins::new();
        pins.add_door(1, 1);
        let deformer = lean_boundary(&pins);

        // Точки 3 x 3 тайла двери не двигаются на нижних уровнях.
        close(deformer.deform([0.5, 1.0, 0.5]), [0.5, 1.0, 0.5]);
        close(deformer.deform([0.5, 1.5, 0.5]), [0.5, 1.5, 0.5]);
        close(deformer.deform([1.0, 1.0, 1.0]), [1.0, 1.0, 1.0]);
        // Наверху остаётся только общая волна swell.
        close(deformer.deform([0.5, 2.0, 0.5]), [0.5, 2.263662, 0.5]);
    }

    #[test]
    fn straight_pin_excludes_everything_including_swell() {
        let mut pins = DeformPins::new();
        pins.add_straight(1, 1);
        let deformer = lean_boundary(&pins);

        for point in [
            [0.5, 1.0, 0.5],
            [0.5, 1.5, 0.5],
            [0.5, 2.0, 0.5],
            [1.0, 1.0, 1.0],
        ] {
            assert_eq!(deformer.deform(point), point);
        }
    }

    #[test]
    fn pins_only_affect_their_own_3x3_points() {
        let mut pins = DeformPins::new();
        pins.add_door(1, 1);
        let deformer = lean_boundary(&pins);
        // Центр твёрдого тайла (0, 0) не принадлежит двери (1, 1) и двигается.
        close(deformer.deform([0.0, 1.0, 0.0]), [-0.12, 1.014, 0.0]);
    }

    #[test]
    fn vertices_outside_the_lattice_are_left_alone() {
        let deformer = solid_wibble();
        for point in [
            [100.0, 1.0, 100.0],
            [-100.0, 1.0, 1.0],
            [1.0, 2.5, 1.0], // Выше верха стены: w >= 4.
            [1.0, 0.5, 1.0], // Уровень-якорь ниже пола.
        ] {
            assert_eq!(deformer.deform(point), point);
        }
    }

    #[test]
    fn zero_scale_is_a_flat_map() {
        let shape = TileShape::new(true, 0.25, 0.125, [0.2, 0.3, 0.4], [0.05, 0.06, 0.07]);
        let deformer = Deformer::with_scale(3, 3, constant(shape), &DeformPins::new(), 0.0);
        assert_eq!(deformer.deform([1.0, 1.0, 1.0]), [1.0, 1.0, 1.0]);
        assert_eq!(deformer.deform([1.0, 2.0, 1.0]), [1.0, 2.0, 1.0]);
    }

    #[test]
    fn deform_vertices_applies_to_tile_wall_and_water_meshes() {
        let deformer = solid_wibble();
        let expected_floor = [1.0446821, 0.91640854, 0.9771529];
        let expected_edge = [1.463894, 0.9853085, 0.9393814];

        let mut positions = [[1.0, 1.0, 1.0], [1.5, 1.0, 1.0]];
        deform_vertices(&deformer, &mut positions);
        close(positions[0], expected_floor);
        close(positions[1], expected_edge);

        // Меш тайла/стены сцены.
        let mut scene = [
            crate::scene::Vertex {
                x: 1.0,
                y: 1.0,
                z: 1.0,
                color: 0xff00_0000,
                u: 0.25,
                v: 0.75,
            },
            crate::scene::Vertex {
                x: 1.5,
                y: 1.0,
                z: 1.0,
                color: 0xff00_0000,
                u: 0.0,
                v: 0.0,
            },
        ];
        deform_vertices(&deformer, &mut scene);
        close([scene[0].x, scene[0].y, scene[0].z], expected_floor);
        close([scene[1].x, scene[1].y, scene[1].z], expected_edge);
        assert_eq!((scene[0].u, scene[0].v), (0.25, 0.75));

        // Поверхность воды.
        let mut water = [crate::water::SurfaceVertex {
            position: [1.5, 1.0, 1.0],
            uv: [0.25, 0.75],
        }];
        deform_vertices(&deformer, &mut water);
        close(water[0].position, expected_edge);
        assert_eq!(water[0].uv, [0.25, 0.75]);
    }

    #[test]
    fn tile_shape_from_terrain_uses_original_scales() {
        let terrain = Terrain {
            flags: terrain_flag::SOLID,
            wibble_h: 128,
            wibble_v: 64,
            lean_h: [128, 64, 0],
            lean_v: [0, 32, 128],
            ..Terrain::default()
        };
        let shape = TileShape::from_terrain(&terrain);
        assert!(shape.solid);
        assert_eq!(shape.wibble_h, 0.125);
        assert_eq!(shape.wibble_v, 0.0625);
        assert_eq!(shape.lean_h, [0.25, 0.125, 0.0]);
        assert_eq!(shape.lean_v, [0.0, 0.0625, 0.25]);
    }

    #[test]
    fn off_map_shape_is_solid_with_default_wibble_and_no_lean() {
        // `solid` у OFF_MAP задан константой формы: фиксируем значение,
        // а не ловим регрессию.
        let solid: bool = TileShape::OFF_MAP.solid;
        assert!(solid, "край карты считается твёрдым");
        assert_eq!(TileShape::OFF_MAP.wibble_h, 0.1875);
        assert_eq!(TileShape::OFF_MAP.wibble_v, 0.094);
        assert_eq!(TileShape::OFF_MAP.lean_h, [0.0; 3]);
        assert_eq!(TileShape::OFF_MAP.lean_v, [0.0; 3]);
    }

    #[test]
    fn water_surface_keeps_its_level_and_samples_the_floor() {
        // `Water.createMesh`: поле сэмплируется на FLOOR_Y, меняются только
        // X/Z; высота поверхности (WATER_LEVEL = 0.93) остаётся прежней.
        let deformer = solid_wibble();
        let surface_y = 0.93;
        let mut vertices = [[1.0, surface_y, 1.0], [1.5, surface_y, 1.0]];
        deform_surface_xz(&deformer, &mut vertices);

        let bank = deformer.deform([1.0, FLOOR_Y, 1.0]);
        close(vertices[0], [bank[0], surface_y, bank[2]]);
        let edge = deformer.deform([1.5, FLOOR_Y, 1.0]);
        close(vertices[1], [edge[0], surface_y, edge[2]]);
        // Высота не изменилась даже там, где поле двигает Y.
        assert_ne!(bank[1], FLOOR_Y);
    }

    #[test]
    fn normal_follows_the_jacobian_and_stays_normalized() {
        // Плоская карта (scale 0) не меняет ни позицию, ни нормаль.
        let flat = Deformer::with_scale(3, 3, constant(TileShape::OFF_MAP), &DeformPins::new(), 0.0);
        let (position, normal) = flat.deform_with_normal([1.0, 2.0, 1.0], [0.0, -1.0, 0.0]);
        assert_eq!(position, [1.0, 2.0, 1.0]);
        assert_eq!(normal, [0.0, -1.0, 0.0]);

        // На деформированной карте нормаль остаётся единичной длины.
        let deformer = solid_wibble();
        let (_, normal) = deformer.deform_with_normal([1.0, 2.0, 1.0], [0.0, -1.0, 0.0]);
        let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        assert!((length - 1.0).abs() < 1e-4, "{normal:?} len={length}");
        assert!(normal[1].abs() > 1e-8);
    }
}
