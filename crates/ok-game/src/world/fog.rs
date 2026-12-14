//! Туман войны: состояние знания тайлов одного наблюдателя, алгоритмы
//! раскрытия/восприятия и порт `FogOfWarController`.
//!
//! Порт `toniarts.openkeeper.game.fogofwar` (`FogState`, `FogOfWarRules`,
//! `LineOfSightTable`, `FogOfWarController`). Это клиентское, per-viewer
//! состояние: оно не входит в детерминированную симуляцию, поэтому хранится
//! отдельно от `TileState` и не меняет серверные данные тайла.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeSet;

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

use crate::navigation::Point;

/// Порт `MapViewController.CLAIM_SCAN_TERRAIN_ID`: террейн-заглушка для
/// воспринятого, но ещё не исследованного тайла, который чем-то занят
/// (владение или комната).
pub const CLAIM_SCAN_TERRAIN_ID: u8 = 38;

/// Порт `FogOfWarRules.clampVisionRadius`: радиус зрения существа
/// (`distanceCanSee`) округляется до целых тайлов и зажимается в 2..7.
pub fn clamp_vision_radius(distance_can_see: f32) -> i32 {
    if !distance_can_see.is_finite() {
        return 2;
    }
    // Java `Math.round(float)`: половина — вверх (бесконечность).
    let radius = (f64::from(distance_can_see) + 0.5).floor() as i32;
    radius.clamp(2, 7)
}

/// Порт `SightOfEvilReveal`: временное окно заклинания Sight of Evil.
/// Диск растёт от нуля до полного радиуса, держится и сжимается обратно;
/// ничего не исследуется навсегда.
#[derive(Debug, Clone, Copy)]
struct SightReveal {
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
    duration_ticks: i32,
    elapsed: f64,
}

/// `SightOfEvilReveal.MAX_RADIUS` в тайлах.
const SIGHT_MAX_RADIUS: i32 = 7;
/// `SightOfEvilReveal.DISC_RADIUS`: полный радиус диска в 1/256 тайла.
const SIGHT_DISC_RADIUS: f64 = 5.0 * 256.0;
/// `SightOfEvilReveal.FADE`: затухание края диска в 1/256 тайла.
const SIGHT_FADE: f64 = 2.0;
/// `SightOfEvilReveal.FULL_SIZE_TICKS`: такты на полном размере.
const SIGHT_FULL_TICKS: i32 = 16;

impl SightReveal {
    fn new(centre: Point, radius: i32, duration_ticks: i32, width: u16, height: u16) -> Self {
        let r = radius.min(SIGHT_MAX_RADIUS);
        let clamp_x = |value: i32| value.clamp(0, i32::from(width));
        let clamp_y = |value: i32| value.clamp(0, i32::from(height));
        Self {
            min_x: clamp_x(i32::from(centre.0) - r),
            min_y: clamp_y(i32::from(centre.1) - r),
            max_x: clamp_x(i32::from(centre.0) + r),
            max_y: clamp_y(i32::from(centre.1) + r),
            duration_ticks,
            elapsed: 0.0,
        }
    }

    fn is_over(&self) -> bool {
        self.elapsed >= f64::from(self.duration_ticks)
    }

    fn disc_radius(&self) -> f64 {
        let grow_ticks = (self.duration_ticks - SIGHT_FULL_TICKS) / 2;
        if grow_ticks <= 0 {
            return SIGHT_DISC_RADIUS;
        }
        let mut ticks = self.elapsed;
        if ticks > f64::from(self.duration_ticks / 2) {
            ticks = f64::from(self.duration_ticks) - ticks;
        }
        ticks = ticks.min(f64::from(grow_ticks));
        ticks * SIGHT_DISC_RADIUS / f64::from(grow_ticks)
    }

    fn is_revealed(&self, x: i32, y: i32) -> bool {
        if x < self.min_x || x >= self.max_x || y < self.min_y || y >= self.max_y
            || self.elapsed < 0.0 || self.is_over()
        {
            return false;
        }
        let disc_radius = self.disc_radius();
        if disc_radius <= 0.0 {
            return false;
        }
        let dx = x - (self.min_x + self.max_x) / 2;
        let dy = y - (self.min_y + self.max_y) / 2;
        let distance = ((dx * dx + dy * dy) as f64).sqrt().floor() * 256.0;
        distance < disc_radius - SIGHT_FADE
    }
}

