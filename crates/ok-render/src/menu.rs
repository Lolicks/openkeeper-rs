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
use std::path::{Path, PathBuf};
use std::time::Instant;

use ok_assets::font::FontAsset;
use ok_ui::{DrawCommand, DrawKind, Screen, UiDocument, UiNode};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::campaign::{
    CampaignLevel, CampaignProgress, LevelStatus, LevelType, LAST_LEVEL,
};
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
///
/// Внешний цикл: меню -> выбранный уровень -> после закрытия игры меню
/// (дебрифинг с итогом, затем `start`, как в оригинальном фронтенде).
pub fn run(dk2_root: PathBuf) {
    let assets = match MenuAssets::load(&dk2_root) {
        Ok(assets) => assets,
        Err(error) => {
            log::error!("меню: ассеты не загружены: {error}");
            eprintln!("Не удалось загрузить ассеты меню: {error}");
            return;
        }
    };

    let mut next = MenuStart::Start;
    loop {
        let Some(level) = run_menu_once(&dk2_root, &assets, &next) else {
            return;
        };
        record_attempt(&level);
        next = match play_level(&dk2_root, &level) {
            Ok(LevelOutcome::Won) => {
                mark_level_completed(&level);
                MenuStart::Debrief { won: true }
            }
            Ok(LevelOutcome::Lost) => MenuStart::Debrief { won: false },
            Ok(LevelOutcome::None) => MenuStart::Start,
            Err(error) => {
                log::error!("меню: {} не запущен: {error}", level.file_name());
                MenuStart::Start
            }
        };
    }
}

/// Показать меню до выхода или выбора уровня.
fn run_menu_once(
    dk2_root: &Path,
    assets: &MenuAssets,
    start: &MenuStart,
) -> Option<CampaignLevel> {
    let mut doc = match UiDocument::parse(MAIN_MENU_XML) {
        Ok(doc) => doc,
        Err(error) => {
            log::error!("меню: MainMenu.xml: {error}");
            return None;
        }
    };
    if doc.screen("start").is_none() {
        log::error!("меню: в MainMenu.xml нет экрана start");
        return None;
    }
    // Попап подтверждения не собирается `UiDocument` (это `<popup>`), поэтому
    // добавляем его синтетическим экраном с оригинальными текстами.
    doc.screens.push(confirm_screen());
    enable_load_game(&mut doc);
    apply_texts(&mut doc, &assets.texts);

    // Экран после игры: дебрифинг (порт `showDebriefingScreen`) или `start`.
    let screen = match start {
        MenuStart::Debrief { won } => {
            if fill_debriefing(&mut doc, &assets.texts, *won) {
                "debriefing"
            } else {
                "start"
            }
        }
        MenuStart::Start => "start",
    };

    // Оригинальные EngineTextures нужны только для команд-картинок; логотип
    // кладём в кеш вручную (он лежит в Data/FrontEnd.WAD).
    let textures = match TextureCache::open(dk2_root) {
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

    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            log::error!("меню: event loop: {error}");
            return None;
        }
    };
    let mut app = MenuApp {
        window: None,
        renderer: None,
        doc,
        screen: screen.to_string(),
        fonts,
        textures,
        cursors: CursorManager::new(dk2_root),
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
        dk2_root: dk2_root.to_path_buf(),
        progress: load_progress(),
        outcome: None,
    };
    if let Err(error) = event_loop.run_app(&mut app) {
        log::error!("меню: run_app: {error}");
    }
    app.outcome.map(|MenuOutcome::Play(level)| level)
}

/// Прогресс кампании из `~/.OpenKeeper/openkeeper.properties`.
fn load_progress() -> CampaignProgress {
    let Some(path) = CampaignProgress::default_path() else {
        log::warn!("меню: нет HOME/USERPROFILE — прогресс не сохранится");
        return CampaignProgress::new("openkeeper.properties");
    };
    match CampaignProgress::load(&path) {
        Ok(progress) => progress,
        Err(error) => {
            log::warn!("меню: прогресс {}: {error}", path.display());
            CampaignProgress::new(path)
        }
    }
}

