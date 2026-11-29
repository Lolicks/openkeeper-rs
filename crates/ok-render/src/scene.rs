//! Сцена мира: геометрия тайлов с UV, камера, цикл winit, текстуры.
//!
//! Порт (этап 1) `toniarts.openkeeper.view.map.MapViewController`.
//! Платформенный рендер — Direct3D 9 (`d3d9`); шов под другие бэкенды.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::d3d9;
use crate::mesh_cache::{MeshCache, MeshData};
use crate::tex_cache::TextureCache;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

/// Приложение мира.
struct App {
    kwd: Arc<KwdFile>,
    dk2_root: std::path::PathBuf,
    textures: Option<TextureCache>,
    meshes: Option<MeshCache>,
    renderer: Option<d3d9::Renderer>,
    window: Option<Window>,
    scene: Option<Scene>,
    camera: Camera,
    pressed: HashSet<PhysicalKey>,
    start: Instant,
    shot: Option<(String, f32)>,
    shot_taken: bool,
    last_frame: Instant,
    world: Option<ok_game::World>,
}

/// Вершина: XYZ + цвет + UV (D3DFVF_XYZ | D3DFVF_DIFFUSE | D3DFVF_TEX1).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// 0xAARRGGBB.
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// 0xAARRGGBB.
pub fn argb(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// Камера (порт PlayerCamera, этап 1: ортографическая сверху).
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    /// Половина ширины обзора в тайлах (зум).
    pub zoom: f32,
    /// Наклон камеры (радианы, 0 = сверху).
    pub tilt: f32,
}

/// Геометрия сцены: вершины тайлов с UV, батчи по текстуре.
pub struct Scene {
    pub vertices: Vec<Vertex>,
    /// (имя текстуры или None для плоских цветов, старт, длина в вершинах)
    pub batches: Vec<(Option<String>, usize, usize)>,
}

/// Цвета игроков (приближение; точная палитра DK2 — отдельным этапом).
fn player_color(player_id: u8) -> [u8; 3] {
    match player_id {
        0 => [255, 255, 255],  // Hero/Good
        1 => [40, 90, 230],    // Keeper 1 — синий
        2 => [230, 50, 40],    // Keeper 2 — красный
        3 => [50, 220, 60],    // Keeper 3 — зелёный
        4 => [240, 230, 50],   // Keeper 4 — жёлтый
        _ => [150, 150, 150],  // Нейтральный
    }
}

/// Базовый цвет terrain из данных (terrain_light).
fn terrain_color(terrain: &ok_assets::kwd::terrain::Terrain) -> [u8; 3] {
    let l = &terrain.terrain_light;
    let max = (l.red.max(l.green).max(l.blue)).max(1) as f32;
    let f = |v: u8| -> u8 { ((v as f32 / max * 0.8 + 0.15).min(1.0) * 255.0) as u8 };
    [f(l.red), f(l.green), f(l.blue)]
}