/// Порт `FogState`: что наблюдатель уже исследовал (навсегда) и что
/// воспринял (только для `REVEAL_THROUGH_FOG_OF_WAR`).
#[derive(Debug, Clone)]
pub struct FogState {
    viewer_id: u8,
    width: u16,
    height: u16,
    fog_enabled: bool,
    explored: Vec<bool>,
    perceived: Vec<bool>,
    sight: Option<SightReveal>,
    sight_tiles: Vec<bool>,
    dirty_tiles: BTreeSet<Point>,
}

impl FogState {
    pub fn new(viewer_id: u8, width: u16, height: u16) -> Self {
        let size = usize::from(width) * usize::from(height);
        Self {
            viewer_id,
            width,
            height,
            fog_enabled: true,
            explored: vec![false; size],
            perceived: vec![false; size],
            sight: None,
            sight_tiles: vec![false; size],
            dirty_tiles: BTreeSet::new(),
        }
    }

    pub fn viewer_id(&self) -> u8 {
        self.viewer_id
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= i32::from(self.width) || y >= i32::from(self.height) {
            return None;
        }
        Some(y as usize * usize::from(self.width) + x as usize)
    }

    pub fn is_explored(&self, x: i32, y: i32) -> bool {
        self.index(x, y)
            .is_some_and(|index| self.explored[index])
    }

    pub fn is_perceived(&self, x: i32, y: i32) -> bool {
        self.index(x, y)
            .is_some_and(|index| self.perceived[index])
    }

    /// `true`, если вызов реально переключил бит (и пометил тайл dirty).
    pub fn set_explored(&mut self, x: i32, y: i32, value: bool) -> bool {
        let Some(index) = self.index(x, y) else {
            return false;
        };
        if self.explored[index] == value {
            return false;
        }
        self.explored[index] = value;
        self.dirty_tiles.insert((x as u16, y as u16));
        true
    }

    /// `true`, если вызов реально переключил бит (и пометил тайл dirty).
    pub fn set_perceived(&mut self, x: i32, y: i32, value: bool) -> bool {
        let Some(index) = self.index(x, y) else {
            return false;
        };
        if self.perceived[index] == value {
            return false;
        }
        self.perceived[index] = value;
        self.dirty_tiles.insert((x as u16, y as u16));
        true
    }

    pub fn is_fog_enabled(&self) -> bool {
        self.fog_enabled
    }

    pub fn set_fog_enabled(&mut self, fog_enabled: bool) {
        self.fog_enabled = fog_enabled;
    }

    pub fn clear_all(&mut self) {
        mark_all_set_bits_dirty(&self.explored, self.width, &mut self.dirty_tiles);
        mark_all_set_bits_dirty(&self.perceived, self.width, &mut self.dirty_tiles);
        mark_all_set_bits_dirty(&self.sight_tiles, self.width, &mut self.dirty_tiles);
        self.explored.fill(false);
        self.perceived.fill(false);
        self.sight_tiles.fill(false);
        self.sight = None;
    }

    /// `FogOfWarController.startSightOfEvil`: начать временное раскрытие.
    pub fn start_sight_of_evil(&mut self, centre: Point, radius: i32, duration_ticks: i32) {
        self.clear_sight_tiles();
        self.sight = Some(SightReveal::new(
            centre,
            radius,
            duration_ticks,
            self.width,
            self.height,
        ));
    }

    fn clear_sight_tiles(&mut self) {
        let width = usize::from(self.width);
        for (index, revealed) in self.sight_tiles.iter_mut().enumerate() {
            if *revealed {
                *revealed = false;
                self.dirty_tiles
                    .insert(((index % width) as u16, (index / width) as u16));
            }
        }
    }