/// Увеличить и сохранить число попыток выбранного уровня.
fn record_attempt(level: &CampaignLevel) {
    let mut progress = load_progress();
    let attempts = progress.increase_attempts(level);
    if let Err(error) = progress.save() {
        log::warn!("меню: сохранить попытки: {error}");
    }
    log::warn!(
        "меню: {} — попытка {attempts}",
        level.file_name()
    );
}

/// Запустить KWD-уровень в отдельном процессе и дождаться закрытия окна.
///
/// Почему отдельный процесс: winit на Windows не даёт создать второй
/// `EventLoop` в том же процессе, а `scene::run` создаёт свой. Меню и игра —
/// разные процессы одного и того же exe; после выхода из игры меню
/// переоткрывается. Позже это можно свести к одному event loop.
///
/// Игра сообщает итог через `OPENKEEPER_RESULT_FILE` (см. `scene.rs`):
/// путь передаётся в `Command::env`, файл читается после выхода.
fn play_level(
    dk2_root: &Path,
    level: &CampaignLevel,
) -> Result<LevelOutcome, String> {
    let path = level.resolve_path(dk2_root);
    if !path.is_file() {
        return Err(format!("{}: файл уровня не найден", path.display()));
    }
    let exe = std::env::current_exe()
        .map_err(|error| format!("текущий exe: {error}"))?;
    let result_file = result_file_path();
    let _ = std::fs::remove_file(&result_file);
    log::warn!("меню: игра {} ({})", level.file_name(), path.display());
    let status = std::process::Command::new(&exe)
        .arg("--dk2")
        .arg(dk2_root)
        .arg("render")
        .arg(&path)
        .env("OPENKEEPER_RESULT_FILE", &result_file)
        .status()
        .map_err(|error| format!("запуск игры: {error}"))?;
    let outcome = read_level_outcome(&result_file);
    let _ = std::fs::remove_file(&result_file);
    if !status.success() {
        return Err(format!("игра завершилась: {status}"));
    }
    Ok(outcome)
}

/// Уникальный временный файл для итога дочерней игры.
fn result_file_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "openkeeper-result-{}-{nanos}-{counter}.txt",
        std::process::id()
    ))
}

/// Прочитать итог игры; нет файла или пусто — игра не завершена.
fn read_level_outcome(path: &Path) -> LevelOutcome {
    match std::fs::read_to_string(path) {
        Ok(text) => match text.trim() {
            "won" => LevelOutcome::Won,
            "lost" => LevelOutcome::Lost,
            _ => LevelOutcome::None,
        },
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                log::warn!("меню: результат {}: {error}", path.display());
            }
            LevelOutcome::None
        }
    }
}

/// Отметить уровень пройденным и сохранить прогресс (`mark_completed`).
fn mark_level_completed(level: &CampaignLevel) {
    let mut progress = load_progress();
    progress.mark_completed(level);
    if let Err(error) = progress.save() {
        log::error!(
            "меню: сохранить прохождение {}: {error}",
            level.file_name()
        );
    } else {
        log::warn!("меню: {} пройден", level.file_name());
    }
}

/// Уровень для номера: для ветвлений 6/11/15 берём существующую вариацию.
fn choose_level(dk2_root: &Path, number: u8) -> CampaignLevel {
    for variation in variations(number) {
        let level = CampaignLevel::with_variation(LevelType::Level, number, *variation);
        if level.resolve_path(dk2_root).is_file() {
            return level;
        }
    }
    CampaignLevel::new(LevelType::Level, number)
}

/// Вариации ветвящихся уровней (для остальных — пусто).
fn variations(number: u8) -> &'static [&'static str] {
    match number {
        6 | 15 => &["a", "b"],
        11 => &["a", "b", "c"],
        _ => &[],
    }
}

/// Порт `Settings.resetCampaignProgress` для полей, доступных прогрессу.
fn reset_campaign_progress(progress: &mut CampaignProgress) {
    progress.set_level_number(0);
    for number in 1..=LAST_LEVEL {
        let branch = variations(number);
        if branch.is_empty() {
            reset_level(progress, CampaignLevel::new(LevelType::Level, number));
        } else {
            for variation in branch {
                reset_level(
                    progress,
                    CampaignLevel::with_variation(LevelType::Level, number, *variation),
                );
            }
        }
    }
    for number in 1..6u8 {
        progress.set(format!("SECRET_LEVEL_STATUS{number}"), "NOT_DISCOVED");
    }
}