/// Построение сцены: квады с UV, батчи по текстуре terrain
/// (complete_resource/top_resource + "MM0", как ConvertTextures).
fn build_scene(
    world: &ok_game::World,
    kwd: &KwdFile,
    textures: Option<&TextureCache>,
    meshes: Option<&mut MeshCache>,
) -> Scene {
    // Преразрешение мешей по ресурсам terrain (один раз на имя)
    // (меш верхней поверхности, меш боковой стены) по terrain id
    let mut resolved: HashMap<u8, (Option<MeshData>, Option<MeshData>)> = HashMap::new();
    if let Some(meshes) = meshes {
        for tile in &world.tiles {
            let tid = tile.terrain_id;
            if resolved.contains_key(&tid) {
                continue;
            }
            let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&tid)) else {
                continue;
            };
            // Порт handleTop/handleSide: solid -> top + side, иначе -> complete
            if terrain.has_flag(terrain_flag::SOLID) {
                let top = terrain
                    .top_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .map(|m| m.clone());
                let side = terrain
                    .side_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .map(|m| m.clone());
                resolved.insert(tid, (top, side));
            } else {
                let floor = terrain
                    .complete_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .map(|m| m.clone());
                resolved.insert(tid, (floor, None));
            }
        }
    }

    let mut groups: Vec<(Option<String>, Vec<Vertex>)> = Vec::new();
    let mut index_by_key: std::collections::HashMap<String, usize> = Default::default();

    for tile in &world.tiles {
        let Some(terrain) = kwd
            .terrain_tiles
            .as_ref()
            .and_then(|t| t.get(&tile.terrain_id))
        else {
            continue;
        };

        let cx = tile.x as f32 - world.width as f32 / 2.0 + 0.5;
        let cy = tile.y as f32 - world.height as f32 / 2.0 + 0.5;

        let is_solid = terrain.has_flag(terrain_flag::SOLID);
        let is_room = terrain.has_flag(terrain_flag::ROOM);
        let base = terrain_color(terrain);
        let owner = player_color(tile.owner_id);

        let mix = if is_room
            || (!is_solid && tile.owner_id > 0 && tile.owner_id != ok_game::world::NEUTRAL_PLAYER_ID)
        {
            0.55
        } else {
            0.0
        };
        let blend = |a: u8, b: u8| -> u8 {
            let f = mix;
            (a as f32 * (1.0 - f) + b as f32 * f).min(255.0) as u8
        };
        let color = argb(
            blend(base[0], owner[0]),
            blend(base[1], owner[1]),
            blend(base[2], owner[2]),
            255,
        );

        // Меш terrain: группы по текстурам с переносом/поворотом на тайл
        let (floor_mesh, side_mesh) = resolved
            .get(&tile.terrain_id)
            .cloned()
            .unwrap_or((None, None));

        // Выбор меша: solid -> top (+стороны), иначе -> complete (пол)
        let mut mesh_passes: Vec<(&MeshData, f32)> = Vec::new();
        if is_solid {
            if let Some(m) = &floor_mesh {
                mesh_passes.push((m, 0.0)); // верх без поворота
            }
        } else if let Some(m) = &floor_mesh {
            mesh_passes.push((m, 0.0));
        }

        // Порт handleSide: стороны solid-тайла к открытым соседям
        if is_solid {
            if let Some(side) = &side_mesh {
                const DIRS: [(i32, i32, f32); 4] = [
                    (0, -1, 0.0),                  // NORTH
                    (1, 0, -std::f32::consts::FRAC_PI_2), // EAST
                    (0, 1, std::f32::consts::PI),  // SOUTH
                    (-1, 0, std::f32::consts::FRAC_PI_2), // WEST
                ];
                for (dx, dy, angle) in DIRS {
                    let nx = tile.x as i32 + dx;
                    let ny = tile.y as i32 + dy;
                    // Вне карты стена ставится (граница мира)
                    let neighbor_solid = {
                        let in_bounds = nx >= 0
                            && ny >= 0
                            && (nx as u16) < world.width
                            && (ny as u16) < world.height;
                        if !in_bounds {
                            false
                        } else {
                            world
                                .tile(nx as u16, ny as u16)
                                .and_then(|t| {
                                    kwd.terrain_tiles.as_ref().and_then(|tt| tt.get(&t.terrain_id))
                                })
                                .map(|t| t.has_flag(terrain_flag::SOLID))
                                .unwrap_or(false)
                        }
                    };
                    if neighbor_solid {
                        continue;
                    }
                    mesh_passes.push((side, angle));
                }
            }
        }

        for (mesh, rotation) in &mesh_passes {
            let (sin_a, cos_a) = rotation.sin_cos();
            for group in &mesh.groups {
                // Текстура группы должна быть в кеше EngineTextures
                let tex_name = match &group.texture {
                    Some(t) if textures.map(|c| c.has(t)).unwrap_or(false) => Some(t.clone()),
                    _ => None,
                };
                // Текстурные тайлы: белый diffuse (MODULATE затемнил бы текстуру);
                // оттенок владельца добавляется на этапе света
                let tile_color = if tex_name.is_some() {
                    argb(255, 255, 255, 255)
                } else {
                    color
                };
                let key = tex_name.clone().unwrap_or_default();
                let group_idx = *index_by_key.entry(key).or_insert_with(|| {
                    groups.push((tex_name, Vec::new()));
                    groups.len() - 1
                });
                let verts = &mut groups[group_idx].1;

                // Развёртка треугольников: поворот вокруг Z + перенос на тайл
                for idx in &group.indices {
                    let i = *idx as usize;
                    let Some(p) = group.positions.get(i) else { continue };
                    let uv = group.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                    let (rx, ry) = if *rotation != 0.0 {
                        (p[0] * cos_a - p[1] * sin_a, p[0] * sin_a + p[1] * cos_a)
                    } else {
                        (p[0], p[1])
                    };
                    verts.push(Vertex {
                        x: rx + cx,
                        y: ry + cy,
                        z: p[2],
                        color: tile_color,
                        u: uv[0],
                        v: uv[1],
                    });
                }
            }
        }

        // Фолбэк: плоский квад только если мешей нет совсем
        if mesh_passes.is_empty() {
            let z = if is_solid { 0.35 } else { 0.0 };
            let key = String::default();
            let group_idx = *index_by_key.entry(key).or_insert_with(|| {
                groups.push((None, Vec::new()));
                groups.len() - 1
            });
            let verts = &mut groups[group_idx].1;

            let (x0, x1) = (cx - 0.5, cx + 0.5);
            let (y0, y1) = (cy - 0.5, cy + 0.5);
            verts.extend([
                Vertex { x: x0, y: y0, z, color, u: 0.0, v: 0.0 },
                Vertex { x: x1, y: y1, z, color, u: 1.0, v: 1.0 },
                Vertex { x: x1, y: y0, z, color, u: 1.0, v: 0.0 },
                Vertex { x: x0, y: y0, z, color, u: 0.0, v: 0.0 },
                Vertex { x: x0, y: y1, z, color, u: 0.0, v: 1.0 },
                Vertex { x: x1, y: y1, z, color, u: 1.0, v: 1.0 },
            ]);
        }

        // Фолбэк: плоский квад (нет меша/текстуры)
        let z = if is_solid { 0.35 } else { 0.0 };
        let key = String::default();
        let group_idx = *index_by_key.entry(key.clone()).or_insert_with(|| {
            groups.push((None, Vec::new()));
            groups.len() - 1
        });
        let verts = &mut groups[group_idx].1;

        let (x0, x1) = (cx - 0.5, cx + 0.5);
        let (y0, y1) = (cy - 0.5, cy + 0.5);
        verts.extend([
            Vertex { x: x0, y: y0, z, color, u: 0.0, v: 0.0 },
            Vertex { x: x1, y: y1, z, color, u: 1.0, v: 1.0 },
            Vertex { x: x1, y: y0, z, color, u: 1.0, v: 0.0 },
            Vertex { x: x0, y: y0, z, color, u: 0.0, v: 0.0 },
            Vertex { x: x0, y: y1, z, color, u: 0.0, v: 1.0 },
            Vertex { x: x1, y: y1, z, color, u: 1.0, v: 1.0 },
        ]);
    }

    let mut vertices = Vec::new();
    let mut batches = Vec::new();
    for (tex, mut verts) in groups {
        let start = vertices.len();
        let count = verts.len();
        vertices.append(&mut verts);
        batches.push((tex, start, count));
    }
    Scene { vertices, batches }
}


