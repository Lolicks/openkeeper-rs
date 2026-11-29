//! Сцена мира: геометрия тайлов, камера, цикл winit.
//!
//! Порт (этап 1) `toniarts.openkeeper.view.map.MapViewController`:
//! карта тайлов цветами terrain и владельцев; геометрия из KMF — следующий
//! этап. Платформенный рендер — Direct3D 9 (`d3d9`).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::d3d9;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

#[cfg(windows)]
use crate::d3d9::{argb, Vertex};

/// Приложение мира.
struct App {
    kwd: Arc<KwdFile>,
    shot: Option<(String, f32)>,
    /// Создано окно и инициализирован рендер.
    renderer: Option<crate::d3d9::Renderer>,
    window: Option<Window>,
    scene: Option<Scene>,
    camera: Camera,
    pressed: HashSet<PhysicalKey>,
    start: Instant,
    shot_taken: bool,
    last_frame: Instant,
    /// Мировые часы (сек) — логика тикается в основном потоке (этап 2 —
    /// потоки GameLoopManager).
    world: Option<ok_game::World>,
}

/// Камера (порт PlayerCamera, этап 1: ортографическая сверху).
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    /// Половина ширины обзора в тайлах (зум).
    pub zoom: f32,
}

/// Геометрия сцены: вершины тайлов (обновляется при изменении мира).
pub struct Scene {
    #[cfg(windows)]
    pub vertices: Vec<Vertex>,
    /// Метка времени последней перестройки.
    pub dirty_epoch: u64,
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
    let f = |v: u8| -> u8 {
        ((v as f32 / max * 0.8 + 0.15).min(1.0) * 255.0) as u8
    };
    [f(l.red), f(l.green), f(l.blue)]
}

/// Построение вершин карты из мира (порт этапа MapViewController.buildTiles).
fn build_scene_vertices(world: &ok_game::World, kwd: &KwdFile) -> Vec<Vertex> {
        let mut v = Vec::with_capacity(world.tiles.len() * 6);
        for tile in &world.tiles {
            let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&tile.terrain_id)) else {
                continue;
            };

            let cx = tile.x as f32 - world.width as f32 / 2.0 + 0.5;
            let cy = tile.y as f32 - world.height as f32 / 2.0 + 0.5;

            let is_solid = terrain.has_flag(terrain_flag::SOLID);
            let is_room = terrain.has_flag(terrain_flag::ROOM);
            let base = terrain_color(terrain);
            let owner = player_color(tile.owner_id);
            let water = terrain.has_flag(terrain_flag::WATER);
            let lava = terrain.has_flag(terrain_flag::LAVA);

            // Цвет: base с оттенком владельца на ownable поверхностях
            let mix = if is_room
                || (!is_solid
                    && tile.owner_id > 0
                    && tile.owner_id != ok_game::world::NEUTRAL_PLAYER_ID)
            {
                0.55
            } else {
                0.0
            };
            let blend = |a: u8, b: u8| -> u8 {
                let f = mix;
                (a as f32 * (1.0 - f) + b as f32 * f).min(255.0) as u8
            };
            let color = argb(blend(base[0], owner[0]), blend(base[1], owner[1]), blend(base[2], owner[2]), 255);

            let z = if is_solid {
                0.35 // стены чуть ближе к камере
            } else if water || lava {
                0.1
            } else {
                0.0
            };

            // Квад: два треугольника (6 вершин), LH-порядок по часовой
            let (x0, x1) = (cx - 0.5, cx + 0.5);
            let (y0, y1) = (cy - 0.5, cy + 0.5);
            v.extend([
                Vertex { x: x0, y: y0, z, color },
                Vertex { x: x1, y: y1, z, color },
                Vertex { x: x1, y: y0, z, color },
                Vertex { x: x0, y: y0, z, color },
                Vertex { x: x0, y: y1, z, color },
                Vertex { x: x1, y: y1, z, color },
            ]);
        }
        v
}

impl App {
    fn rebuild_scene(&mut self) {
        if let Some(world) = &self.world {
            let vertices = build_scene_vertices(world, &self.kwd);
            self.scene = Some(Scene {
                vertices,
                dirty_epoch: 0,
            });
        }
    }

    #[cfg(windows)]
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
                // Сцена зальётся на первом RedrawRequested (окно уже показано —
                // старые драйверы Intel не принимают буферы до показа окна)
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
                    zoom: 32.0,
                };
                self.rebuild_scene();
                #[cfg(windows)]
                {
                    // Окно уже создано; рендер инициализируем по клону HWND
                    if let Some(w) = self.window.take() {
                        self.init_renderer(&w);
                        self.window = Some(w);
                    }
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
            #[cfg(windows)]
            WindowEvent::Resized(size) => {
                // Перестройка сцены под новый размер (DeviceReset — на этапе 2)
                if let (Some(r), Some(scene)) = (&mut self.renderer, &self.scene) {
                    let _ = r.upload_scene(scene);
                }
                let _ = size;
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
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyW)) || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowUp)) {
            dy += 1.0;
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyS)) || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowDown)) {
            dy -= 1.0;
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyA)) || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowLeft)) {
            dx -= 1.0;
        }
        if self.pressed.contains(&PhysicalKey::Code(KeyCode::KeyD)) || self.pressed.contains(&PhysicalKey::Code(KeyCode::ArrowRight)) {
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

        if let (Some(r), Some(scene)) = (&mut self.renderer, &self.scene) {
            if !r.scene_uploaded {
                // Повторяем до успеха: старые драйверы могут отказывать до
                // показа окна; на успехе логируем один раз
                if let Err(e) = r.upload_scene(scene) {
                    log::warn!("upload retry: {e}");
                }
            }
            if let Err(e) = r.render_frame(&self.camera, [0.05, 0.15, 0.05, 1.0]) {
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
pub fn save_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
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
pub fn run(kwd: Arc<KwdFile>, shot: Option<(String, f32)>) {
    let event_loop = EventLoop::new().expect("event loop");
    let mut app = App {
        kwd,
        shot,
        renderer: None,
        window: None,
        scene: None,
        camera: Camera { x: 0.0, y: 0.0, zoom: 32.0 },
        pressed: HashSet::new(),
        start: Instant::now(),
        shot_taken: false,
        last_frame: Instant::now(),
        world: None,
    };
    event_loop.run_app(&mut app).expect("run_app");
}