fn reset_level(progress: &mut CampaignProgress, level: CampaignLevel) {
    progress.set_level_status(&level, LevelStatus::NotCompleted);
    progress.set_attempts(&level, 0);
}

/// Чем закончился очередной показ меню: `None` в [`MenuApp::outcome`] —
/// выход, `Play` — запустить кампанейный уровень.
enum MenuOutcome {
    Play(CampaignLevel),
}

/// С какого экрана открывается меню после очередной игры.
enum MenuStart {
    /// Обычный запуск: экран `start`.
    Start,
    /// Дебрифинг после игры: победа или поражение.
    Debrief { won: bool },
}

/// Итог дочерней игры из временного файла результата.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelOutcome {
    Won,
    Lost,
    None,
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
    /// Корень установки DK2 — путь к картам кампании.
    dk2_root: PathBuf,
    /// Прогресс кампании (Java Properties).
    progress: CampaignProgress,
    /// Уровень, выбранный для запуска после выхода из меню.
    outcome: Option<MenuOutcome>,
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
        match action {
            "quitToOS()" => {
                event_loop.exit();
                return;
            }
            "newCampaign()" => {
                self.new_campaign(event_loop);
                return;
            }
            "confirmNewCampaign()" => {
                self.confirm_new_campaign(event_loop);
                return;
            }
            "cancelNewCampaign()" => {
                log::warn!("меню: новая кампания отменена");
                self.show_screen("singlePlayer");
                return;
            }
            "loadGame()" => {
                log::warn!("меню: loadGame not implemented");
                return;
            }
            "cancelLevelSelect()" => {
                // 3D-карта кампании подключается позже — пока в start.
                log::warn!("меню: дебрифинг закрыт — start");
                self.show_screen("start");
                return;
            }
            _ => {}
        }
        if let Some(target) = action
            .strip_prefix("goToScreen(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            match target {
                "quitGame" | "quitToOS" => event_loop.exit(),
                other if self.doc.screen(other).is_some() => {
                    log::warn!("меню: экран {other}");
                    self.show_screen(other);
                }
                other => log::warn!("меню: нет экрана {other} в действии {action}"),
            }
            return;
        }
        log::warn!("меню: неизвестное действие {action} (игнорируется)");
    }

    fn show_screen(&mut self, screen: &str) {
        self.screen = screen.to_string();
        self.hovered = None;
    }

    /// Порт `newCampaign`: если прогресс уже есть — подтверждение сброса.
    fn new_campaign(&mut self, event_loop: &ActiveEventLoop) {
        let next = self.progress.next_playable_level();
        if next > LAST_LEVEL {
            log::warn!("меню: все уровни кампании пройдены");
            return;
        }
        if next > 1 {
            log::warn!("меню: прогресс есть (следующий {next}) — confirmNewCampaign");
            self.show_screen("confirmNewCampaign");
            return;
        }
        self.start_level(next, event_loop);
    }

    /// Порт `confirmNewCampaign`: сброс прогресса и старт Level1.
    fn confirm_new_campaign(&mut self, event_loop: &ActiveEventLoop) {
        reset_campaign_progress(&mut self.progress);
        if let Err(error) = self.progress.save() {
            log::error!("меню: сохранить сброс кампании: {error}");
        }
        log::warn!("меню: прогресс сброшен, старт Level1");
        self.start_level(1, event_loop);
    }

    /// Запомнить уровень и выйти из цикла меню: игру запустит [`run`].
    fn start_level(&mut self, number: u8, event_loop: &ActiveEventLoop) {
        let level = choose_level(&self.dk2_root, number);
        log::warn!("меню: выбран {}", level.file_name());
        self.outcome = Some(MenuOutcome::Play(level));
        event_loop.exit();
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
                    // Esc на singlePlayer возвращает в start, на попапе
                    // подтверждения — закрывает его; иначе выходит из игры.
                    match self.screen.as_str() {
                        "singlePlayer" => self.show_screen("start"),
                        "confirmNewCampaign" => self.show_screen("singlePlayer"),
                        _ => event_loop.exit(),
                    }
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

/// Синтетический экран попапа `confirmNewCampaign`.
///
/// `UiDocument` собирает только `<screen>`, а оригинал объявлен как `<popup>`.
/// Тексты — те же ключи `Text.str`, что и в `MainMenu.xml`; кнопки вызывают
/// оригинальные действия `confirmNewCampaign()` / `cancelNewCampaign()`.
fn confirm_screen() -> Screen {
    fn attrs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }
    fn text(value: &str, font: &str, color: &str) -> UiNode {
        UiNode {
            tag: "text".to_string(),
            attrs: attrs(&[("font", font), ("color", color), ("align", "center")]),
            text: Some(value.to_string()),
            ..UiNode::default()
        }
    }
    fn button(name: &str, click: &str, label: &str) -> UiNode {
        UiNode {
            tag: "control".to_string(),
            attrs: attrs(&[
                ("name", name),
                ("click", click),
                ("width", "140px"),
                ("height", "36px"),
                ("backgroundColor", "#222222"),
            ]),
            children: vec![text(
                label,
                "Interface/Fonts/Frontend20.fnt",
                "#bbbcbb",
            )],
            // Для подсветки hover: подпись самой кнопки (не рисуется дважды).
            text: Some(label.to_string()),
            ..UiNode::default()
        }
    }

    let buttons = UiNode {
        tag: "panel".to_string(),
        attrs: attrs(&[
            ("childLayout", "horizontal"),
            ("align", "center"),
            ("height", "36px"),
            ("marginTop", "20px"),
        ]),
        children: vec![
            button("okButton", "confirmNewCampaign()", "OK"),
            button("cancelButton", "cancelNewCampaign()", "Cancel"),
        ],
        ..UiNode::default()
    };
    let dialog = UiNode {
        tag: "panel".to_string(),
        attrs: attrs(&[
            ("childLayout", "vertical"),
            ("align", "center"),
            ("valign", "center"),
            ("backgroundColor", "#000000"),
            ("width", "440px"),
            ("padding", "24px"),
        ]),
        children: vec![
            text(
                "${menu.140}",
                "Interface/Fonts/Frontend36.fnt",
                "#ccbb11",
            ),
            text(
                "${menu.2847}",
                "Interface/Fonts/Frontend20.fnt",
                "#bbbcbb",
            ),
            text("${menu.15}", "Interface/Fonts/Frontend20.fnt", "#bbbcbb"),
            buttons,
        ],
        ..UiNode::default()
    };
    let root = UiNode {
        id: Some("confirmNewCampaign".to_string()),
        tag: "screen".to_string(),
        attrs: attrs(&[
            ("childLayout", "center"),
            // 0xAARRGGBB: затемнение фона под попапом.
            ("backgroundColor", "#AA000000"),
        ]),
        children: vec![dialog],
        ..UiNode::default()
    };
    Screen::new("confirmNewCampaign", root)
}