impl App {
    fn rebuild_scene(&mut self) {
        if let Some(world) = &self.world {
            let scene = build_scene(world, &self.kwd, self.textures.as_ref(), self.meshes.as_mut());
            self.scene = Some(scene);
            // Новая сцена — заново зальётся в буфер
            if let Some(r) = &mut self.renderer {
                r.invalidate_scene();
            }
        }
    }

    fn init_renderer(&mut self, window: &Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let size = window.inner_size();
        let handle = match window.window_handle() {
            Ok(h) => h,
            Err(e) => {
                log::error!("нет дескриптора окна: {e}");
                return;
            }
        };
        let hwnd = match handle.as_raw() {
            RawWindowHandle::Win32(w) => windows::Win32::Foundation::HWND(
                w.hwnd.get() as *mut core::ffi::c_void,
            ),
            _ => {
                log::error!("платформа окна не Win32");
                return;
            }
        };
        match d3d9::Renderer::new(hwnd, size.width.max(1), size.height.max(1)) {
            Ok(r) => {
                log::warn!("D3D9 адаптер: {}", d3d9::adapter_info());
                self.renderer = Some(r);
                // Сцена зальётся на первом RedrawRequested (окно уже показано)
            }
            Err(e) => {
                log::error!("D3D9 init: {e}");
            }
        }
        let _ = window.request_redraw();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let attrs = Window::default_attributes()
            .with_title("OpenKeeper-rs")
            .with_inner_size(winit::dpi::LogicalSize::new(960.0, 600.0));
        match event_loop.create_window(attrs) {
            Ok(window) => {
                self.window = Some(window);
                // Текстурный кеш (runtime-версия AssetsConverter.TEXTURES)
                match TextureCache::open(&self.dk2_root) {
                    Ok(t) => {
                        log::warn!("TextureCache: {} текстур", t.len());
                        self.textures = Some(t);
                    }
                    Err(e) => log::warn!("TextureCache недоступен: {e}"),
                }
                match MeshCache::open(&self.dk2_root.join("Data").join("Meshes.WAD")) {
                    Ok(m) => self.meshes = Some(m),
                    Err(e) => log::warn!("MeshCache недоступен: {e}"),
                }
                // Мир из kwd (порт new MapData + loadRooms)
                let player_ids: Vec<u8> = self
                    .kwd
                    .players
                    .as_ref()
                    .map(|p| p.keys().copied().collect())
                    .unwrap_or_default();
                self.world = ok_game::World::new(&self.kwd, &player_ids);
                self.camera = Camera {
                    x: 0.0,
                    y: 0.0,
                    zoom: 13.0,
                    tilt: 0.85, // ~40° — как DK2
                };
                self.rebuild_scene();
                if let Some(w) = self.window.take() {
                    self.init_renderer(&w);
                    self.window = Some(w);
                }
            }
            Err(e) => {
                log::error!("create_window: {e}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    self.pressed.insert(event.physical_key);
                    if event.physical_key == PhysicalKey::Code(KeyCode::Escape) {
                        event_loop.exit();
                    }
                } else {
                    self.pressed.remove(&event.physical_key);
                }
            }
            WindowEvent::Resized(_size) => {
                // DeviceReset — этап 2
            }
            WindowEvent::RedrawRequested => {
                self.frame(event_loop);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

impl App {
    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let t = (now - self.start).as_secs_f32();
        let dt = (now - self.last_frame).as_secs_f32().min(0.25);
        self.last_frame = now;

        // Панорамирование (порт PlayerCameraState, этап 1)
        let speed = self.camera.zoom * 1.2;
        let mut dx = 0.0f32;
        let mut dy = 0.0f32;
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyW))
            || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowUp))
        {
            dy += 1.0;
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyS))
            || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowDown))
        {
            dy -= 1.0;
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyA))
            || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowLeft))
        {
            dx -= 1.0;
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyD))
            || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowRight))
        {
            dx += 1.0;
        }
        self.camera.x += dx * speed * dt;
        self.camera.y += dy * speed * dt;
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::PageUp)) {
            self.camera.zoom = (self.camera.zoom * 0.95).max(4.0);
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::PageDown)) {
            self.camera.zoom = (self.camera.zoom * 1.05).min(200.0);
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::Insert)) {
            self.camera.tilt = (self.camera.tilt - 0.02).max(0.0);
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::Delete)) {
            self.camera.tilt = (self.camera.tilt + 0.02).min(1.5);
        }

        if let (Some(r), Some(scene)) = (&mut self.renderer, &self.scene) {
            if !r.scene_uploaded {
                // Повторяем до успеха (старые драйверы отказывают до показа окна)
                if let Err(e) = r.upload_scene(scene) {
                    log::warn!("upload retry: {e}");
                }
            }
            if let Err(e) =
                r.render_frame(&self.camera, scene, self.textures.as_ref(), [0.05, 0.15, 0.05, 1.0])
            {
                log::error!("render_frame: {e}");
            }

            // Автоскриншот (автономная проверка)
            if let Some((path, delay)) = &self.shot {
                if !self.shot_taken && t >= *delay {
                    self.shot_taken = true;
                    log::info!("Автоскриншот -> {path}");
                    match r.screenshot_rgba() {
                        Ok((w, h, rgba)) => {
                            if let Err(e) = save_png(path.as_ref(), w, h, &rgba) {
                                log::error!("save_png: {e}");
                            }
                        }
                        Err(e) => log::error!("screenshot: {e}"),
                    }
                }
                if self.shot_taken && t >= delay + 2.0 {
                    event_loop.exit();
                }
            }
        }
    }
}

/// Сохранение RGBA в PNG.
pub fn save_png(
    path: &std::path::Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::BufWriter;
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    Ok(())
}

/// Запуск сцены мира.
pub fn run(kwd: Arc<KwdFile>, dk2_root: std::path::PathBuf, shot: Option<(String, f32)>) {
    let event_loop = EventLoop::new().expect("event loop");
    let mut app = App {
        kwd,
        dk2_root,
        textures: None,
        meshes: None,
        shot,
        renderer: None,
        window: None,
        scene: None,
        camera: Camera { x: 0.0, y: 0.0, zoom: 13.0, tilt: 0.85 },
        pressed: HashSet::new(),
        start: Instant::now(),
        shot_taken: false,
        last_frame: Instant::now(),
        world: None,
    };
    event_loop.run_app(&mut app).expect("run_app");
}
