//! Порт `toniarts.openkeeper.view.effect.*` — симуляция эффектов
//! `Effects.kwd` / `EffectElements.kwd`.
//!
//! Java-версия строит jME `ParticleEmitter`/`Spatial` и живёт в сцене.
//! Здесь вся логика отделена от рендера:
//! * `EffectCatalog` — определения `Effect` и `EffectElement` из `KwdFile`;
//! * `EffectSystem::spawn(effect_id, ...)` — создать эффект;
//! * `EffectSystem::update(dt)` — время жизни, движение, гравитация,
//!   трение, масштаб, whirlpool, порождение дочерних элементов/эффектов;
//! * `EffectSystem::render_data()` — снимок частиц (позиция, поворот,
//!   размер, цвет, доля жизни) для будущего рендера.
//!
//! В `scene.rs` система интегрирована: эффекты тикают в кадре
//! (`App::frame`), а частицы рисуются билбордами (`append_effect_particles`).
//! Модуль намеренно не зависит от jME/D3D и полностью тестируем.

use std::collections::BTreeMap;

use ok_assets::kwd::catalog2::{
    effect_element_flag, effect_flag, Effect, EffectElement,
};
use ok_assets::kwd::KwdFile;

/// Порт `VisualEffect.EFFECT_TICK`: 20 Гц.
pub const EFFECT_TICK: f32 = 1.0 / 20.0;
/// Порт `VisualEffect.GRAVITY_FACTOR`.
pub const GRAVITY_FACTOR: f32 = 25.0;
/// Порт `WorldUtils.FLOOR_HEIGHT`.
pub const FLOOR_HEIGHT: f32 = 1.0;
/// Порт `EffectParticleEmitter.DIRECTIONAL_FRICTION_DRIFT_AMPLITUDE`.
pub const DIRECTIONAL_FRICTION_DRIFT_AMPLITUDE: f32 = 0.2;
/// Шагов пульсатора портала (`generateThroughoutLifetime`, 50 мс).
pub const GENERATION_STEP: f32 = 0.05;
/// Порт `Player.NEUTRAL_PLAYER_ID`.
pub const NEUTRAL_PLAYER_ID: i16 = 2;

const TAU: f32 = std::f32::consts::TAU;

/// Детерминированный xorshift64* — вместо `FastMath.nextRandom*`.
/// Нужен для воспроизводимых тестов; в бою seed можно менять.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// [0, 1).
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Порт `FastMath.nextRandomInt(min, max)` — включительно.
    pub fn next_int(&mut self, min: i32, max: i32) -> i32 {
        if max <= min {
            return min;
        }
        let span = (max - min + 1) as u64;
        min + (self.next_u64() % span) as i32
    }

    pub fn next_range(&mut self, min: f32, max: f32) -> f32 {
        min + self.next_f32() * (max - min)
    }
}

/// Определения эффектов и элементов. Дешёвая копия `BTreeMap` из `KwdFile`.
#[derive(Clone, Debug, Default)]
pub struct EffectCatalog {
    effects: BTreeMap<u16, Effect>,
    elements: BTreeMap<u16, EffectElement>,
    /// Террейны по id: попадание частицы в тайл выбирает hit-элемент
    /// (`VisualEffect.handleElementHit` с флагами `LAVA`/`WATER`/`SOLID`).
    terrains: BTreeMap<u8, ok_assets::kwd::terrain::Terrain>,
}

impl EffectCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Порт: взять `kwd.effects` / `kwd.effect_elements` (если загружены).
    pub fn from_kwd(kwd: &KwdFile) -> Self {
        Self {
            effects: kwd.effects.clone().unwrap_or_default(),
            elements: kwd.effect_elements.clone().unwrap_or_default(),
            terrains: kwd.terrain_tiles.clone().unwrap_or_default(),
        }
    }

    /// Террейн тайла под точкой (`WorldUtils.vectorToPoint`), если он есть.
    fn terrain_at(
        &self,
        world: &ok_game::World,
        position: [f32; 3],
    ) -> Option<&ok_assets::kwd::terrain::Terrain> {
        let (x, y) = (position[0].round() as i32, position[2].round() as i32);
        let tile = world.tile(u16::try_from(x).ok()?, u16::try_from(y).ok()?)?;
        self.terrains.get(&tile.terrain_id)
    }

    pub fn insert_effect(&mut self, effect: Effect) {
        self.effects.insert(effect.effect_id, effect);
    }

    pub fn insert_element(&mut self, element: EffectElement) {
        self.elements.insert(element.effect_element_id, element);
    }

    pub fn effect(&self, id: u16) -> Option<&Effect> {
        self.effects.get(&id)
    }

    pub fn element(&self, id: u16) -> Option<&EffectElement> {
        self.elements.get(&id)
    }

    /// Элемент `EffectElements.kwd` по имени (`GoldValueEffect`:
    /// `InGameDigit0`..`InGameDigit9`). Порядок карты как у Java-стрима.
    pub fn element_by_name(&self, name: &str) -> Option<&EffectElement> {
        self.elements.values().find(|element| element.name == name)
    }

    pub fn effect_count(&self) -> usize {
        self.effects.len()
    }

    pub fn element_count(&self) -> usize {
        self.elements.len()
    }
}

/// Порт `PlayerColors.COLORS` (0 — unowned, 1 — good, 2 — neutral, 3..7 — keepers).
pub const PLAYER_COLORS: [[u8; 3]; 8] = [
    [0, 0, 0],
    [191, 213, 224],
    [255, 255, 255],
    [230, 50, 50],
    [50, 78, 230],
    [50, 230, 51],
    [226, 230, 50],
    [230, 50, 212],
];

/// Порт `PlayerColors.getRgb`: вне диапазона — слот 1.
pub fn player_rgb(player_id: i16) -> [u8; 3] {
    let slot = if player_id < 0 || player_id as usize >= PLAYER_COLORS.len() {
        1
    } else {
        player_id as usize
    };
    PLAYER_COLORS[slot]
}