    /// `FogOfWarController.updateSightOfEvil`: продвинуть окно и отметить
    /// изменившиеся тайлы dirty.
    pub fn tick_sight(&mut self, elapsed_delta_ticks: f64) {
        let Some(mut sight) = self.sight else { return };
        sight.elapsed += elapsed_delta_ticks;
        if sight.is_over() {
            self.sight = None;
            self.clear_sight_tiles();
            return;
        }
        self.sight = Some(sight);
        for y in sight.min_y..sight.max_y {
            for x in sight.min_x..sight.max_x {
                let Some(index) = self.index(x, y) else { continue };
                let now = sight.is_revealed(x, y);
                if self.sight_tiles[index] != now {
                    self.sight_tiles[index] = now;
                    self.dirty_tiles.insert((x as u16, y as u16));
                }
            }
        }
    }

    pub fn is_sight_revealed(&self, x: i32, y: i32) -> bool {
        self.index(x, y)
            .is_some_and(|index| self.sight_tiles[index])
    }

    pub fn reveal_all(&mut self) {
        let width = usize::from(self.width);
        for (index, explored) in self.explored.iter_mut().enumerate() {
            if !*explored {
                self.dirty_tiles
                    .insert(((index % width) as u16, (index / width) as u16));
                *explored = true;
            }
        }
    }

    /// Тайлы, изменившиеся с прошлого `drain_dirty_tiles`, без очистки.
    pub fn peek_dirty_tiles(&self) -> &BTreeSet<Point> {
        &self.dirty_tiles
    }

    /// Изменившиеся тайлы; очищает очередь.
    pub fn drain_dirty_tiles(&mut self) -> Vec<Point> {
        std::mem::take(&mut self.dirty_tiles).into_iter().collect()
    }
}

fn mark_all_set_bits_dirty(bits: &[bool], width: u16, dirty: &mut BTreeSet<Point>) {
    let width = usize::from(width);
    for (index, set) in bits.iter().enumerate() {
        if *set {
            dirty.insert(((index % width) as u16, (index / width) as u16));
        }
    }
}

/// Один offset кольцевого line-of-sight: угловой интервал задан в 1/256
/// полного оборота, включительно с обеих сторон (может переходить через 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineOfSightOffset {
    pub dx: i32,
    pub dy: i32,
    pub angle_start: u8,
    pub angle_end: u8,
}

/// Порт `LineOfSightTable`: предвычисленные offset'ы кольцевого каста,
/// отсортированные по удалённости (дальние углы — по углу).
#[derive(Debug, Clone)]
pub struct LineOfSightTable {
    offsets: Vec<LineOfSightOffset>,
    max_radius: i32,
}

impl LineOfSightTable {
    pub fn generate(max_radius: i32) -> Self {
        let mut offsets = Vec::new();
        let limit_sq = i64::from(max_radius) * i64::from(max_radius) + i64::from(max_radius);
        let reach = max_radius + 1;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let dist_sq = i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy);
                if dist_sq > limit_sq {
                    continue;
                }
                offsets.push(build_offset(dx, dy));
            }
        }
        offsets.sort_by(|a, b| {
            let da = i64::from(a.dx) * i64::from(a.dx) + i64::from(a.dy) * i64::from(a.dy);
            let db = i64::from(b.dx) * i64::from(b.dx) + i64::from(b.dy) * i64::from(b.dy);
            da.cmp(&db).then_with(|| {
                center_angle_turns(a.dx, a.dy).total_cmp(&center_angle_turns(b.dx, b.dy))
            })
        });
        Self { offsets, max_radius }
    }

    pub fn offsets(&self) -> &[LineOfSightOffset] {
        &self.offsets
    }

    pub fn max_radius(&self) -> i32 {
        self.max_radius
    }
}

fn center_angle_turns(dx: i32, dy: i32) -> f64 {
    normalize_turns((dy as f64).atan2(dx as f64) / (2.0 * std::f64::consts::PI))
}

fn normalize_turns(turns: f64) -> f64 {
    let t = turns % 1.0;
    if t < 0.0 {
        t + 1.0
    } else {
        t
    }
}

