//! Главное меню DK2: собственный winit-цикл и D3D9-окно.
//!
//! Порт `toniarts.openkeeper.game.state.MainMenuState` (экран `start`):
//! оригинальный логотип `Logo.png`, тексты `Text.str` (`menu.71`, `menu.72`,
//! `menu.1675`, `menu.94`, `menu.73`, `menu.28`), стиль `menuText`
//! (Frontend28, цвет `#bbbcbb` из XML) и подпись «Open Source Edition».
//! Фон чёрный: 3D-фронтенд подключается позже.
//!
//! Разметка — встроенный `assets/Interface/MainMenu.xml` из Java-эталона,
//! раскладка и команды отрисовки — `ok_ui`, вершины и D3D-текстуры —
//! `ui_draw` + [`crate::d3d9::Renderer::render_frame_with_ui`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use ok_assets::font::FontAsset;
use ok_ui::{DrawCommand, DrawKind, UiDocument, UiNode};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::cursor::{CursorKind, CursorManager};
use crate::d3d9::{self, CursorDraw};
use crate::menu_assets::MenuAssets;
use crate::player_camera::{CameraPreset, PlayerCamera};
use crate::scene::Scene;
use crate::tex_cache::TextureCache;

/// Встроенная разметка Java-эталона (OpenKeeper Nifty).
const MAIN_MENU_XML: &str =
    include_str!("../../../vendor/OpenKeeper/assets/Interface/MainMenu.xml");
/// Имя текстуры из `<image filename="..."/>` в `MainMenu.xml`.
const LOGO_TEXTURE: &str = "Textures/Logo.png";
/// Чёрный фон (3D-фронтенд позже).
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Запуск главного меню. Ошибки загрузки логируются, окно не открывается.
pub fn run(dk2_root: PathBuf) {
    let assets = match MenuAssets::load(&dk2_root) {
        Ok(assets) => assets,
        Err(error) => {
            log::error!("меню: ассеты не загружены: {error}");
            eprintln!("Не удалось загрузить ассеты меню: {error}");
            return;
        }
    };
    let mut doc = match UiDocument::parse(MAIN_MENU_XML) {
        Ok(doc) => doc,
        Err(error) => {
            log::error!("меню: MainMenu.xml: {error}");
            return;
        }
    };
    if doc.screen("start").is_none() {
        log::error!("меню: в MainMenu.xml нет экрана start");
        return;
    }
    apply_texts(&mut doc, &assets.texts);

    // Оригинальные EngineTextures нужны только для команд-картинок; логотип
    // кладём в кеш вручную (он лежит в Data/FrontEnd.WAD).
    let textures = match TextureCache::open(&dk2_root) {
        Ok(textures) => textures,
        Err(error) => {
            log::warn!("меню: EngineTextures недоступен: {error}");
            TextureCache::empty()
        }
    };
    if let Some((width, height, pixels)) = &assets.logo {
        textures.put(LOGO_TEXTURE, *width, *height, logo_argb(pixels));
    }

    let fonts: Vec<FontAsset> = assets
        .fonts
        .iter()
        .map(|(_, font)| font.clone())
        .collect();

    let event_loop = EventLoop::new().expect("event loop");
    let mut app = MenuApp {
        window: None,
        renderer: None,
        doc,
        screen: "start".to_string(),
        fonts,
        textures,
        cursors: CursorManager::new(&dk2_root),
        cursor: None,
        hovered: None,
        camera: PlayerCamera::new(CameraPreset::default(), [1.0, 1.0]),
        scene: Scene {
            vertices: Vec::new(),
            batches: Vec::new(),
            has_animations: false,
            static_vertex_count: 0,
        },
        start: Instant::now(),
    };
    event_loop.run_app(&mut app).expect("run_app");
}

struct MenuApp {
    window: Option<Window>,
    renderer: Option<d3d9::Renderer>,
    doc: UiDocument,
    /// Id текущего экрана (`start`, `singlePlayer`, ...).
    screen: String,
    fonts: Vec<FontAsset>,
    textures: TextureCache,
    cursors: CursorManager,
    cursor: Option<PhysicalPosition<f64>>,
    /// Действие (`goToScreen(...)`) под указателем — порт hover.
    hovered: Option<String>,
    camera: PlayerCamera,
    /// Пустая сцена: рисуется только UI на чёрном фоне.
    scene: Scene,
    start: Instant,
}