/// Цвет игрока в RGBA 0..1 (для `PLAYER_COLOURED` элементов и света).
pub fn player_color(player_id: i16) -> [f32; 4] {
    let [r, g, b] = player_rgb(player_id);
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

/// Порт `EffectControl.calculateVelocity`: независимая выборка скорости
/// на каждую частицу.
pub fn calculate_velocity(
    min_speed_xy: f32,
    max_speed_xy: f32,
    min_speed_yz: f32,
    max_speed_yz: f32,
    rng: &mut Rng,
) -> [f32; 3] {
    let xz_angle = rng.next_f32() * TAU;
    let xz_speed = rng.next_range(min_speed_xy, max_speed_xy);
    let zy_speed = rng.next_range(min_speed_yz, max_speed_yz);
    [
        -xz_angle.sin() * xz_speed,
        zy_speed,
        xz_angle.cos() * xz_speed,
    ]
}

fn effect_velocity(effect: &Effect, rng: &mut Rng) -> [f32; 3] {
    calculate_velocity(
        effect.min_speed_xy,
        effect.max_speed_xy,
        effect.min_speed_yz,
        effect.max_speed_yz,
        rng,
    )
}

fn element_velocity(element: &EffectElement, rng: &mut Rng) -> [f32; 3] {
    calculate_velocity(
        element.min_speed_xy,
        element.max_speed_xy,
        element.min_speed_yz,
        element.max_speed_yz,
        rng,
    )
}

/// Порт `EffectControl.randomOriginOffset`: точка в кольце/по высоте.
pub fn random_origin_offset(effect: &Effect, rng: &mut Rng) -> [f32; 3] {
    let r_min = effect.inner_origin_range as f32 * 23.0 / 4096.0;
    let r_max = effect.outer_origin_range as f32 * 23.0 / 4096.0;
    let r = rng.next_range(r_min, r_max);
    let h = rng.next_f32() * TAU;
    let z_min = effect.lower_height_limit as f32 * 16.0 / 4096.0;
    let z_max = effect.upper_height_limit as f32 * 16.0 / 4096.0;
    let z = rng.next_range(z_min, z_max);
    [-h.sin() * r, z, h.cos() * r]
}

/// Порт `EffectControl.randomSpread`: `range*8` peak-to-peak около нуля.
pub fn random_spread(range: u16, rng: &mut Rng) -> f32 {
    let r = range as f32 * 8.0;
    if r == 0.0 {
        0.0
    } else {
        rng.next_f32() * r - r / 2.0
    }
}

/// Порт `EffectControl.randomSpinRate`: радианы/с из 2048-на-оборот.
pub fn random_spin_rate(range: u16, rng: &mut Rng) -> f32 {
    random_spread(range, rng) * TAU / 2048.0 * 20.0
}

/// Порт `EffectControl.randomOrientation`: случайные углы Эйлера.
pub fn random_orientation(range: u16, rng: &mut Rng) -> [f32; 3] {
    if range == 0 {
        return [0.0, 0.0, 0.0];
    }
    let to_rad = TAU / 2048.0;
    [
        random_spread(range, rng) * to_rad,
        random_spread(range, rng) * to_rad,
        random_spread(range, rng) * to_rad,
    ]
}

/// Порт `EffectControl.whirlpoolDelta`: позиционный импульс водоворота.
pub fn whirlpool_delta(whirlpool_rate: u16, dx: f32, dz: f32, dt: f32) -> [f32; 3] {
    // В файле это signed byte; 128..255 = обратное направление.
    let rate = (whirlpool_rate as u8 as i8) as f32;
    if rate == 0.0 {
        return [0.0; 3];
    }
    let d_tile = (dx * dx + dz * dz).sqrt();
    if d_tile <= 0.0 {
        return [0.0; 3];
    }
    const WHIRLPOOL_REF_D_TILE: f32 = 0.0884;
    const WHIRLPOOL_REF_ANGLE_PER_RATE: f32 = 8.0;
    const WHIRLPOOL_ANGLE_UNITS_PER_TURN: f32 = 2048.0;
    const WHIRLPOOL_ANGLE_CLAMP: f32 = 1024.0;

    let theta_ref_ticks = rate * WHIRLPOOL_REF_ANGLE_PER_RATE;
    let theta_ticks = (theta_ref_ticks * WHIRLPOOL_REF_D_TILE / d_tile.max(WHIRLPOOL_REF_D_TILE))
        .clamp(-WHIRLPOOL_ANGLE_CLAMP, WHIRLPOOL_ANGLE_CLAMP);
    let theta_frame =
        theta_ticks * TAU / WHIRLPOOL_ANGLE_UNITS_PER_TURN * 20.0 * dt;
    let (sin, cos) = theta_frame.sin_cos();
    [
        dx * cos - dz * sin - dx,
        0.0,
        dx * sin + dz * cos - dz,
    ]
}

/// Цвет элемента по `EffectElement.color` / `ArtResource.PLAYER_COLOURED`.
pub fn element_color(element: &EffectElement, owner_id: i16) -> [f32; 4] {
    let art = element.art_resource.as_ref();
    if let Some(art) = art {
        if art.flags & ok_assets::kwd::art::art_resource_flag::PLAYER_COLOURED != 0 {
            return player_color(owner_id);
        }
    }
    let c = element.color;
    let additive = art
        .and_then(|a| a.r#type)
        .map(|t| t == ok_assets::kwd::art::ArtResourceType::AdditiveAlpha)
        .unwrap_or(false);
    if additive {
        return [
            c.red as f32 / 255.0,
            c.green as f32 / 255.0,
            c.blue as f32 / 255.0,
            1.0,
        ];
    }
    let max_component = c.red.max(c.green).max(c.blue);
    if max_component == 0 {
        [1.0, 1.0, 1.0, 1.0]
    } else {
        [
            c.red as f32 / max_component as f32,
            c.green as f32 / max_component as f32,
            c.blue as f32 / max_component as f32,
            1.0,
        ]
    }
}

#[inline]
fn has_flag(flags: u32, flag: u32) -> bool {
    flags & flag != 0
}

#[inline]
fn is_sprite_element(element: &EffectElement) -> bool {
    use ok_assets::kwd::art::ArtResourceType;
    matches!(
        element.art_resource.as_ref().and_then(|a| a.r#type),
        Some(ArtResourceType::Sprite | ArtResourceType::Alpha | ArtResourceType::AdditiveAlpha)
    )
}

#[inline]
fn is_mesh_element(element: &EffectElement) -> bool {
    use ok_assets::kwd::art::ArtResourceType;
    matches!(
        element.art_resource.as_ref().and_then(|a| a.r#type),
        Some(
            ArtResourceType::Mesh
                | ArtResourceType::AnimatingMesh
                | ArtResourceType::ProceduralMesh
                | ArtResourceType::MeshCollection
        )
    )
}

#[inline]
fn is_additive_element(element: &EffectElement) -> bool {
    use ok_assets::kwd::art::ArtResourceType;
    matches!(
        element.art_resource.as_ref().and_then(|a| a.r#type),
        Some(ArtResourceType::AdditiveAlpha)
    )
}

fn is_mesh_collection(effect: &Effect) -> bool {
    use ok_assets::kwd::art::ArtResourceType;
    effect.art_resource.as_ref().is_some_and(|r| r.r#type == Some(ArtResourceType::MeshCollection))
}

/// Режим масштаба (`EffectControl` / `EffectElementControl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScaleMode {
    Shrink,
    Expand,
    ExpandThenShrink,
    Fixed,
}

#[derive(Clone, Copy, Debug)]
struct ScaleAnim {
    current: f32,
    min: f32,
    max: f32,
    /// Изменение за секунду.
    ratio: f32,
    mode: ScaleMode,
    hp_total: f32,
}

impl ScaleAnim {
    fn for_effect(effect: &Effect, hp: f32, rng: &mut Rng) -> Self {
        let min = effect.min_scale;
        let max = effect.max_scale;
        let hp = hp.max(f32::EPSILON);
        if has_flag(effect.flags, effect_flag::SHRINK) {
            Self {
                current: max,
                min,
                max,
                ratio: (max - min) / hp,
                mode: ScaleMode::Shrink,
                hp_total: hp,
            }
        } else if has_flag(effect.flags, effect_flag::EXPAND) {
            Self {
                current: min,
                min,
                max,
                ratio: (max - min) / hp,
                mode: ScaleMode::Expand,
                hp_total: hp,
            }
        } else if has_flag(effect.flags, effect_flag::EXPAND_THEN_SHRINK) {
            Self {
                current: min,
                min,
                max,
                // Java: scaleRatio = (max - min) / hp; удвоение шага только
                // при применении (update), не в самом ratio.
                ratio: (max - min) / hp,
                mode: ScaleMode::ExpandThenShrink,
                hp_total: hp,
            }
        } else {
            Self {
                current: rng.next_range(min, max),
                min,
                max,
                ratio: 0.0,
                mode: ScaleMode::Fixed,
                hp_total: hp,
            }
        }
    }

    fn for_element(element: &EffectElement, hp: f32, rng: &mut Rng) -> Self {
        let min = element.min_scale;
        let max = element.max_scale;
        let hp = hp.max(f32::EPSILON);
        if has_flag(element.flags, effect_element_flag::SHRINK) {
            Self {
                current: max,
                min,
                max,
                ratio: (max - min) / hp,
                mode: ScaleMode::Shrink,
                hp_total: hp,
            }
        } else if has_flag(element.flags, effect_element_flag::EXPAND) {
            Self {
                current: min,
                min,
                max,
                ratio: (max - min) / hp,
                mode: ScaleMode::Expand,
                hp_total: hp,
            }
        } else {
            Self {
                current: rng.next_range(min, max),
                min,
                max,
                ratio: 0.0,
                mode: ScaleMode::Fixed,
                hp_total: hp,
            }
        }
    }

    /// `hp_current` — текущее hp ДО вычитания `dt` (как в Java).
    fn update(&mut self, dt: f32, hp_current: f32) {
        match self.mode {
            ScaleMode::Shrink => {
                self.current = (self.current - self.ratio * dt).max(self.min);
            }
            ScaleMode::Expand => {
                self.current = (self.current + self.ratio * dt).min(self.max);
            }
            ScaleMode::ExpandThenShrink => {
                if hp_current > self.hp_total / 2.0 {
                    self.current = (self.current + self.ratio * dt * 2.0).min(self.max);
                } else {
                    self.current = (self.current - self.ratio * dt * 2.0).max(self.min);
                }
            }
            ScaleMode::Fixed => {}
        }
    }
}

/// Снимок частицы для рендера. `element_id` позволяет вызывающему взять
/// `ArtResource` из `EffectCatalog` (текстура/меш), не копируя его каждый кадр.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleRenderData {
    pub element_id: u16,
    pub mesh_override: Option<std::sync::Arc<str>>,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// Углы Эйлера, радианы.
    pub rotation: [f32; 3],
    /// Полный размер (как `Spatial.setLocalScale` / jME `size`).
    pub size: f32,
    pub color: [f32; 4],
    /// Seconds since emission, independent of the authored lifetime.
    pub(crate) age: f32,
    pub(crate) mesh_poses: Vec<(u32, u32)>,
    /// 0 — только что создана, 1 — жизнь кончилась.
    pub life_fraction: f32,
    pub random_image: Option<f32>,
    pub additive: bool,
    pub mesh: bool,
    pub landed: bool,
}

pub(crate) struct EffectRenderData<'a> {
    pub id: u64,
    pub definition: &'a Effect,
    pub origin: [f32; 3],
    pub position: [f32; 3],
    pub scale: f32,
    pub yaw: f32,
    pub age: f32,
    pub owner_id: i16,
}

#[derive(Clone, Debug)]
struct Particle {
    clip_clocks: Option<Vec<crate::effect_clip::ClipClock>>,
    attachment_root: Option<u64>,
    mesh_override: Option<std::sync::Arc<str>>,
    random_image: Option<f32>,
    element_id: u16,
    /// Эффект-владелец (нужен для `addEffectElement` смерти).
    effect_id: u16,
    owner_id: i16,
    parent_effect: u64,
    position: [f32; 3],
    velocity: [f32; 3],
    rotation: [f32; 3],
    spin: [f32; 3],
    age: f32,
    life: f32,
    scale: ScaleAnim,
    air_friction: f32,
    mass: f32,
    flags: u32,
    whirlpool_rate: u16,
    landed: bool,
    whirl_initialized: bool,
    /// Точка эмиссии — центр водоворота.
    origin: [f32; 3],
    color: [f32; 4],
    base_alpha: f32,
    end_alpha: f32,
    additive: bool,
    additive_fade: bool,
    /// `AdditiveParticleColor.State`: текущие целые каналы и шаг затухания.
    additive_step: i32,
    additive_channels: [i32; 3],
    mesh: bool,
    /// Стабильный идентификатор для sine-sway без `IdentityHashMap`.
    seed: u64,
    alive: bool,
}

impl Particle {
    fn is_zero_velocity(&self) -> bool {
        self.velocity == [0.0, 0.0, 0.0]
    }

    fn life_fraction(&self) -> f32 {
        if self.life <= 0.0 {
            1.0
        } else {
            (self.age / self.life).clamp(0.0, 1.0)
        }
    }

    fn scaled_color(&self) -> [f32; 4] {
        let fraction = self.life_fraction();
        let mut color = self.color;
        if self.additive {
            // `AdditiveParticleColor.update` уже отработал в update_particle:
            // здесь только текущие каналы.
            color[0] = self.additive_channels[0] as f32 / 255.0;
            color[1] = self.additive_channels[1] as f32 / 255.0;
            color[2] = self.additive_channels[2] as f32 / 255.0;
            color[3] = 1.0;
        } else {
            color[3] = self.base_alpha + (self.end_alpha - self.base_alpha) * fraction;
        }
        color
    }
}

/// Эффект: собственное движение/масштаб/время жизни, а частицы живут
/// отдельно (как дети `effectNode` в jME).
#[derive(Clone, Debug)]
struct EffectInstance {
    id: u64,
    attachment_root: Option<u64>,
    effect_id: u16,
    origin: [f32; 3],
    model_position: [f32; 3],
    velocity: [f32; 3],
    hp: f32,
    hp_current: f32,
    scale: ScaleAnim,
    air_friction: f32,
    mass: f32,
    owner_id: i16,
    infinite: bool,
    emit_over_lifetime: bool,
    lifetime_left: f32,
    tick_accumulator: f32,
    lifetime_elements: Vec<u16>,
    generation_steps_remaining: i32,
    generation_step_remainder: f32,
    death_spawned: bool,
    /// Террейн под эффектом (флаги `LAVA`/`WATER`/`SOLID` для hit-элементов).
    terrain_flags: u32,
    /// `effectNode.rotate(0, yaw, 0)`: поворот всего эффекта вокруг Y.
    yaw: f32,
}

thread_local! {
    /// Флаги террейна текущего строящегося эффекта: `emit_element_burst` из
    /// `load` не видит инстанс, а hit-элементу нужен террейн под эффектом.
    static CURRENT_TERRAIN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static ATTACHMENT_ROOT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Менеджер всех эффектов и частиц мира (порт `EffectManagerState`).
#[derive(Debug)]
pub struct EffectSystem {
    catalog: EffectCatalog,
    rng: Rng,
    instances: Vec<EffectInstance>,
    particles: Vec<Particle>,
    /// Цифры выручки продажи (`GoldValueEffect`): вне эффектов и частиц
    /// мира, снимаются целиком, когда догорит последняя.
    digit_particles: Vec<Particle>,
    next_id: u64,
    hidden_attachments: std::collections::HashSet<u64>,
    attachment_origins: std::collections::HashMap<u64, [f32; 3]>,
    pending_collections: Vec<u64>,
}

impl EffectSystem {
    pub fn new(catalog: EffectCatalog) -> Self {
        Self::with_seed(catalog, 0x005E_ED0F_EFFE_C75E)
    }

    pub fn with_seed(catalog: EffectCatalog, seed: u64) -> Self {
        Self {
            catalog,
            rng: Rng::new(seed),
            instances: Vec::new(),
            particles: Vec::new(),
            digit_particles: Vec::new(),
            next_id: 1,
            hidden_attachments: Default::default(),
            attachment_origins: Default::default(),
            pending_collections: Vec::new(),
        }
    }

    pub fn catalog(&self) -> &EffectCatalog {
        &self.catalog
    }

    /// Порт `EffectManagerState.loadGoldValue` + `GoldValueEffect.create`:
    /// цифры числа выручки (`InGameDigit*` из `EffectElements.kwd`) в ряд
    /// по X, каждая частица эмитится сразу и живёт один всплеск.
    /// `right` — мировой вектор «вправо» камеры (`camera.getLeft().negate()`).
    /// Частицы цифр не имеют гравитации/скорости: их вклад в
    /// [`Self::render_data`] добавляется как есть, пока не истечёт жизнь.
    pub fn spawn_gold_value(&mut self, value: i32, position: [f32; 3], right: [f32; 3]) {
        let digits = value.max(0).to_string();
        let length = digits.chars().count() as f32;
        for (index, digit) in digits.chars().enumerate() {
            let Some(element) = self
                .catalog
                .element_by_name(&format!("InGameDigit{digit}"))
                .cloned()
            else {
                continue;
            };
            if element.art_resource.is_none() {
                continue;
            }
            let size = (element.min_scale + element.max_scale) / 4.0;
            let offset = (index as f32 - (length - 1.0) / 2.0) * size * 1.6;
            let hp = self
                .rng
                .next_int(element.min_hp as i32, element.max_hp as i32) as f32
                / 20.0;
            let scale = ScaleAnim::for_element(&element, hp, &mut self.rng);
            let color = element_color(&element, NEUTRAL_PLAYER_ID);
            self.digit_particles.push(Particle {
            clip_clocks: None,
                attachment_root: None,
                mesh_override: None,
                random_image: None,
                element_id: element.effect_element_id,
                effect_id: 0,
                owner_id: NEUTRAL_PLAYER_ID,
                parent_effect: 0,
                position: [
                    position[0] + right[0] * offset,
                    position[1] + right[1] * offset,
                    position[2] + right[2] * offset,
                ],
                velocity: [0.0; 3],
                rotation: [0.0; 3],
                spin: [0.0; 3],
                age: 0.0,
                life: hp,
                scale,
                air_friction: 0.0,
                mass: 0.0,
                flags: element.flags,
                whirlpool_rate: 0,
                landed: false,
                whirl_initialized: false,
                origin: position,
                color,
                base_alpha: 1.0,
                end_alpha: 0.0,
                additive: is_additive_element(&element),
                additive_fade: false,
                additive_step: 0,
                additive_channels: {
                    let rgb = element_color(&element, 0);
                    [
                        (rgb[0] * 255.0).round() as i32,
                        (rgb[1] * 255.0).round() as i32,
                        (rgb[2] * 255.0).round() as i32,
                    ]
                },
                mesh: is_mesh_element(&element),
                seed: self.next_id,
                alive: true,
            });
            self.next_id += 1;
        }
    }

    /// Тик цифр золота: та же доля жизни, что у прочих частиц; по
    /// окончании жизни (`numVisibleParticles == 0`) узел снимается.
    fn update_digit_particles(&mut self, dt: f32) {
        if self.digit_particles.is_empty() {
            return;
        }
        let mut kept = Vec::with_capacity(self.digit_particles.len());
        for mut particle in std::mem::take(&mut self.digit_particles) {
            particle.age += dt;
            particle.scale.update(dt, (particle.life - particle.age).max(0.0));
            if particle.age < particle.life {
                kept.push(particle);
            }
        }
        self.digit_particles = kept;
    }

    /// Порт `EffectManagerState.load`: `effect_id == 0` — пустой эффект.
    pub fn spawn(
        &mut self,
        effect_id: u16,
        position: [f32; 3],
        owner_id: i16,
        infinite: bool,
    ) -> Option<u64> {
        self.spawn_with(effect_id, position, owner_id, infinite, false)
    }

    /// [`EffectSystem::spawn`] с миром: террейн под эффектом нужен
    /// hit-элементам (`handleElementHit`).
    pub fn spawn_in(
        &mut self,
        world: &ok_game::World,
        effect_id: u16,
        position: [f32; 3],
        owner_id: i16,
        infinite: bool,
    ) -> Option<u64> {
        let flags = self.catalog.terrain_at(world, position).map_or(0, |t| t.flags);
        self.spawn_on_terrain_flags(effect_id, position, owner_id, infinite, flags)
    }

    pub(crate) fn spawn_on_terrain_flags(
        &mut self,
        effect_id: u16,
        position: [f32; 3],
        owner_id: i16,
        infinite: bool,
        flags: u32,
    ) -> Option<u64> {
        let effect = self.catalog.effect(effect_id)?.clone();
        Some(self.create_instance_on(effect, position, owner_id, infinite, false, 0, flags))
    }

    /// Java PlayerEntityViewState.addShotTrail uses EffectManagerState's
    /// owner-less overload: conditional player tint uses the neutral player.
    pub(crate) fn spawn_shot_trail(
        &mut self,
        world: &ok_game::World,
        effect_id: u16,
        position: [f32; 3],
    ) -> Option<u64> {
        let flags = self.catalog.terrain_at(world, position).map_or(0, |t|t.flags);
        self.spawn_shot_trail_on_flags(effect_id,position,flags)
    }

    pub(crate) fn spawn_shot_trail_on_flags(&mut self,effect_id:u16,position:[f32;3],flags:u32)->Option<u64> {
        let saved=ATTACHMENT_ROOT.with(|root|root.replace(Some(self.next_id)));
        let id=self.spawn_on_terrain_flags(effect_id,position,NEUTRAL_PLAYER_ID,false,flags);
        ATTACHMENT_ROOT.with(|root| root.set(saved));
        let id = id?;
        self.attachment_origins.insert(id, position);
        self.generate_throughout_lifetime(id);
        Some(id)
    }

    /// Порт `load(..., emitOverLifetime)`.
    pub fn spawn_with(
        &mut self,
        effect_id: u16,
        position: [f32; 3],
        owner_id: i16,
        infinite: bool,
        emit_over_lifetime: bool,
    ) -> Option<u64> {
        if effect_id == 0 {
            return None;
        }
        let effect = self.catalog.effect(effect_id)?.clone();
        Some(self.create_instance(
            effect,
            position,
            owner_id,
            infinite,
            emit_over_lifetime,
            0,
        ))
    }

    /// Порт `VisualEffect` конструктора + `load()`.
    fn create_instance(
        &mut self,
        effect: Effect,
        position: [f32; 3],
        owner_id: i16,
        infinite: bool,
        emit_over_lifetime: bool,
        depth: u32,
    ) -> u64 {
        self.create_instance_on(effect, position, owner_id, infinite, emit_over_lifetime, depth, 0)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_instance_on(
        &mut self,
        effect: Effect,
        position: [f32; 3],
        owner_id: i16,
        infinite: bool,
        emit_over_lifetime: bool,
        depth: u32,
        terrain_flags: u32,
    ) -> u64 {
        // Дочерние эффекты и hit-элементы этого эффекта видят тот же террейн.
        let previous = CURRENT_TERRAIN.with(|cell| cell.replace(terrain_flags));
        let id = self.create_instance_inner(effect, position, owner_id, infinite, emit_over_lifetime, depth, terrain_flags);
        CURRENT_TERRAIN.with(|cell| cell.set(previous));
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn create_instance_inner(
        &mut self,
        effect: Effect,
        position: [f32; 3],
        owner_id: i16,
        infinite: bool,
        emit_over_lifetime: bool,
        depth: u32,
        terrain_flags: u32,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;

        let hp = self.rng.next_int(effect.min_hp as i32, effect.max_hp as i32) as f32
            / 20.0;
        let scale = ScaleAnim::for_effect(&effect, hp, &mut self.rng);
        let velocity = effect_velocity(&effect, &mut self.rng);
        let lifetime_left = if emit_over_lifetime {
            effect.max_hp as f32 * EFFECT_TICK * (0.1 + 0.9 * self.rng.next_f32())
        } else {
            0.0
        };

        let instance = EffectInstance {
            id,
            attachment_root: ATTACHMENT_ROOT.with(|root| root.get()),
            effect_id: effect.effect_id,
            origin: position,
            model_position: position,
            velocity,
            hp,
            hp_current: hp,
            scale,
            air_friction: effect.air_friction,
            mass: effect.mass,
            owner_id,
            infinite,
            emit_over_lifetime,
            lifetime_left,
            tick_accumulator: EFFECT_TICK,
            lifetime_elements: Vec::new(),
            generation_steps_remaining: 0,
            generation_step_remainder: 0.0,
            death_spawned: false,
            terrain_flags,
            yaw: 0.0,
        };
        self.instances.push(instance);
        if is_mesh_collection(&effect) {
            self.pending_collections.push(id);
        }

        let lifetime_elements = self.emit_children_for(
            &effect,
            id,
            position,
            owner_id,
            emit_over_lifetime,
            depth,
        );
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
            instance.lifetime_elements = lifetime_elements;
        }
        id
    }

    /// Порт `VisualEffect.load`: генерация `GENERATE_EFFECT_ELEMENTS`,
    /// `GENERATE_EFFECTS` и `nextEffectId`. Возвращает id элементов,
    /// которые должны эмититься всю жизнь (`emit_over_lifetime`).
    fn emit_children_for(
        &mut self,
        effect: &Effect,
        parent_id: u64,
        origin: [f32; 3],
        owner_id: i16,
        emit_over_lifetime: bool,
        depth: u32,
    ) -> Vec<u16> {
        let mut lifetime = Vec::new();
        if depth >= 16 {
            return lifetime;
        }
        if has_flag(effect.flags, effect_flag::GENERATE_EFFECT_ELEMENTS) {
            let cube_gen = effect.generation_type == 4; // CUBE_GEN
            for id in effect.generate_ids.iter().copied() {
                if self.emit_element_burst(
                    effect,
                    id,
                    origin,
                    cube_gen,
                    owner_id,
                    parent_id,
                    emit_over_lifetime,
                    depth + 1,
                ) {
                    lifetime.push(id);
                }
            }
        } else if has_flag(effect.flags, effect_flag::GENERATE_EFFECTS) {
            for id in effect.generate_ids.iter().copied() {
                if let Some(child) = self.catalog.effect(id).cloned() {
                    let offset = random_origin_offset(effect, &mut self.rng);
                    let child_pos = [
                        origin[0] + offset[0],
                        origin[1] + offset[1],
                        origin[2] + offset[2],
                    ];
                    self.create_instance(child, child_pos, owner_id, false, false, depth + 1);
                }
            }
        }

        // Следующий эффект стартует сразу (как в Java).
        if effect.next_effect_id != 0 {
            if let Some(next) = self.catalog.effect(effect.next_effect_id).cloned() {
                self.create_instance(next, origin, owner_id, false, false, depth + 1);
            }
        }
        lifetime
    }

    /// Порт `VisualEffect.addEffectElement` + `emitAllParticles`.
    /// Возвращает `true`, если элемент отправлен в пожизненную эмиссию
    /// (тогда всплеска сейчас нет, как у `lifetimeEmitters`).
    #[allow(clippy::too_many_arguments)]
    fn emit_element_burst(
        &mut self,
        effect: &Effect,
        element_id: u16,
        origin: [f32; 3],
        cube_gen: bool,
        owner_id: i16,
        parent_id: u64,
        emit_over_lifetime: bool,
        depth: u32,
    ) -> bool {
        if element_id == 0 || depth >= 16 {
            return false;
        }
        let Some(element) = self.catalog.element(element_id).cloned() else {
            return false;
        };
        if emit_over_lifetime && is_sprite_element(&element) {
            return true;
        }

        let count = effect.elements_per_turn as usize;
        if effect.generation_type != 0 && element.art_resource.is_some() {
            for _ in 0..count {
                self.spawn_particle(
                    effect,
                    &element,
                    origin,
                    cube_gen,
                    owner_id,
                    parent_id,
                    None,
                );
            }
        }

        // `handleElementHit`: попавший в тайл элемент заменяется hit-элементом
        // по террейну (лава, вода, прочее с hitSolid) и эффект снимается.
        let terrain_flags = CURRENT_TERRAIN.with(|cell| cell.get());
        let hit = if terrain_flags & ok_assets::kwd::terrain::terrain_flag::LAVA != 0
            && element.hit_lava_element_id != 0
        {
            Some(element.hit_lava_element_id)
        } else if terrain_flags & ok_assets::kwd::terrain::terrain_flag::WATER != 0
            && element.hit_water_element_id != 0
        {
            Some(element.hit_water_element_id)
        } else if element.hit_solid_element_id != 0 {
            if has_flag(element.flags, effect_element_flag::DIE_WHEN_HIT_SOLID) {
                (element.death_element_id != 0).then_some(element.death_element_id)
            } else {
                Some(element.hit_solid_element_id)
            }
        } else {
            None
        };
        if let Some(hit) = hit {
            self.emit_element_burst(effect, hit, origin, cube_gen, owner_id, parent_id, false, depth + 1);
            return false;
        }

        if element.next_effect_id != 0 {
            if let Some(next) = self.catalog.effect(element.next_effect_id).cloned() {
                self.create_instance(next, origin, owner_id, false, false, depth + 1);
            }
        }
        false
    }

    /// Java MESH_COLLECTION emits one independent particle per exported
    /// group member, even if its shared debris element has no graphic art.
    pub(crate) fn prepare_mesh_collections(
        &mut self,
        mut parts: impl FnMut(&str) -> Vec<(String, [f32; 3])>,
    ) {
        for id in std::mem::take(&mut self.pending_collections) {
            let Some(instance) = self.instances.iter().find(|instance| instance.id == id) else { continue };
            let Some(effect) = self.catalog.effect(instance.effect_id).cloned() else { continue };
            let Some(name) = effect.art_resource.as_ref().map(|r| r.name.as_str()) else { continue };
            let Some(element) = effect.generate_ids.first().and_then(|n| self.catalog.element(*n)).cloned() else { continue };
            let (origin, owner, yaw) = (instance.origin, instance.owner_id, instance.yaw);
            let saved = ATTACHMENT_ROOT.with(|root| root.replace(instance.attachment_root));
            let (sin, cos) = yaw.sin_cos();
            for (mesh, [x, y, z]) in parts(name) {
                let position = add(origin, [x * cos + z * sin, y, -x * sin + z * cos]);
                self.spawn_particle_with_mesh(
                    &effect, &element, origin, false, owner, id, Some(position), Some(mesh.into()),
                );
            }
            ATTACHMENT_ROOT.with(|root| root.set(saved));
        }
    }

    /// Порт `loadElement` + `spawnOne`/`emitAllParticles`.
    #[allow(clippy::too_many_arguments)]
    fn spawn_particle(
        &mut self,
        effect: &Effect,
        element: &EffectElement,
        origin: [f32; 3],
        cube_gen: bool,
        owner_id: i16,
        parent_id: u64,
        spawn_position: Option<[f32; 3]>,
    ) -> Option<u64> {
        self.spawn_particle_with_mesh(effect, element, origin, cube_gen, owner_id, parent_id, spawn_position, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_particle_with_mesh(
        &mut self,
        effect: &Effect,
        element: &EffectElement,
        origin: [f32; 3],
        cube_gen: bool,
        owner_id: i16,
        parent_id: u64,
        spawn_position: Option<[f32; 3]>,
        mesh_override: Option<std::sync::Arc<str>>,
    ) -> Option<u64> {
        if mesh_override.is_none() && (effect.generation_type == 0 || element.art_resource.is_none()) {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;

        let hp = self
            .rng
            .next_int(element.min_hp as i32, element.max_hp as i32) as f32
            / 20.0;
        let velocity = element_velocity(element, &mut self.rng);
        let mut position = spawn_position.unwrap_or(origin);
        if spawn_position.is_none() && cube_gen {
            let offset = random_origin_offset(effect, &mut self.rng);
            position[0] += offset[0];
            position[1] += offset[1];
            position[2] += offset[2];
        }
        let (rotation, spin) = if mesh_override.is_none() && is_sprite_element(element) {
            // ParticleEmitter starts at a random angle and advances the
            // positive spin about its quad normal, not in three world axes.
            (
                [0.0, 0.0, self.rng.next_f32() * TAU],
                [0.0, 0.0, random_spin_rate(effect.sprite_spin_rate_range, &mut self.rng).abs()],
            )
        } else {
            let rotation = if cube_gen && is_mesh_element(element) {
                random_orientation(effect.orientation_range, &mut self.rng)
            } else {
                [0.0; 3]
            };
            (rotation, [
                random_spin_rate(effect.sprite_spin_rate_range, &mut self.rng),
                random_spin_rate(effect.sprite_spin_rate_range, &mut self.rng),
                random_spin_rate(effect.sprite_spin_rate_range, &mut self.rng),
            ])
        };
        let scale = if mesh_override.is_some() {
            ScaleAnim { current: 1.0, min: 1.0, max: 1.0, ratio: 0.0, mode: ScaleMode::Fixed, hp_total: hp }
        } else {
            ScaleAnim::for_element(element, hp, &mut self.rng)
        };
        let color = element_color(element, owner_id);
        let mut end_alpha = 1.0;
        if has_flag(element.flags, effect_element_flag::FADE) {
            end_alpha -= element.fade_percentage as f32 / 100.0;
        }
        end_alpha = end_alpha.clamp(0.0, 1.0);
        let additive_fade =
            is_additive_element(element) && has_flag(element.flags, effect_element_flag::FADE);

        let random_image = element.art_resource.as_ref()
            .filter(|art| art.flags & ok_assets::kwd::art::art_resource_flag::RANDOM_START_FRAME != 0)
            .map(|_| self.rng.next_f32());
        self.particles.push(Particle {
            clip_clocks: None,
            attachment_root: ATTACHMENT_ROOT.with(|root| root.get()),
            mesh_override: mesh_override.clone(),
            random_image,
            element_id: element.effect_element_id,
            effect_id: effect.effect_id,
            owner_id,
            parent_effect: parent_id,
            position,
            velocity,
            rotation,
            spin,
            age: 0.0,
            life: hp,
            scale,
            air_friction: element.air_friction,
            mass: element.mass,
            flags: element.flags,
            whirlpool_rate: effect.whirlpool_rate,
            landed: false,
            whirl_initialized: false,
            origin,
            color,
            base_alpha: 1.0,
            end_alpha,
            additive: is_additive_element(element),
            additive_fade,
            additive_step: 0,
            additive_channels: {
                let rgb = element_color(element, owner_id);
                [
                    (rgb[0] * 255.0).round() as i32,
                    (rgb[1] * 255.0).round() as i32,
                    (rgb[2] * 255.0).round() as i32,
                ]
            },
            mesh: mesh_override.is_some() || is_mesh_element(element),
            seed: id,
            alive: true,
        });
        Some(id)
    }

    /// Порт `EffectParticleEmitter.respawnSelf`: тот же элемент, позиция/поворот/
    /// спин сохранены, скорость/жизнь/масштаб — новые.
    fn respawn_particle(&mut self, old: &Particle, effect: &Effect, element: &EffectElement) {
        if let Some(id) = self.spawn_particle_with_mesh(
            effect,
            element,
            old.origin,
            false,
            old.owner_id,
            old.parent_effect,
            Some(old.position),
            old.mesh_override.clone(),
        ) {
            if let Some(p) = self.particles.iter_mut().find(|p| p.seed == id) {
                p.rotation = old.rotation;
                p.spin = old.spin;
                p.landed = false;
            }
        }
    }

    /// Порт `EffectManagerState.update`: обновить все эффекты и частицы.
    pub fn update(&mut self, dt: f32) {
        self.update_with_mesh_clips(dt, |_| Default::default());
    }

    pub(crate) fn update_with_mesh_clips(
        &mut self, dt: f32, mut clip_lengths: impl FnMut(&str) -> std::sync::Arc<[u32]>,
    ) {
        // Отрицание, а не `<=`: NaN тоже пропускается, как в Java.
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(dt > 0.0) {
            return;
        }
        self.update_digit_particles(dt);

        let old_instances = std::mem::take(&mut self.instances);
        let mut kept_instances = Vec::with_capacity(old_instances.len());
        for mut instance in old_instances {
            let saved = ATTACHMENT_ROOT.with(|root| root.replace(instance.attachment_root));
            if self.update_instance(&mut instance, dt) {
                kept_instances.push(instance);
            }
            ATTACHMENT_ROOT.with(|root| root.set(saved));
        }
        // Дети, порождённые во время апдейта, обновятся на следующем кадре.
        kept_instances.append(&mut self.instances);
        self.instances = kept_instances;

        self.update_circular_paths(dt);

        let old_particles = std::mem::take(&mut self.particles);
        let mut kept_particles = Vec::with_capacity(old_particles.len());
        for mut particle in old_particles {
            let saved = ATTACHMENT_ROOT.with(|root| root.replace(particle.attachment_root));
            if self.update_particle(&mut particle, dt, &mut clip_lengths) {
                kept_particles.push(particle);
            }
            ATTACHMENT_ROOT.with(|root| root.set(saved));
        }
        // Частицы, порождённые смертями в этом кадре, стартуют со следующего.
        kept_particles.append(&mut self.particles);
        self.particles = kept_particles;
    }

    fn update_instance(&mut self, instance: &mut EffectInstance, dt: f32) -> bool {
        let Some(effect) = self.catalog.effect(instance.effect_id).cloned() else {
            return false;
        };

        instance.scale.update(dt, instance.hp_current);

        // Порт `EffectControl.controlUpdate`: движение модели эффекта.
        instance.model_position = add(instance.model_position, mul(instance.velocity, dt));
        if instance.air_friction != 0.0 {
            let factor = (1.0 - 16.0 * instance.air_friction)
                .max(0.0)
                .powf(dt * 20.0);
            instance.velocity = mul(instance.velocity, factor);
        }
        if instance.mass != 0.0 {
            instance.velocity[1] -= instance.mass * GRAVITY_FACTOR * dt;
        }

        if instance.emit_over_lifetime {
            self.emit_lifetime_elements(instance, &effect, dt);
        }
        self.emit_generation_steps(instance, &effect, dt);

        instance.hp_current -= dt;
        if instance.hp_current > 0.0 {
            return true;
        }

        // Порт `VisualEffect.handleEffectCompletion`.
        if instance.infinite {
            self.restart_instance(instance, &effect);
            return true;
        }
        if !instance.death_spawned && effect.death_effect_id != 0 {
            instance.death_spawned = true;
            if effect.death_effect_id == effect.effect_id {
                self.restart_instance(instance, &effect);
                return true;
            }
            if let Some(death) = self.catalog.effect(effect.death_effect_id).cloned() {
                self.create_instance(death, instance.origin, instance.owner_id, false, false, 0);
            }
        }
        false
    }

    /// Порт `VisualEffect.emitLifetimeElements`: одна порция
    /// `elements_per_turn` на элемент за тик 20 Гц.
    fn emit_lifetime_elements(
        &mut self,
        instance: &mut EffectInstance,
        effect: &Effect,
        dt: f32,
    ) {
        if instance.lifetime_left <= 0.0 {
            return;
        }
        instance.lifetime_left -= dt;
        instance.tick_accumulator += dt;
        if instance.tick_accumulator < EFFECT_TICK {
            return;
        }
        instance.tick_accumulator =
            (instance.tick_accumulator - EFFECT_TICK).min(EFFECT_TICK);

        let element_ids = instance.lifetime_elements.clone();
        for id in element_ids {
            let Some(element) = self.catalog.element(id).cloned() else {
                continue;
            };
            for _ in 0..effect.elements_per_turn {
                self.spawn_particle(
                    effect,
                    &element,
                    instance.origin,
                    false,
                    instance.owner_id,
                    instance.id,
                    None,
                );
            }
        }
    }

    /// Порт `VisualEffect.generateThroughoutLifetime` (сборка портала):
    /// дополнительные порции элементов каждые 50 мс.
    fn emit_generation_steps(
        &mut self,
        instance: &mut EffectInstance,
        effect: &Effect,
        dt: f32,
    ) {
        if instance.generation_steps_remaining <= 0 {
            return;
        }
        instance.generation_step_remainder += dt;
        let steps =
            ((instance.generation_step_remainder + 1e-7) / GENERATION_STEP) as i32;
        if steps <= 0 {
            return;
        }
        instance.generation_step_remainder -= steps as f32 * GENERATION_STEP;
        for id in effect.generate_ids.clone() {
            let Some(element) = self.catalog.element(id).cloned() else {
                continue;
            };
            for _ in 0..effect.elements_per_turn {
                self.spawn_particle(
                    effect,
                    &element,
                    instance.origin,
                    false,
                    instance.owner_id,
                    instance.id,
                    None,
                );
            }
        }
        instance.generation_steps_remaining -= steps;
    }

    fn restart_instance(&mut self, instance: &mut EffectInstance, effect: &Effect) {
        instance.hp =
            self.rng.next_int(effect.min_hp as i32, effect.max_hp as i32) as f32 / 20.0;
        instance.hp_current = instance.hp;
        instance.velocity = effect_velocity(effect, &mut self.rng);
        instance.scale = ScaleAnim::for_effect(effect, instance.hp, &mut self.rng);
        instance.model_position = instance.origin;
        if is_mesh_collection(effect) {
            self.pending_collections.push(instance.id);
        }
        instance.death_spawned = false;
        instance.tick_accumulator = EFFECT_TICK;
        instance.lifetime_left = if instance.emit_over_lifetime {
            effect.max_hp as f32 * EFFECT_TICK * (0.1 + 0.9 * self.rng.next_f32())
        } else {
            0.0
        };
        instance.lifetime_elements = self.emit_children_for(
            effect,
            instance.id,
            instance.origin,
            instance.owner_id,
            instance.emit_over_lifetime,
            0,
        );
    }

    /// Порт `VisualEffect.updateCircularPath`: всё содержимое эффекта
    /// вращается жёсткой группой вокруг его origin.
    fn update_circular_paths(&mut self, dt: f32) {
        let mut paths = Vec::new();
        for instance in &self.instances {
            let rate = self
                .catalog
                .effect(instance.effect_id)
                .map(|e| e.circular_path_rate)
                .unwrap_or(0);
            if rate != 0 {
                paths.push((instance.id, instance.origin, rate));
            }
        }
        for (id, origin, rate) in paths {
            let angle = rate as f32 * TAU / 2048.0 * 20.0 * dt;
            let (sin, cos) = angle.sin_cos();
            for particle in self
                .particles
                .iter_mut()
                .filter(|p| p.alive && p.parent_effect == id)
            {
                let dx = particle.position[0] - origin[0];
                let dz = particle.position[2] - origin[2];
                particle.position[0] = origin[0] + dx * cos - dz * sin;
                particle.position[2] = origin[2] + dx * sin + dz * cos;
                let vx = particle.velocity[0];
                let vz = particle.velocity[2];
                particle.velocity[0] = vx * cos - vz * sin;
                particle.velocity[2] = vx * sin + vz * cos;
            }
        }
    }

    fn update_particle(
        &mut self, particle: &mut Particle, dt: f32,
        clip_lengths: &mut impl FnMut(&str) -> std::sync::Arc<[u32]>,
    ) -> bool {
        let Some(element) = self.catalog.element(particle.element_id).cloned() else {
            return false;
        };
        let effect = self.catalog.effect(particle.effect_id).cloned();

        if particle.mesh {
            let clocks = particle.clip_clocks.get_or_insert_with(|| {
                use ok_assets::kwd::art::ArtResourceType::{Mesh, AnimatingMesh};
                let name = particle.mesh_override.as_deref().or_else(|| {
                    let art = element.art_resource.as_ref()?;
                    matches!(art.r#type, Some(Mesh | AnimatingMesh)).then_some(art.name.as_str())
                });
                name.map_or_else(Vec::new, |name| clip_lengths(name).iter().copied()
                    .map(crate::effect_clip::ClipClock::new).collect())
            });
            for clock in clocks { clock.tick(dt); }
        }

        particle.scale.update(dt, (particle.life - particle.age).max(0.0));

        if particle.spin != [0.0, 0.0, 0.0] {
            particle.rotation = add(particle.rotation, mul(particle.spin, dt));
        }

        // Меш-элемент с нулевой скоростью в Java сразу выходит из
        // updateMovement; листовая частица всё равно получает гравитацию.
        let moves = !particle.landed
            && (!particle.mesh || !particle.is_zero_velocity());
        if moves {
            let pre_tick = particle.position;
            particle.position = add(particle.position, mul(particle.velocity, dt));

            // Водоворот: на первом тике после спавна не применяется.
            if particle.whirlpool_rate != 0 {
                if particle.whirl_initialized {
                    let rate = if particle.mesh {
                        particle.whirlpool_rate
                    } else {
                        particle.whirlpool_rate / 4
                    };
                    let dx = pre_tick[0] - particle.origin[0];
                    let dz = pre_tick[2] - particle.origin[2];
                    let delta = whirlpool_delta(rate, dx, dz, dt);
                    particle.position[0] += delta[0];
                    particle.position[2] += delta[2];
                }
                particle.whirl_initialized = true;
            }

            // Порт `EffectParticleEmitter`: листовые частицы (перья)
            // качаются синусоидой, пока не коснулись пола.
            if !particle.mesh
                && has_flag(particle.flags, effect_element_flag::DIRECTIONAL_FRICTION)
            {
                let elapsed = particle.age;
                let frequency = 1.0 + (particle.seed % 100) as f32 / 25.0;
                let direction =
                    ((particle.seed / 100) % 360) as f32 * std::f32::consts::PI / 180.0;
                let sway = (elapsed * frequency).sin()
                    * DIRECTIONAL_FRICTION_DRIFT_AMPLITUDE
                    * element.elasticity
                    * dt;
                particle.position[0] += sway * direction.cos();
                particle.position[2] += sway * direction.sin();
            }

            // Порт `applyFloorCollision`.
            if particle.position[1] < FLOOR_HEIGHT {
                if has_flag(particle.flags, effect_element_flag::DIRECTIONAL_FRICTION) {
                    // Прилипает, elasticity игнорируется.
                    particle.position[1] = FLOOR_HEIGHT;
                    particle.velocity = [0.0, 0.0, 0.0];
                    particle.landed = true;
                    if !particle.mesh {
                        particle.spin = [0.0, 0.0, 0.0];
                    }
                } else {
                    let e = element.elasticity;
                    particle.position[1] =
                        FLOOR_HEIGHT + (FLOOR_HEIGHT - particle.position[1]) * e;
                    particle.velocity[0] *= e;
                    particle.velocity[2] *= e;
                    particle.velocity[1] = -particle.velocity[1] * e;
                    particle.spin = [0.0, 0.0, 0.0];
                }
            }

            if particle.air_friction != 0.0 {
                let factor = (1.0 - 16.0 * particle.air_friction)
                    .max(0.0)
                    .powf(dt * 20.0);
                particle.velocity = mul(particle.velocity, factor);
            }
            if particle.mass != 0.0 {
                particle.velocity[1] -= particle.mass * GRAVITY_FACTOR * dt;
            }
        }

        particle.age += dt;
        // `AdditiveParticleColor.update(particle, justSpawned)`: нативные
        // генераторы обновляются на границах 50 мс; запоздавший апдейт
        // уменьшает жизнь на все прошедшие шаги, а RGB — только один раз.
        if particle.additive {
            // `(startlife - life) * 20`: возраст в шагах 50 мс.
            let step = (particle.age * 20.0 + 0.0001).floor() as i32;
            if step > particle.additive_step {
                let remaining = (particle.life * 20.0).round() as i32 - step;
                if particle.additive_fade
                    && remaining > 0
                    && particle.additive_channels[0]
                        .max(particle.additive_channels[1])
                        .max(particle.additive_channels[2])
                        >= remaining
                {
                    for channel in &mut particle.additive_channels {
                        *channel = *channel * (remaining - 1) / remaining;
                    }
                }
                particle.additive_step = step;
            }
        }
        if particle.age >= particle.life {
            if element.death_element_id != 0 {
                if element.death_element_id == element.effect_element_id {
                    if let Some(effect) = effect {
                        self.respawn_particle(particle, &effect, &element);
                    }
                } else if let Some(effect) = effect {
                    self.emit_element_burst(
                        &effect,
                        element.death_element_id,
                        particle.position,
                        false,
                        particle.owner_id,
                        particle.parent_effect,
                        false,
                        0,
                    );
                }
            }
            return false;
        }
        true
    }

    /// Снимок всех живых частиц. `element_id` -> `EffectCatalog::element`,
    /// откуда берётся `ArtResource`.
    pub fn render_data(&self) -> Vec<ParticleRenderData> {
        self.particles
            .iter()
            .chain(self.digit_particles.iter())
            .filter(|p| p.alive && !self.hidden_attachments.contains(&p.attachment_root.unwrap_or(p.parent_effect)))
            .map(|p| ParticleRenderData {
                element_id: p.element_id,
                mesh_override: p.mesh_override.clone(),
                position: p.position,
                velocity: p.velocity,
                rotation: p.rotation,
                size: p.scale.current,
                color: p.scaled_color(),
                age: p.age,
                mesh_poses: p.clip_clocks.as_deref().unwrap_or(&[]).iter().map(|c| (c.frames, c.pose)).collect(),
                life_fraction: p.life_fraction(),
                random_image: p.random_image,
                additive: p.additive,
                mesh: p.mesh,
                landed: p.landed,
            })
            .collect()
    }

    pub fn particle_count(&self) -> usize {
        self.particles.len() + self.digit_particles.len()
    }

    pub(crate) fn active_models(&self) -> impl Iterator<Item = EffectRenderData<'_>> {
        self.instances.iter().filter(|i| !self.hidden_attachments.contains(&i.attachment_root.unwrap_or(i.id))).filter_map(|i| Some(EffectRenderData {
            id: i.id,
            definition: self.catalog.effect(i.effect_id)?,
            origin: i.origin,
            position: i.model_position,
            scale: i.scale.current,
            yaw: i.yaw,
            age: (i.hp - i.hp_current).max(0.0),
            owner_id: i.owner_id,
        }))
    }

    pub fn effect_count(&self) -> usize {
        self.instances.len()
    }

    /// `effectNode.rotate(0, yaw, 0)`: повернуть эффект при постановке
    /// (сгенерированные эффекты несут `yaw` из события).
    pub fn set_instance_yaw(&mut self, instance_id: u64, yaw: f32) -> bool {
        match self.instances.iter_mut().find(|i| i.id == instance_id) {
            Some(instance) => {
                instance.yaw = yaw;
                true
            }
            None => false,
        }
    }

    /// Порт `VisualEffect.generateThroughoutLifetime`: включить для уже
    /// созданного эффекта дополнительную эмиссию его `generate_ids`.
    pub fn generate_throughout_lifetime(&mut self, instance_id: u64) -> bool {
        let Some(effect) = self
            .instances
            .iter()
            .find(|i| i.id == instance_id)
            .and_then(|i| self.catalog.effect(i.effect_id))
            .cloned()
        else {
            return false;
        };
        let steps = self.rng.next_int(effect.min_hp as i32, effect.max_hp as i32);
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == instance_id) {
            instance.generation_steps_remaining = steps;
            instance.generation_step_remainder = 0.0;
        }
        true
    }

    /// Trail entities live in the projectile's local coordinates in Java.
    /// Traverse active particles once irrespective of how many shots are flying.
    pub(crate) fn sync_attachments(
        &mut self,
        placement: &std::collections::HashMap<u64, ([f32; 3], bool)>,
        removed: &std::collections::HashSet<u64>,
    ) {
        if placement.is_empty() && removed.is_empty() {
            return;
        }
        self.hidden_attachments.retain(|id| !removed.contains(id));
        for (&id, &(_, visible)) in placement {
            if visible {
                self.hidden_attachments.remove(&id);
            } else {
                self.hidden_attachments.insert(id);
            }
        }
        let mut deltas = std::collections::HashMap::new();
        for (&id, &(position, _)) in placement {
            let previous = self.attachment_origins.insert(id, position)
                .or_else(|| self.instances.iter().find(|instance| instance.id == id)
                    .map(|instance| instance.origin));
            if let Some(previous) = previous {
                deltas.insert(id, std::array::from_fn(|i| position[i] - previous[i]));
            }
        }
        self.attachment_origins.retain(|id, _| !removed.contains(id));
        self.instances.retain_mut(|instance| {
            let root = instance.attachment_root.unwrap_or(instance.id);
            if let Some(&delta) = deltas.get(&root) {
                instance.origin = add(instance.origin, delta);
                instance.model_position = add(instance.model_position, delta);
            }
            !removed.contains(&root)
        });
        self.particles.retain_mut(|particle| {
            let root = particle.attachment_root.unwrap_or(particle.parent_effect);
            if let Some(&delta) = deltas.get(&root) {
                particle.origin = add(particle.origin, delta);
                particle.position = add(particle.position, delta);
            }
            !removed.contains(&root)
        });
    }

    /// Убрать всё (порт `clearActiveEffects`).
    pub fn clear(&mut self) {
        self.instances.clear();
        self.particles.clear();
        self.hidden_attachments.clear();
        self.attachment_origins.clear();
        self.pending_collections.clear();
    }
}

#[inline]
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn mul(a: [f32; 3], scale: f32) -> [f32; 3] {
    [a[0] * scale, a[1] * scale, a[2] * scale]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::art::{
        art_resource_flag, ArtResource, ArtResourceData, ArtResourceType,
    };

    #[test]
    fn attached_projectile_effect_follows_hides_and_detaches() {
        let mut catalog = EffectCatalog::new();
        catalog.insert_effect(Effect { effect_id: 8, min_hp: 10, max_hp: 10, ..Effect::default() });
        let mut effects = EffectSystem::new(catalog);
        let id = effects.spawn(8, [2.0, 3.0, 4.0], 3, false).unwrap();
        effects.sync_attachments(&[(id, ([7.0, 8.0, 9.0], true))].into(), &Default::default());
        assert_eq!(effects.active_models().next().unwrap().position, [7.0, 8.0, 9.0]);
        effects.sync_attachments(&[(id, ([7.0, 8.0, 10.0], false))].into(), &Default::default());
        assert!(effects.active_models().next().is_none());
        effects.sync_attachments(&[(id, ([7.0, 8.0, 11.0], true))].into(), &Default::default());
        assert_eq!(effects.active_models().next().unwrap().position, [7.0, 8.0, 11.0]);
        effects.sync_attachments(&Default::default(), &[id].into());
        assert_eq!(effects.effect_count(), 0);
    }

    #[test]
    fn authored_shot_trail_inherits_neutral_colour_not_the_projectile_owner() {
        use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
        let kwd = KwdFile {
            level: Some(LevelInfo::default()),
            map: Some(GameMap { width: 1, height: 1, tiles: vec![Tile {
                terrain_id: 1, player_id: 3, bridge: BridgeTerrainType::None, unknown: 0,
            }] }),
            terrain_tiles: Some([(1, ok_assets::kwd::terrain::Terrain {
                terrain_id: 1, ..Default::default()
            })].into()),
            ..KwdFile::default()
        };
        let world = ok_game::World::new(&kwd, &[3]).unwrap();
        let mut child = element(2);
        child.art_resource = Some(sprite_art(art_resource_flag::PLAYER_COLOURED));
        let mut effects = system_with(effect(1, &[2], 1), child, 18);
        let position = [0.0, 1.0, 0.0];
        let id = effects.spawn_shot_trail(&world, 1, position).unwrap();
        assert_eq!(effects.active_models().next().unwrap().owner_id, NEUTRAL_PLAYER_ID);
        assert_eq!(effects.render_data()[0].color, player_color(NEUTRAL_PLAYER_ID));
        assert_ne!(effects.render_data()[0].color, player_color(3));
        assert_eq!(effects.attachment_origins.get(&id), Some(&position));
        assert!(effects.instances[0].generation_steps_remaining > 0);
    }

    #[test]
    fn mesh_collection_emits_each_part_even_without_element_art() {
        let mut catalog = EffectCatalog::new();
        let mut group = sprite_art(0);
        group.r#type = Some(ArtResourceType::MeshCollection);
        group.name = "group".into();
        catalog.insert_effect(Effect {
            effect_id: 8, min_hp: 60, max_hp: 60, art_resource: Some(group),
            generate_ids: vec![3], ..Effect::default()
        });
        catalog.insert_element(EffectElement {
            effect_element_id: 3, death_element_id: 3, min_hp: 10, max_hp: 10, ..EffectElement::default()
        });
        let mut effects = EffectSystem::new(catalog);
        effects.spawn(8, [2.0, 3.0, 4.0], 3, false).unwrap();
        effects.prepare_mesh_collections(|name| {
            assert_eq!(name, "group");
            vec![("a".into(), [0.5, 1.0, 0.0]), ("b".into(), [0.0, 0.0, -1.0])]
        });
        let particles = effects.render_data();
        assert_eq!(particles.len(), 2);
        assert_eq!(particles[0].mesh_override.as_deref(), Some("a"));
        assert_eq!(particles[0].position, [2.5, 4.0, 4.0]);
        assert_eq!(particles[1].position, [2.0, 3.0, 3.0]);
        assert!(particles.iter().all(|p| p.mesh && p.size == 1.0));
        effects.prepare_mesh_collections(|_| panic!("no duplicate emission"));
        effects.update_with_mesh_clips(0.6, |_| std::sync::Arc::from([4u32]));
        let respawned = effects.render_data();
        assert_eq!(respawned.len(), 2);
        for (before, after) in particles.iter().zip(&respawned) {
            assert_eq!(after.mesh_override, before.mesh_override);
            assert_eq!(after.position, before.position);
            assert_eq!(after.age, 0.0);
            assert!(after.mesh_poses.is_empty());
        }
    }

    fn sprite_art(flags: u32) -> ArtResource {
        ArtResource {
            name: "sprite".to_string(),
            flags,
            type_raw: 1,
            r#type: Some(ArtResourceType::Sprite),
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

    #[allow(clippy::field_reassign_with_default)]
    fn element(id: u16) -> EffectElement {
        let mut element = EffectElement::default();
        element.effect_element_id = id;
        element.name = format!("element{id}");
        element.art_resource = Some(sprite_art(0));
        element.min_hp = 40;
        element.max_hp = 40;
        element.min_scale = 1.0;
        element.max_scale = 1.0;
        element
    }

    #[allow(clippy::field_reassign_with_default)]
    fn effect(id: u16, generate_ids: &[u16], per_turn: u8) -> Effect {
        let mut effect = Effect::default();
        effect.effect_id = id;
        effect.name = format!("effect{id}");
        effect.flags = effect_flag::GENERATE_EFFECT_ELEMENTS;
        effect.generation_type = 1; // DEFAULT
        effect.elements_per_turn = per_turn;
        effect.generate_ids = generate_ids.to_vec();
        effect.min_hp = 40;
        effect.max_hp = 40;
        effect.min_scale = 1.0;
        effect.max_scale = 1.0;
        effect
    }

    fn system_with(effect_def: Effect, element_def: EffectElement, seed: u64) -> EffectSystem {
        let mut catalog = EffectCatalog::new();
        catalog.insert_element(element_def);
        catalog.insert_effect(effect_def);
        EffectSystem::with_seed(catalog, seed)
    }

    fn xz_speed(v: [f32; 3]) -> f32 {
        (v[0] * v[0] + v[2] * v[2]).sqrt()
    }

    #[test]
    fn burst_spawns_elements_per_turn_particles() {
        let mut system = system_with(effect(10, &[1], 3), element(1), 7);
        assert!(system.spawn(10, [0.0, 5.0, 0.0], 3, false).is_some());
        assert_eq!(system.effect_count(), 1);
        assert_eq!(system.particle_count(), 3);
        let render = system.render_data();
        assert_eq!(render.len(), 3);
        assert!(render.iter().all(|p| p.element_id == 1));
        assert!(render.iter().all(|p| !p.mesh));
    }

    #[test]
    fn zero_or_missing_effect_does_nothing() {
        let mut system = system_with(effect(10, &[1], 1), element(1), 1);
        assert!(system.spawn(0, [0.0; 3], 1, false).is_none());
        assert!(system.spawn(99, [0.0; 3], 1, false).is_none());
        assert_eq!(system.particle_count(), 0);
    }

    #[test]
    fn gravity_pulls_sprite_particles_down() {
        let mut element = element(1);
        element.mass = 1.0;
        let mut system = system_with(effect(10, &[1], 1), element, 7);
        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        system.update(0.1);
        let render = system.render_data();
        assert_eq!(render.len(), 1);
        // v_y = -mass * GRAVITY_FACTOR * dt.
        assert!((render[0].velocity[1] + 2.5).abs() < 1e-4);
        assert!(render[0].position[1] > 9.0);
    }

    #[test]
    fn air_friction_damps_velocity() {
        let mut element = element(1);
        element.air_friction = 0.01;
        element.min_speed_xy = 10.0;
        element.max_speed_xy = 10.0;
        let mut system = system_with(effect(10, &[1], 1), element, 7);
        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        system.update(0.1);
        let render = system.render_data();
        let expected = 10.0 * (1.0f32 - 16.0 * 0.01).powf(2.0);
        assert!((xz_speed(render[0].velocity) - expected).abs() < 1e-4);
    }

    #[test]
    fn particle_expires_after_its_lifetime() {
        let mut element = element(1);
        element.min_hp = 20;
        element.max_hp = 20; // 1 s
        let mut system = system_with(effect(10, &[1], 1), element, 7);
        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        assert_eq!(system.particle_count(), 1);
        system.update(1.1);
        assert_eq!(system.particle_count(), 0);
    }

    #[test]
    fn element_shrink_and_expand_animate_scale() {
        let mut shrink = element(1);
        shrink.flags = effect_element_flag::SHRINK;
        shrink.min_scale = 0.5;
        shrink.max_scale = 1.0;
        shrink.min_hp = 20;
        shrink.max_hp = 20; // 1 s
        let mut system = system_with(effect(10, &[1], 1), shrink, 7);
        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        system.update(0.5);
        assert!((system.render_data()[0].size - 0.75).abs() < 1e-4);

        let mut expand = element(1);
        expand.flags = effect_element_flag::EXPAND;
        expand.min_scale = 0.5;
        expand.max_scale = 1.0;
        expand.min_hp = 20;
        expand.max_hp = 20;
        let mut system = system_with(effect(10, &[1], 1), expand, 7);
        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        system.update(0.5);
        assert!((system.render_data()[0].size - 0.75).abs() < 1e-4);
    }

    #[test]
    fn particle_bounces_off_floor_with_elasticity() {
        let mut element = element(1);
        element.min_speed_yz = -10.0;
        element.max_speed_yz = -10.0;
        element.elasticity = 0.5;
        let mut system = system_with(effect(10, &[1], 1), element, 7);
        system.spawn(10, [0.0, 1.05, 0.0], 3, false);
        system.update(0.1);
        let render = system.render_data();
        assert_eq!(render.len(), 1);
        assert!(render[0].position[1] > FLOOR_HEIGHT);
        assert!(render[0].velocity[1] > 0.0);
    }

    #[test]
    fn directional_friction_sticks_to_floor() {
        let mut element = element(1);
        element.flags = effect_element_flag::DIRECTIONAL_FRICTION;
        element.min_speed_yz = -10.0;
        element.max_speed_yz = -10.0;
        element.elasticity = 0.5;
        let mut system = system_with(effect(10, &[1], 1), element, 7);
        system.spawn(10, [0.0, 1.05, 0.0], 3, false);
        system.update(0.1);
        let render = system.render_data();
        assert_eq!(render.len(), 1);
        assert!((render[0].position[1] - FLOOR_HEIGHT).abs() < 1e-5);
        assert_eq!(render[0].velocity, [0.0, 0.0, 0.0]);
        assert!(render[0].landed);
    }

    #[test]
    fn death_element_is_spawned_on_expiry() {
        let mut first = element(1);
        first.min_hp = 20;
        first.max_hp = 20;
        first.death_element_id = 2;
        let second = element(2);
        let mut catalog = EffectCatalog::new();
        catalog.insert_element(first);
        catalog.insert_element(second);
        catalog.insert_effect(effect(10, &[1], 1));
        let mut system = EffectSystem::with_seed(catalog, 7);

        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        system.update(1.1);
        let render = system.render_data();
        assert_eq!(render.len(), 1);
        assert_eq!(render[0].element_id, 2);
    }

    #[test]
    fn self_death_respawns_same_element() {
        let mut element = element(1);
        element.min_hp = 20;
        element.max_hp = 20;
        element.death_element_id = 1;
        let mut system = system_with(effect(10, &[1], 1), element, 7);
        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        system.update(1.1);
        let render = system.render_data();
        assert_eq!(render.len(), 1);
        assert_eq!(render[0].element_id, 1);
        // Новая жизнь начинается с нуля.
        assert!(render[0].life_fraction < 0.2);
    }

    #[test]
    fn next_effect_is_chained_immediately() {
        let mut first = element(1);
        first.next_effect_id = 20;
        let second = element(2);
        let mut catalog = EffectCatalog::new();
        catalog.insert_element(first);
        catalog.insert_element(second);
        catalog.insert_effect(effect(10, &[1], 1));
        catalog.insert_effect(effect(20, &[2], 1));
        let mut system = EffectSystem::with_seed(catalog, 7);

        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        assert_eq!(system.effect_count(), 2);
    }

    #[test]
    fn generate_effects_flag_spawns_child_effects() {
        let mut parent = effect(10, &[20], 1);
        parent.flags = effect_flag::GENERATE_EFFECTS;
        parent.generation_type = 1;
        let mut catalog = EffectCatalog::new();
        catalog.insert_element(element(1));
        catalog.insert_effect(parent);
        catalog.insert_effect(effect(20, &[1], 1));
        let mut system = EffectSystem::with_seed(catalog, 7);

        system.spawn(10, [0.0, 10.0, 0.0], 3, false);
        assert_eq!(system.effect_count(), 2);
        // Дочерний эффект 20 — GENERATE_EFFECT_ELEMENTS, поэтому частица есть.
        assert_eq!(system.particle_count(), 1);
    }

    #[test]
    fn infinite_effect_restarts_at_end_of_life() {
        let mut parent = effect(10, &[1], 1);
        parent.min_hp = 20;
        parent.max_hp = 20;
        let mut system = system_with(parent, element(1), 7);
        system.spawn(10, [0.0, 10.0, 0.0], 3, true);
        system.update(1.1);
        assert_eq!(system.effect_count(), 1);
        assert!(system.particle_count() >= 1);
    }

    #[test]
    fn emit_over_lifetime_emits_one_batch_per_tick() {
        let parent = effect(10, &[1], 2); // max_hp=40 -> lifetime 0.2..2 s
        let mut element = element(1);
        element.max_hp = 40; // 2 s
        let mut system = system_with(parent, element, 7);
        system.spawn_with(10, [0.0, 10.0, 0.0], 3, false, true);
        assert_eq!(system.particle_count(), 0);
        system.update(EFFECT_TICK);
        assert_eq!(system.particle_count(), 2);
        system.update(EFFECT_TICK);
        assert_eq!(system.particle_count(), 4);
    }

    #[test]
    fn generate_throughout_lifetime_adds_particles() {
        let mut system = system_with(effect(10, &[1], 1), element(1), 7);
        let id = system.spawn(10, [0.0, 10.0, 0.0], 3, false).unwrap();
        assert_eq!(system.particle_count(), 1);
        assert!(system.generate_throughout_lifetime(id));
        system.update(GENERATION_STEP);
        assert!(system.particle_count() >= 2);
    }

    #[test]
    fn circular_path_rotates_particles_around_origin() {
        let mut parent = effect(10, &[1], 1);
        parent.generation_type = 4; // CUBE_GEN
        parent.inner_origin_range = 0;
        parent.outer_origin_range = 4096; // radius 0..23
        parent.circular_path_rate = 512; // ~90° за 0.1 с
        let mut system = system_with(parent, element(1), 7);
        system.spawn(10, [10.0, 10.0, 10.0], 3, false);
        let before = system.render_data()[0].position;
        let radius_before =
            ((before[0] - 10.0).powi(2) + (before[2] - 10.0).powi(2)).sqrt();
        system.update(0.1);
        let after = system.render_data()[0].position;
        let radius_after =
            ((after[0] - 10.0).powi(2) + (after[2] - 10.0).powi(2)).sqrt();
        assert!((radius_before - radius_after).abs() < 1e-3);
    }

    #[test]
    fn whirlpool_delta_turns_positive_rate_counter_clockwise() {
        let delta = whirlpool_delta(10, 1.0, 0.0, 0.05);
        assert!(delta[2] > 0.0);
        assert!(delta[0].abs() < 1e-3);
        assert_eq!(whirlpool_delta(0, 1.0, 0.0, 0.05), [0.0, 0.0, 0.0]);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn random_origin_offset_stays_in_annulus_and_height_band() {
        let mut effect = Effect::default();
        effect.inner_origin_range = 0;
        effect.outer_origin_range = 4096;
        effect.lower_height_limit = -100;
        effect.upper_height_limit = 100;
        let mut rng = Rng::new(1);
        for _ in 0..50 {
            let offset = random_origin_offset(&effect, &mut rng);
            let radius = (offset[0] * offset[0] + offset[2] * offset[2]).sqrt();
            assert!(radius <= 23.0001);
            assert!(offset[1] >= -100.0 * 16.0 / 4096.0 - 1e-5);
            assert!(offset[1] <= 100.0 * 16.0 / 4096.0 + 1e-5);
        }
    }

    #[test]
    fn player_colours_match_java_table() {
        assert_eq!(player_rgb(2), [255, 255, 255]);
        assert_eq!(player_rgb(3), [230, 50, 50]);
        // Вне диапазона — слот 1.
        assert_eq!(player_rgb(99), [191, 213, 224]);
    }

    #[test]
    fn player_coloured_element_takes_owner_colour() {
        let mut element = element(1);
        element.color.red = 0;
        element.color.green = 0;
        element.color.blue = 0;
        element.art_resource = Some(sprite_art(art_resource_flag::PLAYER_COLOURED));
        assert_eq!(element_color(&element, 3), player_color(3));
    }

    #[test]
    fn gold_value_spawns_one_particle_per_digit() {
        let mut catalog = EffectCatalog::new();
        for digit in 0..=9u16 {
            let mut element = element(100 + digit);
            element.name = format!("InGameDigit{digit}");
            catalog.insert_element(element);
        }
        let mut system = EffectSystem::with_seed(catalog, 3);
        system.spawn_gold_value(125, [4.0, 1.0, 6.0], [1.0, 0.0, 0.0]);
        let render = system.render_data();
        assert_eq!(render.len(), 3);
        assert_eq!(
            render.iter().map(|p| p.element_id).collect::<Vec<_>>(),
            vec![101, 102, 105]
        );
        // Ряд по X: центр цифры 2 в 0, по краям ±size*1.6.
        let xs: Vec<f32> = render.iter().map(|p| p.position[0]).collect();
        assert!(xs[0] < xs[1] && xs[1] < xs[2]);
        assert!((xs[1] - 4.0).abs() < f32::EPSILON);
        // Цифры гаснут вместе с жизнью (min_hp 40 -> 2 с).
        system.update(1.0);
        assert_eq!(system.particle_count(), 3);
        system.update(1.5);
        assert_eq!(system.particle_count(), 0);
    }
}