fn normalize_angle_delta(delta: f64) -> f64 {
    let mut d = delta % (2.0 * std::f64::consts::PI);
    if d > std::f64::consts::PI {
        d -= 2.0 * std::f64::consts::PI;
    } else if d < -std::f64::consts::PI {
        d += 2.0 * std::f64::consts::PI;
    }
    d
}

/// Угловой интервал, который квадрат тайла `(dx, dy)` занимает с начала
/// координат: максимальный разброс углов четырёх углов вокруг центра.
fn build_offset(dx: i32, dy: i32) -> LineOfSightOffset {
    let center_angle = (dy as f64).atan2(dx as f64);
    let mut min_delta = 0.0f64;
    let mut max_delta = 0.0f64;
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            let corner_angle = (dy as f64 + sy * 0.5).atan2(dx as f64 + sx * 0.5);
            let delta = normalize_angle_delta(corner_angle - center_angle);
            min_delta = min_delta.min(delta);
            max_delta = max_delta.max(delta);
        }
    }
    let start_turns = normalize_turns((center_angle + min_delta) / (2.0 * std::f64::consts::PI));
    let end_turns = normalize_turns((center_angle + max_delta) / (2.0 * std::f64::consts::PI));
    LineOfSightOffset {
        dx,
        dy,
        angle_start: ((start_turns * 256.0).floor() as i32 & 255) as u8,
        angle_end: ((end_turns * 256.0).ceil() as i32 & 255) as u8,
    }
}

/// Порт `FogOfWarRules` — чистые мутации и алгоритмы тумана.
pub struct FogOfWarRules;

impl FogOfWarRules {
    pub fn explore(state: &mut FogState, x: i32, y: i32) -> bool {
        state.set_explored(x, y, true)
    }

    pub fn unexplore(state: &mut FogState, x: i32, y: i32) -> bool {
        state.set_explored(x, y, false)
    }

    pub fn perceive(state: &mut FogState, x: i32, y: i32) -> bool {
        state.set_perceived(x, y, true)
    }

    pub fn explore_rect(state: &mut FogState, start: Point, end: Point) {
        for_each_in_rect(start, end, |x, y| {
            Self::explore(state, x, y);
        });
    }

    pub fn unexplore_rect(state: &mut FogState, start: Point, end: Point) {
        for_each_in_rect(start, end, |x, y| {
            Self::unexplore(state, x, y);
        });
    }

    /// Кольцевой каст зрения: центр всегда исследован; стена исследуется
    /// сама (видно её грань), но закрывает углы за собой.
    pub fn explore_vision_ring(
        state: &mut FogState,
        mut blocks_sight: impl FnMut(Point) -> bool,
        los_table: &LineOfSightTable,
        cx: i32,
        cy: i32,
        radius: i32,
    ) {
        Self::explore(state, cx, cy);

        let mut open_angle = [true; 256];
        let radius_sq = i64::from(radius) * i64::from(radius);
        for offset in los_table.offsets() {
            let dist_sq =
                i64::from(offset.dx) * i64::from(offset.dx)
                    + i64::from(offset.dy) * i64::from(offset.dy);
            if dist_sq > radius_sq {
                continue;
            }
            if !any_open(&open_angle, offset.angle_start, offset.angle_end) {
                continue;
            }

            let x = cx + offset.dx;
            let y = cy + offset.dy;
            Self::explore(state, x, y);

            if blocks_sight((x as u16, y as u16)) {
                close_range(&mut open_angle, offset.angle_start, offset.angle_end);
            }
        }
    }