/// Сделать `loadGame` кликабельным: в XML у него нет `<interact>`.
fn enable_load_game(doc: &mut UiDocument) {
    if let Some(screen) = doc.screen_mut("singlePlayer") {
        if let Some(node) = find_node_mut(&mut screen.root, "loadGame") {
            node.interact = Some(("onClick".to_string(), "loadGame()".to_string()));
        }
    }
}

fn find_node_mut<'a>(node: &'a mut UiNode, id: &str) -> Option<&'a mut UiNode> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find_node_mut(child, id))
}

/// Заполнить экран `debriefing` (порт `showDebriefingScreen`).
///
/// `levelWon` — текст `menu.21` (победа) или `menu.22` (поражение) из
/// `Text.str`, `timeTaken` — `"0"`; прочие поля остаются как в XML (`?`).
/// `false`, если экрана нет в разметке.
fn fill_debriefing(
    doc: &mut UiDocument,
    texts: &HashMap<u32, String>,
    won: bool,
) -> bool {
    let Some(screen) = doc.screen_mut("debriefing") else {
        log::warn!("меню: в MainMenu.xml нет экрана debriefing");
        return false;
    };
    let key = if won { "${menu.21}" } else { "${menu.22}" };
    screen.set_text("levelWon", &crate::menu_assets::substitute(key, texts));
    screen.set_text("timeTaken", "0");
    true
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