impl MenuApp {
    fn init_renderer(&mut self) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        let handle = match window.window_handle() {
            Ok(handle) => handle,
            Err(error) => {
                log::error!("меню: нет дескриптора окна: {error}");
                return;
            }
        };
        let hwnd = match handle.as_raw() {
            RawWindowHandle::Win32(w) => windows::Win32::Foundation::HWND(
                w.hwnd.get() as *mut core::ffi::c_void,
            ),
            _ => {
                log::error!("меню: платформа окна не Win32");
                return;
            }
        };
        match d3d9::Renderer::new(hwnd, size.width.max(1), size.height.max(1)) {
            Ok(mut renderer) => {
                renderer.set_hud_enabled(false);
                log::warn!("D3D9 адаптер: {}", d3d9::adapter_info());
                self.renderer = Some(renderer);
            }
            Err(error) => log::error!("меню: D3D9 init: {error}"),
        }
        window.request_redraw();
    }

    /// Пересчитать действие под указателем и залогировать смену hover.
    fn update_hover(&mut self) {
        let Some(position) = self.cursor else {
            self.hovered = None;
            return;
        };
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let next = self.doc.screen(&self.screen).and_then(|screen| {
            screen.layout(size.width as f32, size.height as f32);
            screen.hit(position.x as f32, position.y as f32)
        });
        if next != self.hovered {
            if let Some(action) = &next {
                log::debug!("меню: hover {action}");
            }
            self.hovered = next;
        }
    }

    fn click(&mut self, event_loop: &ActiveEventLoop) {
        let Some(position) = self.cursor else { return };
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let action = self.doc.screen(&self.screen).and_then(|screen| {
            screen.layout(size.width as f32, size.height as f32);
            screen.hit(position.x as f32, position.y as f32)
        });
        if let Some(action) = action {
            self.dispatch(event_loop, &action);
        }
    }

    /// `goToScreen(X)` переключает экран; `quitGame`/`quitToOS` — выход.
    fn dispatch(&mut self, event_loop: &ActiveEventLoop, action: &str) {
        if action == "quitToOS()" {
            event_loop.exit();
            return;
        }
        if let Some(target) = action
            .strip_prefix("goToScreen(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            match target {
                "quitGame" | "quitToOS" => event_loop.exit(),
                other if self.doc.screen(other).is_some() => {
                    log::warn!("меню: экран {other}");
                    self.screen = other.to_string();
                    self.hovered = None;
                }
                other => log::warn!("меню: нет экрана {other} в действии {action}"),
            }
            return;
        }
        log::warn!("меню: неизвестное действие {action} (игнорируется)");
    }

    fn frame(&mut self) {
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let (width, height) = (size.width as f32, size.height as f32);
        let Some(screen) = self.doc.screen(&self.screen) else {
            log::warn!("меню: экран {} не найден", self.screen);
            return;
        };
        let mut commands = screen.layout(width, height);
        if let Some(action) = self.hovered.clone() {
            if let Some(label) = hover_label(&screen.root, &action) {
                highlight(&mut commands, &label);
            }
        }

        let elapsed = self.start.elapsed().as_secs_f32();
        let cursor_image = self.cursor.and_then(|position| {
            let image = self.cursors.load_with_fallback(CursorKind::Idle)?;
            Some(CursorDraw {
                image,
                screen: [position.x as f32, position.y as f32],
                frame: image.frame_index(elapsed),
            })
        });
        let cursor_position = self.cursor.map(|position| [position.x, position.y]);

        let Some(renderer) = self.renderer.as_mut() else { return };
        let result = renderer.render_frame_with_ui(
            &self.camera,
            &self.scene,
            None,
            CLEAR,
            None,
            cursor_position,
            cursor_image,
            &commands,
            &self.fonts,
            &self.textures,
        );
        if let Err(error) = result {
            log::error!("меню: кадр: {error}");
        }
    }
}

impl ApplicationHandler for MenuApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("OpenKeeper-rs — меню")
            .with_inner_size(winit::dpi::LogicalSize::new(1024.0, 768.0));
        match event_loop.create_window(attrs) {
            Ok(window) => {
                window.set_cursor_visible(false);
                #[cfg(windows)]
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::ShowCursor;
                    while ShowCursor(false) >= 0 {}
                }
                let size = window.inner_size();
                self.cursor = Some(PhysicalPosition::new(
                    size.width as f64 / 2.0,
                    size.height as f64 / 2.0,
                ));
                self.window = Some(window);
                self.init_renderer();
            }
            Err(error) => {
                log::error!("меню: create_window: {error}");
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
                if event.state == ElementState::Pressed
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
                {
                    event_loop.exit();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                self.update_hover();
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } => self.click(event_loop),
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    if let Some(renderer) = &mut self.renderer {
                        if let Err(error) = renderer.resize(size.width, size.height) {
                            log::error!("меню: D3D9 resize: {error}");
                        }
                    }
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::RedrawRequested => self.frame(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

/// Развернуть `${menu.N}` и `${PROP.VERSION}` прямо в узлах разметки.
fn apply_texts(doc: &mut UiDocument, texts: &HashMap<u32, String>) {
    for screen in &mut doc.screens {
        substitute_node(&mut screen.root, texts);
    }
}

fn substitute_node(node: &mut UiNode, texts: &HashMap<u32, String>) {
    if let Some(text) = &node.text {
        let replaced = crate::menu_assets::substitute(text, texts);
        if replaced != *text {
            node.text = Some(replaced);
        }
    }
    for child in &mut node.children {
        substitute_node(child, texts);
    }
}

/// `MenuAssets::logo` хранит 0xRRGGBBAA; D3D9 ждёт 0xAARRGGBB.
fn logo_argb(pixels: &[u32]) -> Vec<u32> {
    pixels
        .iter()
        .map(|pixel| {
            let (r, g, b, a) = (
                (pixel >> 24) & 0xFF,
                (pixel >> 16) & 0xFF,
                (pixel >> 8) & 0xFF,
                pixel & 0xFF,
            );
            (a << 24) | (r << 16) | (g << 8) | b
        })
        .collect()
}

/// Текст интерактивного узла с данным действием (для подсветки hover).
fn hover_label(node: &UiNode, action: &str) -> Option<String> {
    let own = node
        .interact
        .as_ref()
        .map(|(_, value)| value.as_str())
        .or_else(|| node.attrs.get("click").map(String::as_str));
    if own == Some(action) {
        if let Some(text) = &node.text {
            if !text.is_empty() {
                return Some(text.clone());
            }
        }
    }
    node.children
        .iter()
        .find_map(|child| hover_label(child, action))
}

/// Порт `onHover textColorAnimated`: #bbbcbb -> #ffffff у пункта под курсором.
fn highlight(commands: &mut [DrawCommand], label: &str) {
    for command in commands {
        if let DrawKind::Text { text, color, .. } = &mut command.kind {
            if text == label {
                *color = 0xFFFF_FFFF;
            }
        }
    }
}