    /// Воспринимает тайлы, чей центр строго ближе `range` тайлов
    /// (евклидово расстояние, без line of sight).
    pub fn perceive_disc(state: &mut FogState, cx: i32, cy: i32, range: f32) {
        if !range.is_finite() || range <= 0.0 {
            return;
        }
        let r = range.ceil() as i32;
        let range_sq = f64::from(range) * f64::from(range);
        for dx in -r..=r {
            for dy in -r..=r {
                let dist_sq = f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy);
                if dist_sq < range_sq {
                    Self::perceive(state, cx + dx, cy + dy);
                }
            }
        }
    }

    /// Правило видимости рендера (`FogOfWarRules.isVisible`):
    /// исследованное видно всегда, воспринятое — только если террейн
    /// `REVEAL_THROUGH_FOG_OF_WAR`. Sight of Evil в Java проверяется в
    /// `FogOfWarController.isVisible` до этого правила, а не внутри него.
    pub fn is_visible(state: &FogState, x: i32, y: i32, reveal_through_fog: bool) -> bool {
        if state.is_explored(x, y) {
            return true;
        }
        reveal_through_fog && state.is_perceived(x, y)
    }
}

fn for_each_in_rect(start: Point, end: Point, mut visitor: impl FnMut(i32, i32)) {
    let min_x = i32::from(start.0.min(end.0));
    let max_x = i32::from(start.0.max(end.0));
    let min_y = i32::from(start.1.min(end.1));
    let max_y = i32::from(start.1.max(end.1));
    for x in min_x..=max_x {
        for y in min_y..=max_y {
            visitor(x, y);
        }
    }
}

fn any_open(open_angle: &[bool; 256], start: u8, end: u8) -> bool {
    let (start, end) = (usize::from(start), usize::from(end));
    if start <= end {
        open_angle[start..=end].iter().any(|open| *open)
    } else {
        open_angle[start..].iter().any(|open| *open)
            || open_angle[..=end].iter().any(|open| *open)
    }
}

fn close_range(open_angle: &mut [bool; 256], start: u8, end: u8) {
    let (start, end) = (usize::from(start), usize::from(end));
    if start <= end {
        open_angle[start..=end].fill(false);
    } else {
        open_angle[start..].fill(false);
        open_angle[..=end].fill(false);
    }
}

/// Наблюдатель (своё существо) в кадре обновления тумана.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogObserver {
    pub point: Point,
    /// `Creature.Attributes.distanceCanSee` (сырое значение, клампится здесь).
    pub vision_radius: f32,
    /// `Creature.Attributes.perceptionRange`.
    pub perception_range: f32,
}

/// Порт `FogOfWarController` в объёме данных: состояние наблюдателя,
/// постоянные раскрытия и временные script-reveal'ы.
#[derive(Debug, Clone)]
pub struct FogOfWar {
    viewer_id: u8,
    state: FogState,
    los_table: LineOfSightTable,
    script_revealed: BTreeSet<Point>,
    placeholder_terrain_id: Option<u8>,
    claim_scan_terrain_id: Option<u8>,
}

impl FogOfWar {
    pub fn new(viewer_id: u8, width: u16, height: u16, kwd: &KwdFile) -> Self {
        Self {
            viewer_id,
            state: FogState::new(viewer_id, width, height),
            los_table: LineOfSightTable::generate(7),
            script_revealed: BTreeSet::new(),
            placeholder_terrain_id: unexplored_placeholder_terrain_id(kwd),
            claim_scan_terrain_id: claim_scan_terrain_id(kwd),
        }
    }

    pub fn viewer_id(&self) -> u8 {
        self.viewer_id
    }

    pub fn width(&self) -> u16 {
        self.state.width()
    }

    pub fn height(&self) -> u16 {
        self.state.height()
    }

    pub fn state(&self) -> &FogState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut FogState {
        &mut self.state
    }

    /// Террейн-заглушка «простой камень» для неисследованного тайла.
    pub fn placeholder_terrain_id(&self) -> Option<u8> {
        self.placeholder_terrain_id
    }

    /// Террейн `Claim Scan` (id 38), если он есть в каталоге.
    pub fn claim_scan_terrain_id(&self) -> Option<u8> {
        self.claim_scan_terrain_id
    }

    pub fn explore(&mut self, x: i32, y: i32) -> bool {
        FogOfWarRules::explore(&mut self.state, x, y)
    }

    pub fn unexplore(&mut self, x: i32, y: i32) -> bool {
        FogOfWarRules::unexplore(&mut self.state, x, y)
    }

    pub fn perceive(&mut self, x: i32, y: i32) -> bool {
        FogOfWarRules::perceive(&mut self.state, x, y)
    }

    pub fn explore_rect(&mut self, start: Point, end: Point) {
        FogOfWarRules::explore_rect(&mut self.state, start, end);
    }

    pub fn clear(&mut self) {
        self.state.clear_all();
        self.script_revealed.clear();
    }

    pub fn reveal_all(&mut self) {
        self.state.reveal_all();
    }

    pub fn set_fog_enabled(&mut self, enabled: bool) {
        self.state.set_fog_enabled(enabled);
    }

    pub fn is_fog_enabled(&self) -> bool {
        self.state.is_fog_enabled()
    }

    /// `REMOVE_FOW`: раскрыть всё и перестать скрывать.
    pub fn disable(&mut self) {
        self.state.reveal_all();
        self.state.set_fog_enabled(false);
    }

    pub fn is_visible(&self, point: Point, reveal_through_fog: bool) -> bool {
        if self.script_revealed.contains(&point) {
            return true;
        }
        if self.state.is_sight_revealed(i32::from(point.0), i32::from(point.1)) {
            return true;
        }
        FogOfWarRules::is_visible(
            &self.state,
            i32::from(point.0),
            i32::from(point.1),
            reveal_through_fog,
        )
    }

    pub fn is_explored(&self, point: Point) -> bool {
        self.script_revealed.contains(&point)
            || self.state.is_explored(i32::from(point.0), i32::from(point.1))
    }

    pub fn is_perceived(&self, point: Point) -> bool {
        self.state.is_perceived(i32::from(point.0), i32::from(point.1))
    }

    /// `startSightOfEvil` для этого наблюдателя (остальные не видят).
    pub fn start_sight_of_evil(&mut self, centre: Point, radius: i32, duration_ticks: i32) {
        self.state.start_sight_of_evil(centre, radius, duration_ticks);
    }

    /// Продвинуть окно Sight of Evil на `elapsed_ticks` игровых тактов.
    pub fn tick_sight(&mut self, elapsed_ticks: f64) {
        self.state.tick_sight(elapsed_ticks);
    }

    /// Скриптовое раскрытие/сокрытие тайлов действия. Возвращает тайлы,
    /// у которых изменилось состояние.
    pub fn reveal_script_tiles(&mut self, points: &[Point], reveal: bool) -> Vec<Point> {
        let mut changed = Vec::new();
        for &point in points {
            let now_changed = if reveal {
                self.script_revealed.insert(point)
            } else {
                self.script_revealed.remove(&point)
            };
            if now_changed {
                changed.push(point);
            }
        }
        changed
    }

    /// Обновление из существ-наблюдателей: радиус зрения берётся из данных
    /// (`distanceCanSee`), восприятие — из `perceptionRange`.
    pub fn update_observers(
        &mut self,
        observers: &[FogObserver],
        mut blocks_sight: impl FnMut(Point) -> bool,
    ) {
        for observer in observers {
            let radius = clamp_vision_radius(observer.vision_radius);
            FogOfWarRules::explore_vision_ring(
                &mut self.state,
                &mut blocks_sight,
                &self.los_table,
                i32::from(observer.point.0),
                i32::from(observer.point.1),
                radius,
            );
            FogOfWarRules::perceive_disc(
                &mut self.state,
                i32::from(observer.point.0),
                i32::from(observer.point.1),
                observer.perception_range,
            );
        }
    }

    pub fn drain_dirty_tiles(&mut self) -> Vec<Point> {
        self.state.drain_dirty_tiles()
    }

    pub fn peek_dirty_tiles(&self) -> &BTreeSet<Point> {
        self.state.peek_dirty_tiles()
    }
}

/// Порт `MapViewController.findUnexploredPlaceholderTerrain`: первый
/// «простой камень» из каталога — SOLID, не OWNABLE/IMPENETRABLE/ROOM,
/// не вода/лава, без auto-tiling и золота; имя `rock` предпочтительнее.
pub fn unexplored_placeholder_terrain_id(kwd: &KwdFile) -> Option<u8> {
    let terrains = kwd.terrain_tiles.as_ref()?;
    let excluded = terrain_flag::OWNABLE
        | terrain_flag::IMPENETRABLE
        | terrain_flag::ROOM
        | terrain_flag::WATER
        | terrain_flag::LAVA
        | terrain_flag::CONSTRUCTION_TYPE_QUAD
        | terrain_flag::CONSTRUCTION_TYPE_WATER;
    let mut fallback = None;
    for (&id, candidate) in terrains {
        if !candidate.has_flag(terrain_flag::SOLID)
            || candidate.flags & excluded != 0
            || candidate.gold_value > 0
        {
            continue;
        }
        if fallback.is_none() {
            fallback = Some(id);
        }
        if candidate.name.eq_ignore_ascii_case("rock") {
            return Some(id);
        }
    }
    fallback
}

/// `KwdFile.getTerrain(CLAIM_SCAN_TERRAIN_ID)`, если каталог его содержит.
pub fn claim_scan_terrain_id(kwd: &KwdFile) -> Option<u8> {
    kwd.terrain_tiles
        .as_ref()
        .is_some_and(|terrains| terrains.contains_key(&CLAIM_SCAN_TERRAIN_ID))
        .then_some(CLAIM_SCAN_TERRAIN_ID)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::terrain::Terrain;

    use super::*;

    fn test_kwd(terrains: impl IntoIterator<Item = (u8, Terrain)>) -> KwdFile {
        KwdFile {
            terrain_tiles: Some(terrains.into_iter().collect::<BTreeMap<_, _>>()),
            ..KwdFile::default()
        }
    }

    #[test]
    fn fog_state_tracks_bits_bounds_and_dirty_tiles() {
        let mut state = FogState::new(3, 4, 3);
        assert!(!state.is_explored(-1, 0));
        assert!(!state.is_explored(4, 0));
        assert!(!state.set_explored(4, 0, true));

        assert!(state.set_explored(1, 2, true));
        assert!(state.is_explored(1, 2));
        assert!(!state.set_explored(1, 2, true));
        assert_eq!(state.drain_dirty_tiles(), vec![(1, 2)]);
        assert!(state.drain_dirty_tiles().is_empty());

        assert!(state.set_perceived(1, 2, true));
        assert!(state.is_perceived(1, 2));
        assert_eq!(state.drain_dirty_tiles(), vec![(1, 2)]);

        state.reveal_all();
        for x in 0..4 {
            for y in 0..3 {
                assert!(state.is_explored(x, y), "({x},{y})");
            }
        }

        state.clear_all();
        assert!(!state.is_explored(1, 2));
        assert!(!state.is_perceived(1, 2));
    }

    #[test]
    fn vision_radius_clamps_like_java() {
        assert_eq!(clamp_vision_radius(f32::NAN), 2);
        assert_eq!(clamp_vision_radius(-5.0), 2);
        assert_eq!(clamp_vision_radius(0.4), 2);
        assert_eq!(clamp_vision_radius(1.5), 2);
        assert_eq!(clamp_vision_radius(2.5), 3);
        assert_eq!(clamp_vision_radius(6.5), 7);
        assert_eq!(clamp_vision_radius(99.0), 7);
    }

    #[test]
    fn line_of_sight_table_is_sorted_and_bounded() {
        let table = LineOfSightTable::generate(7);
        assert_eq!(table.max_radius(), 7);
        assert!(!table.offsets().is_empty());
        let mut previous = 0;
        for offset in table.offsets() {
            let dist = offset.dx * offset.dx + offset.dy * offset.dy;
            assert!(dist >= previous, "offsets must be sorted by distance");
            previous = dist;
            assert!(dist <= 7 * 7 + 7);
        }
    }

    #[test]
    fn vision_ring_reveals_center_and_wall_but_not_behind_it() {
        let mut state = FogState::new(1, 9, 5);
        let table = LineOfSightTable::generate(7);
        FogOfWarRules::explore_vision_ring(
            &mut state,
            |(x, y)| (x, y) == (5, 2),
            &table,
            4,
            2,
            3,
        );

        assert!(state.is_explored(4, 2), "centre");
        assert!(state.is_explored(5, 2), "the wall itself is seen");
        assert!(!state.is_explored(6, 2), "the wall occludes the tile behind");
        assert!(state.is_explored(3, 2), "open side");
    }

    #[test]
    fn perception_disc_is_strictly_within_range_and_ignores_line_of_sight() {
        let mut state = FogState::new(1, 7, 7);
        FogOfWarRules::perceive_disc(&mut state, 3, 3, 2.0);

        assert!(state.is_perceived(4, 4), "distance sqrt(2) < 2");
        assert!(!state.is_perceived(5, 3), "distance 2 is not strictly within 2");
        assert!(!state.is_explored(4, 4), "perception is not exploration");
    }

    #[test]
    fn visibility_rule_honours_explored_and_reveal_through_fog() {
        let mut state = FogState::new(1, 4, 4);
        FogOfWarRules::explore(&mut state, 0, 0);
        FogOfWarRules::perceive(&mut state, 1, 0);

        assert!(FogOfWarRules::is_visible(&state, 0, 0, false));
        assert!(!FogOfWarRules::is_visible(&state, 1, 0, false));
        assert!(FogOfWarRules::is_visible(&state, 1, 0, true));
        assert!(!FogOfWarRules::is_visible(&state, 2, 2, true));
    }

    #[test]
    fn placeholder_terrain_prefers_a_rock_solid_without_special_flags() {
        let kwd = test_kwd([
            (
                1,
                Terrain {
                    name: String::new(),
                    flags: terrain_flag::SOLID,
                    ..Terrain::default()
                },
            ),
            (
                2,
                Terrain {
                    name: "Rock".to_string(),
                    flags: terrain_flag::SOLID,
                    ..Terrain::default()
                },
            ),
            (
                3,
                Terrain {
                    name: "Owned".to_string(),
                    flags: terrain_flag::SOLID | terrain_flag::OWNABLE,
                    ..Terrain::default()
                },
            ),
        ]);
        assert_eq!(unexplored_placeholder_terrain_id(&kwd), Some(2));
        assert_eq!(claim_scan_terrain_id(&kwd), None);

        let fallback = test_kwd([(
            7,
            Terrain {
                name: String::new(),
                flags: terrain_flag::SOLID,
                ..Terrain::default()
            },
        )]);
        assert_eq!(unexplored_placeholder_terrain_id(&fallback), Some(7));
    }

    #[test]
    fn fog_of_war_script_reveals_and_disable() {
        let kwd = test_kwd([(
            CLAIM_SCAN_TERRAIN_ID,
            Terrain {
                name: "Claim Scan".to_string(),
                flags: terrain_flag::SOLID,
                ..Terrain::default()
            },
        )]);
        let mut fog = FogOfWar::new(3, 4, 4, &kwd);
        assert_eq!(fog.claim_scan_terrain_id(), Some(CLAIM_SCAN_TERRAIN_ID));

        let point = (2, 2);
        assert!(!fog.is_visible(point, false));
        fog.reveal_script_tiles(&[point], true);
        assert!(fog.is_visible(point, false));
        assert!(fog.is_explored(point));

        fog.reveal_script_tiles(&[point], false);
        assert!(!fog.is_visible(point, false));

        fog.disable();
        assert!(fog.is_visible((0, 0), false));
        assert!(fog.is_explored((0, 0)));
        assert!(!fog.is_fog_enabled());
    }

    #[test]
    fn observer_update_uses_vision_radius_and_perception_from_data() {
        let mut fog = FogOfWar::new(1, 9, 5, &KwdFile::default());
        fog.update_observers(
            &[FogObserver {
                point: (4, 2),
                vision_radius: 2.0,
                perception_range: 3.0,
            }],
            |(x, y)| (x, y) == (5, 2),
        );
        assert!(fog.is_explored((4, 2)));
        assert!(fog.is_explored((5, 2)));
        assert!(!fog.is_explored((6, 2)));
        // Восприятие не зависит от стены.
        assert!(fog.is_perceived((5, 3)));
    }
}
