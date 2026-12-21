//! Главное меню DK2: собственный winit-цикл и D3D9-окно.
//!
//! Порт `toniarts.openkeeper.game.state.MainMenuState` (экран `start`):
//! оригинальный логотип `Logo.png`, тексты `Text.str` (`menu.71`, `menu.72`,
//! `menu.1675`, `menu.94`, `menu.73`, `menu.28`), стиль `menuText`
//! (Frontend28, цвет `#bbbcbb` из XML) и подпись «Open Source Edition».
//! `selectCampaignLevel` рисует 3D-карту кампании (`Frontend`) на чёрном фоне.
//!
//! Разметка — встроенный `assets/Interface/MainMenu.xml` из Java-эталона,
//! раскладка и команды отрисовки — `ok_ui`, вершины и D3D-текстуры —
//! `ui_draw` + [`crate::d3d9::Renderer::render_frame_with_ui`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ok_assets::font::FontAsset;
use ok_assets::hiscores::HiScoresFile;
use ok_assets::kcs::{KcsEntry, KcsFile};
use ok_assets::kwd::KwdFile;
use ok_assets::wad::WadFile;
use ok_audio::{AudioEngine, SoundHandle, Volumes};
use ok_ui::{DrawCommand, DrawKind, Screen, UiDocument, UiNode};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::campaign::{
    CampaignLevel, CampaignProgress, LevelStatus, LevelType, LocalLobby, MapEntry,
    SecretLevelStatus, LAST_LEVEL,
};
use crate::cursor::{CursorKind, CursorManager};
use crate::cutscene::{self, CutsceneDef, CutscenePlayer, Phase};
#[cfg(windows)]
use crate::d3d9::{self, CursorDraw};
use crate::frontend::Frontend;
use crate::menu_assets::MenuAssets;
use crate::player_camera::{CameraPreset, PlayerCamera};
use crate::scene::Scene;
use crate::tex_cache::TextureCache;

/// Встроенная разметка Java-эталона (OpenKeeper Nifty).
const MAIN_MENU_XML: &str =
    include_str!("../../../vendor/OpenKeeper/assets/Interface/MainMenu.xml");
/// Имя текстуры из `<image filename="..."/>` в `MainMenu.xml`.
const LOGO_TEXTURE: &str = "Textures/Logo.png";
/// Чёрный фон (3D-карта кампании рисуется поверх него).
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// Экран брифинга перед запуском кампанейного уровня.
const BRIEFING_SCREEN: &str = "briefing";
/// Экран загрузки уровня (`LoadingState`, `SingleBarLoadingState`).
const LOADING_SCREEN: &str = "loading";
/// Чёрный экран катсцены: название ролика, затем сам ролик.
const CUTSCENE_SCREEN: &str = "cutscene";
/// Экран 3D-карты кампании (выбор уровня).
const SELECT_SCREEN: &str = "selectCampaignLevel";
/// Экран локального лобби (`doTransition(271,skirmishLobby,273)`).
const SKIRMISH_LOBBY_SCREEN: &str = "skirmishLobby";
/// Экран выбора карты лобби (`doTransition(272,skirmishMapSelect,274)`).
const SKIRMISH_MAP_SCREEN: &str = "skirmishMapSelect";
const CUSTOM_MPD_MAP_SCREEN: &str = "myPetDungeonMapSelect";
/// Корень настроек и дополнительные экраны `MainMenu.xml`.
const OPTIONS_MAIN: &str = "optionsMain";
const OPTIONS_SOUND: &str = "optionsSound";
const OPTIONS_CONTROL: &str = "optionsControl";
const OPTIONS_GRAPHICS: &str = "optionsGraphics";
const EXTRAS_SCREEN: &str = "extras";
const HISCORES_SCREEN: &str = "hiscores";
const MOVIES_SCREEN: &str = "movies";
const CREDITS_SCREEN: &str = "credits";
const CUTSCENE_LOCKED_SCREEN: &str = "cutsceneLocked";
/// Шаг прокрутки титров, px/с.
const CREDITS_SCROLL_SPEED: f32 = 36.0;
/// Высота ленты титров: после неё прокрутка начинается заново.
/// Java (`CreditsControl.xml`: autoScroll length=70000, end=-8500) прокручивает
/// цикл ровно за 70 с; инвариант длительности — CREDITS_LENGTH / SPEED == 70.0.
const CREDITS_LENGTH: f32 = CREDITS_SCROLL_SPEED * 70.0;
/// Ключи Java `Settings.Setting.getKey()` для `openkeeper.properties`.
const KEY_MASTER_VOLUME: &str = "MasterVolume";
const KEY_MUSIC_VOLUME: &str = "MusicVolume";
const KEY_VOICE_VOLUME: &str = "VoiceVolume";
const KEY_SFX_VOLUME: &str = "SfxVolume";
const KEY_MUSIC_ENABLED: &str = "MusicEnabled";
const KEY_VOICE_ENABLED: &str = "VoiceEnabled";
const KEY_SFX_ENABLED: &str = "SfxEnabled";
const KEY_GAME_SPEED: &str = "GameSpeed";
const KEY_SCROLL_SPEED: &str = "ScrollSpeed";
const KEY_MOUSE_SENSITIVITY: &str = "MouseSensitivity";
const KEY_MOUSE_INVERT: &str = "MouseInvert";
/// `Settings.Setting.USE_CURSORS`: рисовать ли собственный курсор DK2.
const KEY_USE_CURSORS: &str = "UseCursors";
/// ID локального игрока (`Player.KEEPER1_ID`) — стартовая камера.
const KEEPER1_ID: u8 = 3;
/// Текст Java `showBriefing` при отсутствии бандла уровня.
const NO_BRIEFING: &str = "No Briefing available";
/// Шаблон картинки целей из `MainMenuScreenController.OBJECTIVE_IMAGE_URL`.
const OBJECTIVE_IMAGE_URL: &str = "Textures/Obj_Shots";

/// Категории звука (`GlobalCategory` в Java).
const FRONT_END: &str = "FRONT_END";
const OBJECT_FE_PARCHMENT: &str = "OBJECT_FE_PARCHMENT";
const ONE_SHOT_ATMOS: &str = "ONE_SHOT_ATMOS";
const ROOM_HERO_GATE: &str = "ROOM_HERO_GATE";

/// События `FRONT_END`/кнопок (`MainMenu.xml`, `MyControls.xml`).
const FRONT_END_HOVER: u32 = 0x30F;
const FRONT_END_CLICK: u32 = 0x30A;
const FRONT_END_OK: u32 = 0x30D;
const FRONT_END_BACK: u32 = 0x30E;

/// `ThingSounds.AMBIENT_BED` / `AMBIENT_BED_2` из `FrontEndSounds`.
const AMBIENT_BED: u32 = 0x2EA;
const AMBIENT_BED_2: u32 = 0x2EB;

/// Запуск главного меню. Ошибки загрузки возвращаются вызывающему коду для сообщения игроку.
///
/// `EventLoop` и окно создаются ровно один раз: winit на Windows не даёт
/// пересоздать event loop в том же процессе. Выбранный уровень запускается
/// дочерним процессом из самого event loop (см. [`MenuApp::spawn_level`]),
/// а после его выхода меню просто показывает дебрифинг / `start`, не
/// закрывая и не пересоздавая окно.
#[cfg(windows)]
pub fn run(dk2_root: PathBuf, skip_intro: bool) -> Result<(), String> {
    let assets = MenuAssets::load(&dk2_root)
        .map_err(|error| format!("Не удалось загрузить ресурсы меню DK2: {error}"))?;
    let mut app = MenuApp::new(dk2_root, assets, skip_intro)
        .ok_or("Не удалось прочитать разметку главного меню.")?;
    let event_loop = EventLoop::new()
        .map_err(|error| format!("Не удалось запустить обработчик окна меню: {error}"))?;
    let result = event_loop.run_app(&mut app);
    if let Some(error) = app.startup_error {
        return Err(error);
    }
    result.map_err(|error| format!("Ошибка окна меню: {error}"))
}

/// Прогресс кампании из `~/.OpenKeeper/openkeeper.properties`.
pub(crate) fn load_progress() -> CampaignProgress {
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

/// Стартовая камера фронтенда: `starting_camera_x/y` игрока (как
/// `loadCameraStartLocation`), иначе центр стола кампании.
fn frontend_start_tile(frontend: &Frontend) -> [f32; 2] {
    let player = frontend
        .kwd()
        .players
        .as_ref()
        .and_then(|players| players.get(&KEEPER1_ID));
    match player {
        Some(player) => [
            player.starting_camera_x as f32,
            player.starting_camera_y as f32,
        ],
        None => {
            let base = frontend.base_translation();
            [base[0], base[2]]
        }
    }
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

/// Уникальный временный файл честного прогресса загрузки уровня:
/// дочерний процесс пишет этапы (проценты), меню читает полосой.
fn level_progress_file_path() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "openkeeper-progress-{}-{nanos}.txt",
        std::process::id()
    ))
}

/// Процент из файла этапов загрузки: целое 0..=100.
fn parse_loading_progress(text: &str) -> Option<u8> {
    text.trim()
        .parse::<u8>()
        .ok()
        .filter(|percent| *percent <= 100)
}

/// Незавершённая игра не имеет файла. Ошибка чтения не равна поражению.
fn read_level_outcome(path: &Path) -> std::io::Result<(LevelOutcome, Option<i32>)> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let mut lines = text.trim().lines();
            let outcome = match lines.next().map(str::trim) {
                Some("won") => LevelOutcome::Won,
                Some("lost") => LevelOutcome::Lost,
                _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "некорректный итог уровня")),
            };
            // The old result format supplied only the outcome.
            let elapsed = lines.next().and_then(|line| line.trim().strip_prefix("seconds="))
                .and_then(|text| text.parse::<i32>().ok()).filter(|&seconds| seconds >= 0);
            Ok((outcome, elapsed))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((LevelOutcome::None, None)),
        Err(error) => Err(error),
    }
}

/// Новый снимок на каждую попытку: ошибка сохранения не увеличивает
/// число побед в памяти и повтор не считает одну победу дважды.
fn persist_campaign_win(path: &Path, level: &CampaignLevel) -> std::io::Result<CampaignProgress> {
    let mut progress = CampaignProgress::load(path)?;
    progress.record_win(level);
    progress.save()?;
    Ok(progress)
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
    // Секретные уровни 1..=5 (Java `i < 6`). MPD прогресс Java не
    // сбрасывает, поэтому и здесь он остаётся нетронутым.
    for number in 1..=5u8 {
        progress.set_secret_level_status(
            &CampaignLevel::new(LevelType::Secret, number),
            SecretLevelStatus::NotDiscovered,
        );
    }
}

fn reset_level(progress: &mut CampaignProgress, level: CampaignLevel) {
    progress.set_level_status(&level, LevelStatus::NotCompleted);
    progress.set_attempts(&level, 0);
}

/// Итог дочерней игры из временного файла результата.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelOutcome {
    Won,
    Lost,
    None,
}

impl LevelOutcome {
    fn from_exit_code(code: Option<i32>) -> Self {
        match code {
            Some(code) if code == i32::from(crate::launch::RESULT_WON_EXIT) => Self::Won,
            Some(code) if code == i32::from(crate::launch::RESULT_LOST_EXIT) => Self::Lost,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DisplaySettings {
    pub resolution: Option<(u32, u32)>,
    pub fullscreen: bool,
    pub vsync: bool,
    pub samples: u32,
    pub anisotropy: u32,
    pub gamma: bool,
    pub hz: u32,
    pub depth_bits: u32,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self { resolution: None, fullscreen: false, vsync: true, samples: 0, anisotropy: 1,
            gamma: true, hz: 0, depth_bits: 16 }
    }
}

impl DisplaySettings {
    pub const CONTROLS: [&'static str; 8] =
        ["resolution", "fullscreen", "verticalSync", "antialiasing", "anisotropicFiltering",
         "gammaCorrection", "refreshRate", "bitDepth"];

    /// Device-supported fallback depth precisions; old hardware defaults
    /// to 16-bit just as previous versions of the port did.
    pub fn depth_order(self) -> [u32; 3] {
        match self.depth_bits {
            32 => [32, 24, 16],
            24 => [24, 16, 32],
            _ => [16, 24, 32],
        }
    }

    fn from_properties(progress: &CampaignProgress, boolean: impl Fn(&str, bool) -> bool) -> Self {
        let number = |key| progress.get(key).and_then(|s| s.parse::<u32>().ok());
        Self {
            resolution: number("Width").zip(number("Height"))
                .filter(|&(w, h)| (640..=16384).contains(&w) && (480..=16384).contains(&h)),
            fullscreen: boolean("Fullscreen", false),
            vsync: boolean("VSync", true),
            gamma: boolean("GammaCorrection", DisplaySettings::default().gamma),
            hz: number("Frequency").unwrap_or(0),
            depth_bits: number("DepthBits").filter(|bits| [16, 24, 32].contains(bits))
                .unwrap_or_else(|| Self::default().depth_bits),
            samples: number("Samples").filter(|v| [2, 4, 8].contains(v)).unwrap_or(0),
            anisotropy: number("Anisotropy").filter(|v| [2, 4, 8, 16].contains(v)).unwrap_or(1),
        }
    }

    pub fn save(self, progress: &mut CampaignProgress) {
        let (width, height) = self.resolution.unwrap_or_default();
        for (name, value) in [("Width", width), ("Height", height),
            ("Samples", self.samples), ("Anisotropy", self.anisotropy), ("DepthBits", self.depth_bits)] {
            progress.set(name, value.to_string());
        }
        progress.set("Fullscreen", self.fullscreen.to_string());
        progress.set("VSync", self.vsync.to_string());
        progress.set("GammaCorrection", self.gamma.to_string());
        progress.set("Frequency", self.hz.to_string());
    }

    pub fn cycle(&mut self, id: &str) {
        match id {
            "resolution" => {
                self.hz = 0;
                let modes = [(800, 600), (960, 600), (1024, 768), (1280, 720), (1280, 800),
                    (1366, 768), (1600, 900), (1920, 1080), (2560, 1440), (3840, 2160)];
                self.resolution = match self.resolution {
                    Some(size) => modes.into_iter().find(|&mode| mode > size),
                    None => Some(modes[0]),
                };
            }
            "fullscreen" => self.fullscreen = !self.fullscreen,
            "verticalSync" => self.vsync = !self.vsync,
            "gammaCorrection" => self.gamma = !self.gamma,
            "bitDepth" => self.depth_bits = match self.depth_bits { 16 => 24, 24 => 32, _ => 16 },
            "antialiasing" => self.samples = match self.samples { 0 => 2, 2 => 4, 4 => 8, _ => 0 },
            "anisotropicFiltering" => self.anisotropy = if self.anisotropy >= 16 { 1 } else { self.anisotropy * 2 },
            _ => {}
        }
    }

    pub fn label(self, id: &str) -> String {
        match id {
            "resolution" => self.resolution.map_or_else(|| "Default".into(), |(w,h)| format!("{w} x {h}")),
            "fullscreen" => if self.fullscreen { "On" } else { "Off" }.into(),
            "verticalSync" => if self.vsync { "On" } else { "Off" }.into(),
            "gammaCorrection" => if self.gamma { "On" } else { "Off" }.into(),
            "bitDepth" => format!("{} bit", self.depth_bits),
            "refreshRate" if !self.fullscreen => "Desktop".into(),
            "refreshRate" if self.hz == 0 => "Auto".into(),
            "refreshRate" => format!("{} Hz", self.hz),
            "antialiasing" if self.samples > 0 => format!("{}x", self.samples),
            "anisotropicFiltering" if self.anisotropy > 1 => format!("{}x", self.anisotropy),
            _ => "Off".into(),
        }
    }

    fn select_rate(&mut self, rates: impl Iterator<Item = u32>) {
        if self.fullscreen {
            self.hz = rates.filter(|&rate| rate > self.hz).min().unwrap_or(0);
        }
    }

    pub fn change(&mut self, id: &str, window: Option<&Window>) {
        if let Some(monitor) = window.and_then(Window::current_monitor) {
            let size = self.resolution.unwrap_or_else(|| monitor.size().into());
            if id == "refreshRate" {
                self.select_rate(monitor.video_modes()
                    .filter(|m| (m.size().width, m.size().height) == size)
                    .map(|m| (m.refresh_rate_millihertz() + 500) / 1000));
                return;
            }
            if id == "resolution" && self.fullscreen {
                self.resolution = monitor.video_modes()
                    .map(|m| (m.size().width, m.size().height))
                    .filter(|&s| self.resolution.is_none_or(|current| s > current))
                    .min();
                self.hz = 0;
                return;
            }
        }
        self.cycle(id);
    }

    pub fn apply_window(self, window: &Window, default: (f64, f64)) {
        use winit::window::Fullscreen;
        if self.fullscreen {
            let mode = window.current_monitor().and_then(|monitor| {
                let size = self.resolution.unwrap_or_else(|| monitor.size().into());
                monitor.video_modes().filter(|m| (m.size().width, m.size().height) == size)
                    .filter(|m| self.hz == 0 || (m.refresh_rate_millihertz() + 500) / 1000 == self.hz)
                    .max_by_key(|m| m.refresh_rate_millihertz())
            });
            let full = if self.resolution.is_none() && self.hz == 0 {
                Fullscreen::Borderless(None)
            } else {
                mode.map(Fullscreen::Exclusive).unwrap_or(Fullscreen::Borderless(None))
            };
            window.set_fullscreen(Some(full));
        } else {
            if window.fullscreen().is_some() {
                window.set_fullscreen(None);
            }
            if let Some((w, h)) = self.resolution {
                let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(w, h));
            } else {
                let _ = window.request_inner_size(winit::dpi::LogicalSize::new(default.0, default.1));
            }
        }
    }

    pub fn window(self, title: &str, default: (f64, f64)) -> winit::window::WindowAttributes {
        let attrs = Window::default_attributes().with_title(title)
            .with_fullscreen(self.fullscreen.then_some(winit::window::Fullscreen::Borderless(None)));
        match self.resolution {
            Some((w,h)) => attrs.with_inner_size(winit::dpi::PhysicalSize::new(w,h)),
            None => attrs.with_inner_size(winit::dpi::LogicalSize::new(default.0, default.1)),
        }
    }
}

/// Настройки меню, сохраняемые в `openkeeper.properties` теми же ключами,
/// что и Java `Settings.Setting` (`MasterVolume`, `GameSpeed`, ...).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuSettings {
    pub(crate) output: ok_audio::mixer::OutputMode,
    pub(crate) display: DisplaySettings,
    pub(crate) master_volume: f32,
    pub(crate) music_volume: f32,
    pub(crate) voice_volume: f32,
    pub(crate) sfx_volume: f32,
    pub(crate) music_enabled: bool,
    pub(crate) voice_enabled: bool,
    pub(crate) sfx_enabled: bool,
    pub(crate) game_speed: f32,
    pub(crate) scroll_speed: f32,
    pub(crate) mouse_sensitivity: f32,
    pub(crate) mouse_invert: bool,
    /// `USE_CURSORS`: собственный курсор DK2 вместо системного.
    pub(crate) use_cursors: bool,
    pub(crate) computer_player: bool,
}

impl Default for MenuSettings {
    fn default() -> Self {
        Self {
            output: Default::default(),
            display: DisplaySettings::default(),
            master_volume: 1.0,
            music_volume: 0.5,
            voice_volume: 1.0,
            sfx_volume: 0.5,
            music_enabled: true,
            voice_enabled: true,
            sfx_enabled: true,
            game_speed: 1.0,
            scroll_speed: 1.0,
            mouse_sensitivity: 1.0,
            mouse_invert: false,
            use_cursors: true,
            computer_player: true,
        }
    }
}

impl MenuSettings {
    /// Прочитать настройки из Properties; отсутствующие ключи — умолчания.
    pub(crate) fn load(progress: &CampaignProgress) -> Self {
        let defaults = Self::default();
        let float = |key: &str, fallback: f32| {
            progress
                .get(key)
                .and_then(|value| value.trim().parse::<f32>().ok())
                .unwrap_or(fallback)
        };
        let boolean = |key: &str, fallback: bool| {
            progress.get(key).map(|value| {
                matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "true" | "on" | "1" | "yes"
                )
            })
            .unwrap_or(fallback)
        };
        Self {
            output: ok_audio::mixer::OutputMode::from_setting(progress.get("AudioOutputMode").unwrap_or("AUTO")),
            display: DisplaySettings::from_properties(progress, boolean),
            master_volume: float(KEY_MASTER_VOLUME, defaults.master_volume),
            music_volume: float(KEY_MUSIC_VOLUME, defaults.music_volume),
            voice_volume: float(KEY_VOICE_VOLUME, defaults.voice_volume),
            sfx_volume: float(KEY_SFX_VOLUME, defaults.sfx_volume),
            music_enabled: boolean(KEY_MUSIC_ENABLED, defaults.music_enabled),
            voice_enabled: boolean(KEY_VOICE_ENABLED, defaults.voice_enabled),
            sfx_enabled: boolean(KEY_SFX_ENABLED, defaults.sfx_enabled),
            game_speed: float(KEY_GAME_SPEED, defaults.game_speed),
            scroll_speed: float(KEY_SCROLL_SPEED, defaults.scroll_speed),
            mouse_sensitivity: float(KEY_MOUSE_SENSITIVITY, defaults.mouse_sensitivity),
            mouse_invert: boolean(KEY_MOUSE_INVERT, defaults.mouse_invert),
            use_cursors: boolean(KEY_USE_CURSORS, defaults.use_cursors),
            computer_player: boolean("ComputerPlayer", defaults.computer_player),
        }
    }

    /// Записать настройки в Properties (файл сохраняет вызывающий).
    pub(crate) fn save(&self, progress: &mut CampaignProgress) {
        progress.set("AudioOutputMode", self.output.setting());
        self.display.save(progress);
        let mut put = |key: &str, value: String| progress.set(key, value);
        put(KEY_MASTER_VOLUME, self.master_volume.to_string());
        put(KEY_MUSIC_VOLUME, self.music_volume.to_string());
        put(KEY_VOICE_VOLUME, self.voice_volume.to_string());
        put(KEY_SFX_VOLUME, self.sfx_volume.to_string());
        put(KEY_MUSIC_ENABLED, self.music_enabled.to_string());
        put(KEY_VOICE_ENABLED, self.voice_enabled.to_string());
        put(KEY_SFX_ENABLED, self.sfx_enabled.to_string());
        put(KEY_GAME_SPEED, self.game_speed.to_string());
        put(KEY_SCROLL_SPEED, self.scroll_speed.to_string());
        put(KEY_MOUSE_SENSITIVITY, self.mouse_sensitivity.to_string());
        put(KEY_MOUSE_INVERT, self.mouse_invert.to_string());
        put(KEY_USE_CURSORS, self.use_cursors.to_string());
        put("ComputerPlayer", self.computer_player.to_string());
    }

    /// Громкости для [`AudioEngine::set_volumes`].
    pub(crate) fn volumes(&self) -> Volumes {
        Volumes::new(
            self.master_volume,
            if self.music_enabled { self.music_volume } else { 0.0 },
            if self.voice_enabled { self.voice_volume } else { 0.0 },
            if self.sfx_enabled { self.sfx_volume } else { 0.0 },
        )
    }
}

/// Экран, куда Java-меню возвращает по Esc (без учёта брифинга/катсцены).
fn escape_target(screen: &str) -> Option<&'static str> {
    match screen {
        "singlePlayer" => Some("start"),
        "confirmNewCampaign" => Some("singlePlayer"),
        SELECT_SCREEN | SKIRMISH_LOBBY_SCREEN | "debriefing" => Some("singlePlayer"),
        SKIRMISH_MAP_SCREEN => Some(SKIRMISH_LOBBY_SCREEN),
        CUSTOM_MPD_MAP_SCREEN => Some("myPetDungeon"),
        OPTIONS_MAIN => Some("start"),
        OPTIONS_GRAPHICS | OPTIONS_SOUND | OPTIONS_CONTROL => Some(OPTIONS_MAIN),
        EXTRAS_SCREEN => Some("start"),
        HISCORES_SCREEN | MOVIES_SCREEN | CUTSCENE_LOCKED_SCREEN | CREDITS_SCREEN => {
            Some(EXTRAS_SCREEN)
        }
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum MenuEscapeAction {
    Stay,
    Navigate(&'static str),
    CancelBriefing,
}

/// The launcher never exits on Escape (and must not stop a live level).
fn menu_escape_action(screen: &str, level_running: bool) -> MenuEscapeAction {
    if level_running || screen == "start" {
        MenuEscapeAction::Stay
    } else if screen == BRIEFING_SCREEN {
        MenuEscapeAction::CancelBriefing
    } else {
        MenuEscapeAction::Navigate(escape_target(screen).unwrap_or("start"))
    }
}

/// Пункт списка роликов: `playMovie(...)` или сообщение о блокировке.
fn movie_action(def: &CutsceneDef, progress: &CampaignProgress) -> String {
    if cutscene_viewable(def, progress) {
        format!("playMovie({})", def.click)
    } else {
        format!("goToScreen({CUTSCENE_LOCKED_SCREEN})")
    }
}

/// Порт `Cutscene.isViewable` по статусам уровней кампании.
fn cutscene_viewable(def: &CutsceneDef, progress: &CampaignProgress) -> bool {
    if def.click.starts_with("CutSceneLevel") {
        let number = def
            .image
            .parse::<u8>()
            .map(|image| image.saturating_add(1))
            .ok()
            .or_else(|| {
                def.click
                    .strip_prefix("CutSceneLevel")
                    .and_then(|rest| rest.parse().ok())
            })
            .unwrap_or(0);
        return variations(number)
            .iter()
            .any(|variation| {
                progress.level_status(&CampaignLevel::with_variation(
                    LevelType::Level,
                    number,
                    *variation,
                )) == LevelStatus::Completed
            })
            || (variations(number).is_empty()
                && progress.level_status(&CampaignLevel::new(LevelType::Level, number))
                    == LevelStatus::Completed);
    }
    match def.image.as_str() {
        "Intro" => true,
        "Outro" => {
            progress.level_status(&CampaignLevel::new(LevelType::Level, 20))
                == LevelStatus::Completed
        }
        _ => false,
    }
}

fn campaign_choices(progress: &CampaignProgress) -> Vec<CampaignLevel> {
    let mut result = Vec::new();
    for number in 1..=progress.next_playable_level().min(LAST_LEVEL) {
        if variations(number).is_empty() {
            result.push(CampaignLevel::new(LevelType::Level, number));
        } else {
            for variation in variations(number) {
                result.push(CampaignLevel::with_variation(LevelType::Level, number, *variation));
            }
        }
    }
    result
}

/// The 3D campaign map includes discovered secrets (and the full moon
/// bonus), so the fallback must expose those same playable missions.
fn fallback_campaign_choices(progress: &CampaignProgress, full_moon: bool) -> Vec<CampaignLevel> {
    let mut choices = campaign_choices(progress);
    let next = progress.next_playable_level();
    for number in 1..=5.min(next) {
        let secret = CampaignLevel::new(LevelType::Secret, number);
        let visible = if number == 5 {
            full_moon
        } else {
            matches!(progress.secret_level_status(&secret),
                SecretLevelStatus::Discovered | SecretLevelStatus::InProgress)
        };
        if visible {
            choices.push(secret);
        }
    }
    choices
}


struct FrontendTransition<'a> {
    path: u16,
    target: &'a str,
    static_path: Option<u16>,
}

impl<'a> FrontendTransition<'a> {
    fn parse(action: &'a str) -> Option<Self> {
        let values = action.strip_prefix("doTransition(")?.strip_suffix(')')?;
        let mut values = values.split(',').map(str::trim);
        let path = values.next()?.parse().ok()?;
        let target = values.next().filter(|target| !target.is_empty())?;
        let static_path = match values.next()? {
            "null" => None,
            value => Some(value.parse().ok()?),
        };
        values.next().is_none().then_some(Self { path, target, static_path })
    }
}

struct FrontendMotion {
    target: String,
    static_path: Option<u16>,
    started: Instant,
    entries: Vec<KcsEntry>,
    origin: [f32; 3],
    rail: crate::cinematic_rail::Rail,
    rotations: Vec<crate::player_camera::Quat>,
}

impl FrontendMotion {
    fn new(transition: &FrontendTransition<'_>, entries: Vec<KcsEntry>,
           origin: [f32; 3], mut camera: PlayerCamera, started: Instant) -> Option<Self> {
        if entries.is_empty() {
            return None;
        }
        let mut positions = Vec::with_capacity(entries.len());
        let mut rotations = Vec::with_capacity(entries.len());
        for entry in &entries {
            camera.apply_sweep_entry(entry, origin);
            positions.push(camera.eye);
            rotations.push(crate::player_camera::Quat::from_axes(camera.left, camera.up, camera.dir));
        }
        Some(Self {
            target: transition.target.into(), static_path: transition.static_path,
            started, entries, origin, rail: crate::cinematic_rail::Rail::new(positions), rotations,
        })
    }

    /// Cinematic.JME samples the Catmull–Rom rail by distance and interpolates yaw/pitch/roll and FOV.
    /// Its onStop callback applies the last key exactly before the next screen.
    fn sample(&self, elapsed: f32, camera: &mut PlayerCamera) -> bool {
        let duration = self.entries.len() as f32 / 30.0;
        if elapsed >= duration {
            if let Some(last) = self.entries.last() {
                camera.apply_sweep_entry(last, self.origin);
            }
            return true;
        }
        if self.entries.len() == 1 {
            camera.apply_sweep_entry(&self.entries[0], self.origin);
        } else {
            let (eye, i, t) = self.rail.sample(elapsed, duration);
            camera.eye = eye;
            [camera.left, camera.up, camera.dir] = self.rotations[i].slerp(self.rotations[i + 1], t).axes();
            let a = self.entries[i].lens;
            camera.set_sweep_fov(a + (self.entries[i + 1].lens - a) * t);
        }
        false
    }
}

/// Main.onLoadComplete only uses "nomovies" to bypass the initial
/// logo/intro sequence. Mission and Extras cutscenes never consult it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuStartup {
    Intro,
    Main,
    Capture,
}

fn menu_startup(skip_intro: bool, capture: bool) -> MenuStartup {
    if capture {
        MenuStartup::Capture
    } else if skip_intro {
        MenuStartup::Main
    } else {
        MenuStartup::Intro
    }
}

#[cfg(windows)]
struct MenuApp {
    skip_intro: bool,
    choices: Vec<CampaignLevel>,
    choice: usize,
    debrief_won: bool,
    mission_seconds: i32,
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
    /// 3D-фронтенд кампании; `None` — ассеты недоступны, работает fallback.
    frontend: Option<Frontend>,
    /// Загрузка фронтенда уже пробовалась (ровно один раз за сессию).
    frontend_tried: bool,
    /// Спот фронтенда под указателем (для `Frontend::scene`).
    spot_hover: Option<usize>,
    /// Пустая сцена: рисуется только UI на чёрном фоне.
    scene: Scene,
    start: Instant,
    capture: Option<PathBuf>,
    /// Корень установки DK2 — путь к картам кампании.
    dk2_root: PathBuf,
    /// Ассеты меню: бандлы брифинга и картинки FrontEnd.WAD.
    assets: MenuAssets,
    /// Прогресс кампании (Java Properties).
    progress: CampaignProgress,
    /// Настройки звука/управления из тех же Properties.
    settings: MenuSettings,
    pending_display: DisplaySettings,
    pending_output: ok_audio::mixer::OutputMode,
    /// Ползунок, который сейчас тянут мышью.
    dragging_slider: Option<String>,
    /// Прокрутка титров и время прошлого шага.
    credits_scroll: f32,
    credits_last: Instant,
    /// Куда вернуться после ролика из списка (`movies`), иначе как Java.
    cutscene_return: Option<String>,
    /// Уровень, чей брифинг сейчас показан (стартует по `startLevel(campaign)`).
    pending: Option<CampaignLevel>,
    briefing_mentor: Option<u16>,
    /// Java stops each briefing/debriefing voice when the screen closes.
    mission_narration: SoundHandle,
    /// Ход загрузки уровня 0..1 (`LoadingState.progress`) и что грузится.
    loading_progress: f32,
    loading_level: Option<CampaignLevel>,
    /// Выбор следующего существа по типу для кликов по карточкам
    /// (`CreatureCardManager.EventListener.selectionIndices`).
    hud_creature_selection: std::collections::HashMap<i16, usize>,
    /// Сыграный уровень для экрана дебрифинга (порт состояния Java
    /// `debriefingCampaignLevel`): заголовок, картинки и речь ментора.
    debrief_level: Option<CampaignLevel>,
    /// Запущенная дочерняя игра: пока она идёт, окно меню скрыто.
    game: Option<PendingGame>,
    /// Незаписанная победа и её временный файл остаются до успешного повтора.
    pending_win: Option<(CampaignLevel, PathBuf)>,
    next_win_retry: Instant,
    startup_error: Option<String>,
    /// Звуковой движок; `None` — звук недоступен, меню работает молча.
    audio: Option<AudioEngine>,
    /// Голоса фонового звукоряда (`FrontEndSounds` в Java).
    ambient: Vec<SoundHandle>,
    /// Играющая катсцена (порт `CutsceneState`); `None` — её нет.
    cutscene: Option<CutscenePlayer>,
    /// Момент прошлого обновления катсцены (для `dt`).
    cutscene_last: Instant,
    /// После катсцены показать дебрифинг победы (иначе — `start`).
    cutscene_to_debriefing: bool,
    /// Индекс уже загруженного в кеш кадра ролика.
    cutscene_frame: Option<usize>,
    /// Размер последнего загруженного кадра для letterbox.
    cutscene_frame_size: Option<(u32, u32)>,
    /// Очередь следующих роликов intro (`BullfrogIntro.tgq` -> `INTRO.TGQ`).
    cutscene_queue: Vec<CutsceneDef>,
    frontend_motion: Option<FrontendMotion>,
    /// Локальное лобби (`LobbyState` + `LocalLobby`): участники, карта,
    /// готовность. Создаётся при `startSkirmish`, живёт до запуска уровня.
    lobby: Option<LocalLobby>,
    /// Выбранная строка таблиц лобби (`playersTable`, `mapsTable`).
    lobby_selection: usize,
    map_selection: usize,
    custom_mpd_maps: Vec<MapEntry>,
    custom_mpd_selection: usize,
}

/// Дочерний процесс уровня: итог читается после его выхода.
struct PendingGame {
    child: std::process::Child,
    recorded: bool,
    outcome: LevelOutcome,
    elapsed: Option<i32>,
    level: CampaignLevel,
    result_path: PathBuf,
    /// Файл этапов загрузки (`OPENKEEPER_PROGRESS_FILE`): дочерний
    /// процесс пишет честный процент, меню двигает полосу.
    progress_path: PathBuf,
}

#[cfg(windows)]
impl MenuApp {
    /// Собрать меню: разметка, ассеты и прогресс. `None` — ошибка разметки.
    fn new(dk2_root: PathBuf, assets: MenuAssets, skip_intro: bool) -> Option<MenuApp> {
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
        // Попап подтверждения не собирается `UiDocument` (это `<popup>`),
        // поэтому добавляем его синтетическим экраном с оригинальными текстами.
        doc.screens.push(confirm_screen());
        apply_texts(&mut doc, &assets);
        prepare_extra_screens(&mut doc);

        // Оригинальные EngineTextures нужны только для команд-картинок;
        // логотип кладём в кеш вручную (он лежит в Data/FrontEnd.WAD).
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

        // Звук меню не критичен: без движка окно и ввод работают как раньше.
        let progress = load_progress();
        let settings = MenuSettings::load(&progress);
        Some(MenuApp {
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
            frontend: None,
            frontend_tried: false,
            spot_hover: None,
            scene: Scene {
                vertices: Vec::new(),
                batches: Vec::new(),
                has_animations: false,
                static_vertex_count: 0,
            },
            start: Instant::now(),
            capture: std::env::var_os("OPENKEEPER_MENU_SHOT").map(PathBuf::from),
            dk2_root,
            assets,
            progress,
            pending_output: settings.output,
            pending_display: settings.display,
            settings,
            dragging_slider: None,
            credits_scroll: 0.0,
            credits_last: Instant::now(),
            cutscene_return: None,
            pending: None,
            briefing_mentor: None,
            mission_narration: SoundHandle::NONE,
            loading_progress: 0.0,
            loading_level: None,
            hud_creature_selection: std::collections::HashMap::new(),
            game: None,
            pending_win: None,
            next_win_retry: Instant::now(),
            startup_error: None,
            audio: None,
            ambient: Vec::new(),
            cutscene: None,
            cutscene_last: Instant::now(),
            cutscene_to_debriefing: false,
            cutscene_frame: None,
            cutscene_frame_size: None,
            cutscene_queue: Vec::new(),
            frontend_motion: None,
            skip_intro,
            lobby: None,
            lobby_selection: 0,
            map_selection: 0,
            custom_mpd_maps: Vec::new(),
            custom_mpd_selection: 0,
            debrief_level: None,
            choices: Vec::new(),
            choice: 0,
            debrief_won: false,
            mission_seconds: 0,
        })
    }

    fn init_renderer(&mut self) -> Result<(), String> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let window = self.window.as_ref().ok_or("Окно главного меню не создано.")?;
        let size = window.inner_size();
        let handle = window.window_handle()
            .map_err(|error| format!("Не удалось получить дескриптор окна меню: {error}"))?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return Err("Окно главного меню не поддерживает Win32.".to_string());
        };
        let hwnd = windows::Win32::Foundation::HWND(win32.hwnd.get() as *mut core::ffi::c_void);
        let mut renderer = d3d9::Renderer::with_display(
            hwnd, size.width.max(1), size.height.max(1), self.settings.display,
        ).map_err(|error| format!(
            "Не удалось запустить главное меню Direct3D 9: {error}\nПроверьте драйвер видеокарты и настройки разрешения."
        ))?;
        renderer.set_hud_enabled(false);
        // Не запускаем интро или звук, пока устройство не смогло вывести кадр.
        renderer.render_frame(&self.camera, &self.scene, None, CLEAR, None, None, None)
            .map_err(|error| format!("Не удалось вывести первый кадр меню Direct3D 9: {error}\nПроверьте драйвер видеокарты и настройки разрешения."))?;
        log::warn!("D3D9 адаптер: {}", d3d9::adapter_info());
        self.renderer = Some(renderer);
        window.request_redraw();
        Ok(())
    }

    fn init_audio(&mut self) {
        match AudioEngine::new(&self.dk2_root) {
            Ok(audio) => {
                audio.set_output_mode(self.settings.output);
                audio.set_volumes(self.settings.volumes());
                self.audio = Some(audio);
            }
            Err(error) => log::warn!("меню: звук недоступен: {error}"),
        }
    }

    /// Голос FRONT_END на новый кликабельный пункт (`onStartHover`).
    fn play_hover(&self) {
        if let Some(audio) = &self.audio {
            audio.play(FRONT_END, FRONT_END_HOVER, None);
        }
    }

    /// Клик по UI: пункт `menuText` — FRONT_END 0x30A, кнопки — как
    /// `MyControls.xml` (OBJECT_FE_PARCHMENT 0x30D/0x30E).
    fn play_click(&self, action: &str) {
        let Some(audio) = &self.audio else { return };
        let (category, event) = match action {
            "confirmNewCampaign()" | "startLevel(campaign)" => {
                (OBJECT_FE_PARCHMENT, FRONT_END_OK)
            }
            "cancelNewCampaign()" | "cancelLevelSelect()"
            | "doTransition(252,singlePlayer,274)" => {
                (OBJECT_FE_PARCHMENT, FRONT_END_BACK)
            }
            _ => (FRONT_END, FRONT_END_CLICK),
        };
        audio.play(category, event, None);
    }

    /// `FrontEndSounds.start`: два слоя ONE_SHOT_ATMOS и арка героя.
    fn start_ambient(&mut self) {
        if !self.ambient.is_empty() {
            return;
        }
        let Some(audio) = &self.audio else { return };
        // Оригинал запускает атмосферу дважды — глобальный слой и фронтенд.
        let handles = [
            audio.play(ONE_SHOT_ATMOS, AMBIENT_BED, None),
            audio.play(ONE_SHOT_ATMOS, AMBIENT_BED, None),
            // Арка прямо перед камерой: обе подложки слышны слушателю.
            audio.play(ROOM_HERO_GATE, AMBIENT_BED, None),
            audio.play(ROOM_HERO_GATE, AMBIENT_BED_2, None),
        ];
        self.ambient = handles
            .into_iter()
            .filter(|handle| !handle.is_none())
            .collect();
    }

    /// `FrontEndSounds.stop`.
    fn stop_ambient(&mut self) {
        let Some(audio) = &self.audio else {
            self.ambient.clear();
            return;
        };
        for handle in self.ambient.drain(..) {
            audio.stop(handle);
        }
    }

    fn stop_mission_narration(&mut self) {
        let handle = std::mem::replace(&mut self.mission_narration, SoundHandle::NONE);
        if let Some(audio) = self.audio.as_ref().filter(|_| !handle.is_none()) {
            audio.stop(handle);
        }
    }

    /// Выход: снять фоновые голоса и все голоса меню.
    fn shutdown_audio(&mut self) {
        self.stop_mission_narration();
        self.stop_ambient();
        let Some(audio) = &self.audio else { return };
        for category in [FRONT_END, OBJECT_FE_PARCHMENT, ONE_SHOT_ATMOS, ROOM_HERO_GATE] {
            audio.stop_all(category);
        }
    }

    /// Запустить катсцену (порт `playLevelWonCutscene` + `showCutscene`).
    ///
    /// Чёрный экран `cutscene` получает локализованное название ролика,
    /// речь ментора и TGQ-ролик играет [`CutscenePlayer`]. Звукоряд меню
    /// умолкает на время катсцены (Java отключает `FrontEndSounds`).
    fn start_cutscene(&mut self, def: CutsceneDef, to_debriefing: bool) {
        if self.doc.screen(CUTSCENE_SCREEN).is_none() {
            log::warn!("меню: в MainMenu.xml нет экрана cutscene");
            if to_debriefing {
                self.show_debriefing(true);
            } else {
                self.show_screen("start");
            }
            return;
        }
        log::warn!(
            "меню: катсцена {} (уровень {})",
            def.click,
            def.level
        );
        let movie_name = self.assets.substitute(&def.movie);
        let player = CutscenePlayer::open(&self.dk2_root, def, self.audio.as_ref());
        if let Some(screen) = self.doc.screen_mut(CUTSCENE_SCREEN) {
            screen.set_text("cutsceneMovieName", &movie_name);
        }
        self.stop_ambient();
        self.cutscene_frame = None;
        self.cutscene_frame_size = None;
        self.cutscene_to_debriefing = to_debriefing;
        self.cutscene_return = None;
        self.cutscene_last = Instant::now();
        self.cutscene = Some(player);
        self.show_screen(CUTSCENE_SCREEN);
    }

    /// Intro при запуске меню: `BullfrogIntro.tgq`, затем `INTRO.TGQ`
    /// (порт `Main.playIntro`). Отсутствующий ролик пропускается.
    fn start_intro(&mut self) {
        let bullfrog = CutsceneDef {
            level: 0,
            image: String::new(),
            click: "BullfrogIntro".to_string(),
            movie: String::new(),
            speech_id: None,
        };
        self.cutscene_queue.clear();
        if let Some(intro) = cutscene::cutscene(0).cloned() {
            self.cutscene_queue.push(intro);
        }
        self.start_cutscene(bullfrog, false);
    }

    /// Продвинуть катсцену на прошедшее время и завершить по `Done`.
    fn update_cutscene(&mut self) {
        let done = {
            let Some(player) = self.cutscene.as_mut() else {
                return;
            };
            let now = Instant::now();
            let dt = now
                .saturating_duration_since(self.cutscene_last)
                .as_secs_f32();
            self.cutscene_last = now;
            // Порт `SoundManager.isPlaying(speechHandle)`: без звукового
            // движка или при его отсутствии речь считается законченной.
            if player.phase() == Phase::Speech {
                let handle = player.speech_handle();
                let playing = match &self.audio {
                    Some(audio) if !handle.is_none() => audio.voice_is_live(handle),
                    _ => false,
                };
                if !playing {
                    player.finish_speech();
                    // Reading time starts after this frame detects the end of speech.
                    return;
                }
            }
            player.update_with_audio(dt, self.audio.as_ref());
            player.is_done()
        };
        if done {
            self.finish_cutscene();
        }
    }

    /// Катсцена закончилась: остановить речь и перейти к дебрифингу/меню.
    fn finish_cutscene(&mut self) {
        let to_debriefing = self.cutscene_to_debriefing;
        if let Some(player) = self.cutscene.take() {
            let handle = player.speech_handle();
            if !handle.is_none() {
                if let Some(audio) = &self.audio {
                    audio.stop(handle);
                }
            }
        }
        self.cutscene_frame = None;
        self.cutscene_frame_size = None;
        log::warn!("меню: катсцена закончена");
        if !self.cutscene_queue.is_empty() {
            let next = self.cutscene_queue.remove(0);
            self.start_cutscene(next, false);
            return;
        }
        // Ролик из extras/movies возвращает в свой список (не в start).
        if let Some(target) = self.cutscene_return.take() {
            self.start_ambient();
            self.show_screen(&target);
            return;
        }
        if to_debriefing {
            self.start_ambient();
            self.show_debriefing(true);
        } else {
            self.start_ambient();
            self.show_screen("start");
        }
    }

    /// Stop only the currently playing movie; its normal completion advances the intro queue.
    fn skip_cutscene_movie(&mut self) {
        if self.cutscene.as_mut().is_some_and(CutscenePlayer::skip_movie) {
            self.finish_cutscene();
        }
    }

    /// Загрузить 3D-фронтенд ровно один раз. Камеру здесь не ставим: в
    /// Java фронтенд смотрит свип-камерой (`EnginePath*` из Paths.WAD,
    /// `MainMenuState.loadCameraStartLocation`), а не GAME-пресетом
    /// уровня — его применяет [`Self::open_campaign_level`] при входе
    /// на экран карты.
    fn ensure_frontend(&mut self) {
        if self.frontend.is_some() || self.frontend_tried {
            return;
        }
        self.frontend_tried = true;
        let frontend = match Frontend::load(&self.dk2_root) {
            Ok(frontend) => frontend,
            Err(error) => {
                log::warn!("меню: 3D-карта недоступна ({error}) — fallback briefing");
                return;
            }
        };
        log::warn!("меню: 3D-карта загружена");
        self.frontend = Some(frontend);
    }

    fn sweep_entries(&self, path_name: &str) -> Option<Vec<KcsEntry>> {
        let wad_path = ok_assets::kwd::resolve_real_file_name(
            &self.dk2_root, Path::new("Data/Paths.WAD"),
        ).ok()?;
        let wad = WadFile::open(&wad_path).ok()?;
        let target = format!("{path_name}.KCS");
        let name = wad.wad_file_entries().find(|entry| entry.eq_ignore_ascii_case(&target))?;
        let data = wad.get_file_data(name).ok()?;
        Some(KcsFile::parse(&data).ok()?.entries)
    }

    fn sweep_entry(&self, path_name: &str, first: bool) -> Option<KcsEntry> {
        let entries = self.sweep_entries(path_name)?;
        if first { entries.first().copied() } else { entries.last().copied() }
    }

    fn transition_to(&mut self, path: u16, target: &str, static_path: Option<u16>) {
        if self.doc.screen(target).is_none() {
            return;
        }
        self.ensure_frontend();
        let motion = if self.capture.is_none() {
            self.frontend.as_ref().and_then(|frontend| {
                let [x, z] = frontend_start_tile(frontend);
                let entries = self.sweep_entries(&format!("EnginePath{path}"))?;
                FrontendMotion::new(
                    &FrontendTransition { path, target, static_path }, entries,
                    [x, ok_game::world::FLOOR_HEIGHT, z], self.camera.clone(), Instant::now(),
                )
            })
        } else {
            None
        };
        if let Some(motion) = motion {
            self.show_screen("empty");
            motion.sample(0.0, &mut self.camera);
            self.frontend_motion = Some(motion);
        } else {
            // Keep the menu usable with missing original assets.
            if let Some(id) = static_path {
                self.apply_camera_sweep(&format!("EnginePath{id}"), true);
                self.show_screen_with_camera(target, false);
            } else {
                self.show_screen(target);
            }
        }
    }

    fn update_frontend_motion(&mut self) {
        let Some(motion) = self.frontend_motion.take() else { return };
        if !motion.sample(motion.started.elapsed().as_secs_f32(), &mut self.camera) {
            self.frontend_motion = Some(motion);
        } else {
            if let Some(id) = motion.static_path {
                self.apply_camera_sweep(&format!("EnginePath{id}"), true);
            }
            self.show_screen_with_camera(&motion.target, false);
        }
    }

    /// Поставить камеру на запись свипа от стартовой точки игрока
    /// фронтенда (`starting_camera_x/y` + `FLOOR_HEIGHT`), как
    /// `MainMenuState.loadCameraStartLocation(transition)`
    /// + `Cinematic.applyCameraSweepEntry`.
    fn apply_camera_sweep(&mut self, path_name: &str, first: bool) {
        let Some(frontend) = &self.frontend else {
            return;
        };
        let start_tile = frontend_start_tile(frontend);
        let start_location = [
            start_tile[0],
            ok_game::world::FLOOR_HEIGHT,
            start_tile[1],
        ];
        match self.sweep_entry(path_name, first) {
            Some(entry) => {
                self.camera.apply_sweep_entry(&entry, start_location);
                log::warn!(
                    "меню: камера — {path_name} (первая={first}), глаз {:?}",
                    self.camera.eye
                );
            }
            None => {
                log::warn!("меню: свип {path_name} недоступен — камера без изменений");
            }
        }
    }

    /// Открыть выбор уровня: 3D-карта, либо прежний прямой брифинг.
    ///
    /// Порт `newCampaign`/`confirmNewCampaign`: Java идёт переходом
    /// `EnginePath251` на `selectCampaignLevel` без статического свипа,
    /// поэтому камера остаётся на последней записи 251.
    fn open_campaign_level(&mut self) {
        self.pending = None;
        self.transition_to(251, SELECT_SCREEN, None);
    }

    /// Пересчитать действие под указателем и залогировать смену hover.
    fn update_hover(&mut self) {
        let Some(position) = self.cursor else {
            self.hovered = None;
            self.spot_hover = None;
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
        let ui_hit = next.is_some();
        if next != self.hovered {
            if let Some(action) = &next {
                log::debug!("меню: hover {action}");
                // Повтор на тот же пункт не звучит: сравнение выше.
                self.play_hover();
            }
            self.hovered = next;
        }
        // UI приоритетнее карты; на карте — ближайший playable-спот.
        self.spot_hover = if self.screen == SELECT_SCREEN && !ui_hit {
            self.picked_level()
                .and_then(|level| self.frontend.as_ref()?.spot_index(&level))
        } else {
            None
        };
    }

    /// Луч из камеры через указатель (те же оси/аспект, что у кадра).
    fn pointer_ray(&self) -> Option<([f32; 3], [f32; 3])> {
        let position = self.cursor?;
        let size = self.window.as_ref()?.inner_size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        let ndc = [
            (2.0 * position.x / f64::from(size.width) - 1.0) as f32,
            (1.0 - 2.0 * position.y / f64::from(size.height)) as f32,
        ];
        let renderer = self.renderer.as_ref()?;
        let ray = renderer.cursor_ray(&self.camera, ndc);
        Some((self.camera.eye, ray))
    }

    /// Уровень 3D-карты под указателем (порт `MainMenuInteraction`).
    fn picked_level(&self) -> Option<CampaignLevel> {
        let frontend = self.frontend.as_ref()?;
        let (origin, direction) = self.pointer_ray()?;
        frontend.pick(origin, direction)
    }

    fn campaign_buttons(&self, w: f32, h: f32) -> Vec<([f32; 4], String, i8)> {
        let y = h - 50.0;
        let cx = (w * 0.5).max(310.0).min(w - 175.0);
        let button = |offset: f32, width, label: &str, action| {
            ([cx + offset, y, width, 40.0], label.to_owned(), action)
        };
        match self.screen.as_str() {
            SELECT_SCREEN => {
                let Some(level) = self.choices.get(self.choice) else { return Vec::new() };
                let mark = if self.progress.level_status(level) == LevelStatus::Completed { " +" } else { "" };
                let label = format!("{}{}  [Enter]", level.file_name(), mark);
                let mut buttons = vec![button(-113., 226., &label, 0)];
                let columns = self.choices.len().min(4);
                let rows = self.choices.len().div_ceil(columns);
                let cell = (w / 4.5).min(180.);
                let pitch = ((h - 150.) / rows as f32).clamp(32., 60.);
                for (i, mission) in self.choices.iter().enumerate() {
                    let x = w * 0.5 + ((i % columns) as f32 - columns as f32 * 0.5) * cell;
                    let top = (h - 60. - rows as f32 * pitch) * 0.5 + (i / columns) as f32 * pitch;
                    let done = self.progress.level_status(mission) == LevelStatus::Completed;
                    let name = if mission.kind == LevelType::Secret {
                        format!("Секретный уровень {}", mission.level)
                    } else {
                        mission.file_name().replacen("Level", "Миссия ", 1)
                    };
                    let title = format!("{}{}", name, if done { " +" } else { "" });
                    buttons.push(([x + 3., top, cell - 6., pitch - 5.], title, i as i8 + 3));
                }
                if self.choices.len() > 1 {
                    buttons.push(button(-165., 48., "<", -1));
                    buttons.push(button(117., 48., ">", 1));
                }
                buttons
            }
            BRIEFING_SCREEN => vec![button(-135., 270., "Начать миссию  [Enter]", 0)],
            "debriefing" => {
                let campaign = self.debrief_level.as_ref().is_some_and(|l| l.kind == LevelType::Level);
                let label = if !campaign { "OK" } else if !self.debrief_won { "Повторить" }
                    else if self.progress.next_playable_level() > LAST_LEVEL { "Кампания пройдена" }
                    else { "Продолжить" };
                let mut buttons = vec![button(-160., 214., label, 0)];
                if campaign { buttons.push(button(60., 100., "Карта", 2)); }
                buttons
            }
            _ => Vec::new(),
        }
    }

    fn campaign_action(&mut self, action: i8) {
        if self.screen == SELECT_SCREEN {
            if self.choices.is_empty() { return; }
            if action >= 3 {
                self.choice = (action - 3) as usize;
                self.select_campaign(self.choices[self.choice].clone());
            } else if action == 0 {
                self.select_campaign(self.choices[self.choice].clone());
            } else {
                self.choice = (self.choice as isize + action as isize)
                    .rem_euclid(self.choices.len() as isize) as usize;
            }
        } else if self.screen == "debriefing" {
            let Some(level) = self.debrief_level.clone().filter(|l| l.kind == LevelType::Level) else {
                self.cancel_level_select();
                return;
            };
            let next = self.progress.next_playable_level();
            if action == 2 {
                self.open_campaign_level();
            } else if !self.debrief_won {
                self.select_campaign(level);
            } else if next > LAST_LEVEL {
                self.show_screen("singlePlayer");
            } else if !variations(next).is_empty() {
                self.open_campaign_level();
            } else {
                self.select_level(next);
            }
        } else if self.screen == BRIEFING_SCREEN && action == 0 {
            self.begin_pending_level();
        }
    }

    fn click(&mut self, event_loop: &ActiveEventLoop) {
        let Some(position) = self.cursor else { return };
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        for ([x, y, w, h], _, action) in self.campaign_buttons(size.width as f32, size.height as f32) {
            if (x..x+w).contains(&(position.x as f32)) && (y..y+h).contains(&(position.y as f32)) {
                self.campaign_action(action);
                return;
            }
        }
        let action = self.doc.screen(&self.screen).and_then(|screen| {
            screen.layout(size.width as f32, size.height as f32);
            screen.hit(position.x as f32, position.y as f32)
        });
        if let Some(action) = action {
            // Звук клика — до dispatch: смена экрана не должна его обрывать.
            self.play_click(&action);
            let kind = self
                .doc
                .screen(&self.screen)
                .and_then(|screen| find_node(&screen.root, &action))
                .and_then(|node| node.attrs.get("name"))
                .map(|name| name.trim().to_string());
            match kind.as_deref() {
                Some("dropDown") if self.screen == OPTIONS_SOUND && action == "audioOutputMode" => {
                    self.pending_output = self.pending_output.cycle();
                    if let Some(screen) = self.doc.screen(OPTIONS_SOUND) {
                        screen.set_drop_down_value(&action, self.pending_output.label());
                    }
                    return;
                }
                Some("dropDown") if self.screen == OPTIONS_GRAPHICS => {
                    if !DisplaySettings::CONTROLS.contains(&action.as_str()) {
                        return;
                    }
                    self.pending_display.change(&action, self.window.as_ref());
                    if let Some(screen) = self.doc.screen(OPTIONS_GRAPHICS) {
                        screen.set_drop_down_value(&action, &self.pending_display.label(&action));
                        screen.set_drop_down_value("refreshRate", &self.pending_display.label("refreshRate"));
                    }
                    return;
                }
                Some("horizontalSlider") => {
                    self.dragging_slider = Some(action);
                    self.drag_slider_to(position.x as f32);
                    return;
                }
                Some("checkbox") => {
                    if let Some(screen) = self.doc.screen(&self.screen) {
                        let checked = screen.is_checked(&action);
                        screen.set_checked(&action, !checked);
                        if self.screen == OPTIONS_GRAPHICS && action == "fullscreen" {
                            self.pending_display.fullscreen = !checked;
                            screen.set_drop_down_value("refreshRate", &self.pending_display.label("refreshRate"));
                        }
                    }
                    return;
                }
                _ => {}
            }
            self.dispatch(event_loop, &action);
            return;
        }
        // Клик мимо UI на 3D-карте: выбрать playable-уровень.
        if self.screen == SELECT_SCREEN {
            if let Some(level) = self.picked_level() {
                log::warn!("меню: карта — выбран {}", level.file_name());
                self.select_campaign(level);
            }
        }
    }

    /// Поставить ползунок по координате x указателя.
    fn drag_slider_to(&mut self, x: f32) {
        let Some(id) = self.dragging_slider.clone() else {
            return;
        };
        let Some(screen) = self.doc.screen(&self.screen) else {
            return;
        };
        let Some(rect) = screen.rect(&id) else { return };
        if rect[2] > 0.0 {
            let fraction = ((x - rect[0]) / rect[2]).clamp(0.0, 1.0);
            screen.set_slider_value(&id, fraction);
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// `goToScreen(X)` переключает экран; `quitGame`/`quitToOS` — выход.
    fn dispatch(&mut self, event_loop: &ActiveEventLoop, action: &str) {
        match action {
            "quitToOS()" => {
                self.stop_game();
                event_loop.exit();
                return;
            }
            "newCampaign()" => {
                self.new_campaign();
                return;
            }
            "confirmNewCampaign()" => {
                self.confirm_new_campaign();
                return;
            }
            "cancelNewCampaign()" => {
                log::warn!("меню: новая кампания отменена");
                self.show_screen("singlePlayer");
                return;
            }
            "startSkirmish()" => {
                self.start_skirmish();
                return;
            }
            "startLevel(campaign)" => {
                self.begin_pending_level();
                return;
            }
            "cancelLevelSelect()" => {
                self.cancel_level_select();
                return;
            }
            "applySoundSettings()" => {
                self.commit_sound_settings();
                return;
            }
            "applyControlSettings()" => {
                self.commit_control_settings();
                return;
            }
            "applyGraphicsSettings()" => {
                if let Some(screen) = self.doc.screen(OPTIONS_GRAPHICS) {
                    self.pending_display.fullscreen = screen.is_checked("fullscreen");
                    self.pending_display.vsync = screen.is_checked("verticalSync");
                    self.pending_display.gamma = screen.is_checked("gammaCorrection");
                    if let Some(renderer) = &mut self.renderer {
                        if let Err(error) = renderer.apply_display(self.pending_display) {
                            log::error!("меню: {error}");
                            return;
                        }
                    }
                    if let Some(window) = &self.window {
                        self.pending_display.apply_window(window, (1024.0, 768.0));
                    }
                    self.settings.display = self.pending_display;
                    self.save_settings();
                }
                self.show_screen(OPTIONS_MAIN);
                return;
            }
            "restartCredits()" => {
                self.restart_credits();
                return;
            }
            // Лобби: готовность, добавление/удаление ИИ, смена типа ИИ,
            // случайная карта, отмена.
            "setPlayerReady()" => {
                self.set_player_ready();
                return;
            }
            "addComputerPlayer()" => {
                if let Some(lobby) = self.lobby.as_mut() {
                    lobby.add_player(true, None);
                }
                self.refresh_lobby();
                return;
            }
            "kickPlayer()" => {
                if let Some(lobby) = self.lobby.as_mut() {
                    if let Some(player) = lobby.players.get(self.lobby_selection) {
                        // Человека лобби не выкидывает (`isAi` в Java:
                        // только ИИ по выбранной строке).
                        if player.ai {
                            let id = player.client_id;
                            lobby.remove_player(id);
                        }
                    }
                }
                self.refresh_lobby();
                return;
            }
            "changeAI()" => {
                if let Some(lobby) = self.lobby.as_mut() {
                    if let Some(player) = lobby.players.get(self.lobby_selection) {
                        let id = player.client_id;
                        lobby.change_ai(id);
                    }
                }
                self.refresh_lobby();
                return;
            }
            "selectRandomMap()" => {
                if let Some(lobby) = self.lobby.as_mut() {
                    lobby.select_random_map();
                    self.map_selection = lobby.maps().iter().position(|m|
                        lobby.map.as_ref().is_some_and(|selected| selected.file == m.file)).unwrap_or(0);
                }
                self.refresh_lobby();
                return;
            }
            "mapSelected()" => {
                if let Some(lobby) = self.lobby.as_mut() {
                    lobby.select_map(self.map_selection);
                }
                self.show_screen(SKIRMISH_LOBBY_SCREEN);
                return;
            }
            "cancelMapSelection()" => {
                if let Some(lobby) = &self.lobby {
                    self.map_selection = lobby.maps().iter().position(|m|
                        lobby.map.as_ref().is_some_and(|selected| selected.file == m.file)).unwrap_or(0);
                }
                self.show_screen(SKIRMISH_LOBBY_SCREEN);
                return;
            }
            "cancelMultiplayer()" => {
                // `cancelMultiplayer` без сети: назад в singlePlayer.
                self.lobby = None;
                self.show_screen("singlePlayer");
                return;
            }
            // `selectMPDLevel(N)`: брифинг MPD-уровня, как у кампании.
            action if action.starts_with("selectMPDLevel(") => {
                if let Some(number) = action
                    .strip_prefix("selectMPDLevel(")
                    .and_then(|rest| rest.strip_suffix(')'))
                    .and_then(|number| number.parse::<u8>().ok())
                {
                    self.select_campaign(CampaignLevel::new(LevelType::MPD, number));
                }
                return;
            }
            _ => {}
        }
        if let Some(index) = action
            .strip_prefix("lobbySelectPlayer(")
            .and_then(|rest| rest.strip_suffix(')'))
            .and_then(|number| number.parse::<usize>().ok())
        {
            self.lobby_selection = index;
            self.refresh_lobby();
            return;
        }
        if let Some(index) = action
            .strip_prefix("lobbySelectMap(")
            .and_then(|rest| rest.strip_suffix(')'))
            .and_then(|number| number.parse::<usize>().ok())
        {
            self.map_selection = index;
            self.refresh_lobby();
            return;
        }
        if self.screen == OPTIONS_CONTROL {
            if let Some(page) = action.strip_prefix("keyboardPage(")
                .and_then(|rest| rest.strip_suffix(')'))
                .and_then(|page| page.parse::<usize>().ok())
            {
                prepare_keyboard_table(&mut self.doc, &self.assets.texts, page);
                return;
            }
        }
        if self.screen == CUSTOM_MPD_MAP_SCREEN {
            let index = |command: &str| action.strip_prefix(command)
                .and_then(|rest| rest.strip_suffix(')'))
                .and_then(|index| index.parse::<usize>().ok());
            if let Some(index) = index("selectCustomMpd(") {
                if let Some(map) = self.custom_mpd_maps.get(index) {
                    let level = CampaignLevel::custom_mpd(map.file.clone());
                    self.custom_mpd_selection = index;
                    self.select_campaign(level);
                }
                return;
            }
            if let Some(index) = index("pageCustomMpd(") {
                self.custom_mpd_selection = index.min(self.custom_mpd_maps.len().saturating_sub(1));
                fill_custom_mpd_map_screen(&mut self.doc, &self.custom_mpd_maps, self.custom_mpd_selection);
                return;
            }
        }
        if let Some(movie) = action
            .strip_prefix("playMovie(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            self.play_movie(movie);
            return;
        }
        if let Some(target) = action
            .strip_prefix("goToScreen(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            match target {
                "quitGame" | "quitToOS" => {
                    self.stop_game();
                    event_loop.exit()
                }
                other if self.doc.screen(other).is_some() => {
                    log::warn!("меню: экран {other}");
                    self.show_screen(other);
                }
                other => log::warn!("меню: нет экрана {other} в действии {action}"),
            }
            return;
        }
        if let Some(transition) = FrontendTransition::parse(action) {
            // This project deliberately keeps the multiplayer/network flow out of scope.
            if transition.target == "multiplayer" {
                self.show_screen(transition.target);
            } else {
                if transition.target == SELECT_SCREEN {
                    self.pending = None;
                }
                self.transition_to(transition.path, transition.target, transition.static_path);
            }
            return;
        }
        log::warn!("меню: неизвестное действие {action} (игнорируется)");
    }

    /// `LoadingState` меню: картинка загрузки (`LoadingScreen<W>x<H>.png` из
    /// `FrontEnd.WAD`), полоса прогресса и имена загружаемого из бандла
    /// уровня, подставляемые в шаблон `loading` как `progress`/`text`.
    fn prepare_loading_screen(&mut self, level: &CampaignLevel) {
        let Some(screen) = self.doc.screen_mut(LOADING_SCREEN) else {
            return;
        };
        let width = self
            .window
            .as_ref()
            .map(|window| window.inner_size().width.max(1))
            .unwrap_or(1024);
        let mut found = None;
        for name in loading_screen_names(width, japanese_loading_locale()) {
            if let Some((iw, ih, pixels)) = self.assets.frontend_image(&name) {
                self.textures.put(&name, iw, ih, logo_argb(&pixels));
                found = Some(name);
                break;
            }
            // A repack can also supply the image in the DAT texture cache.
            if self.textures.get(&name).is_some() {
                found = Some(name);
                break;
            }
        }
        if let Some(name) = found {
            screen.set_image("loadingImage", &name, [0.0, 0.0, 1.0, 1.0]);
            screen.set_visible("loadingImage", true);
        } else {
            screen.set_visible("loadingImage", false);
        }
        screen.set_text("loadingText", &level.file_name());
        screen.set_slider_value("loadingBar", self.loading_progress);
    }

    fn show_screen(&mut self, screen: &str) {
        self.show_screen_with_camera(screen, true);
    }

    fn show_screen_with_camera(&mut self, screen: &str, reset_camera: bool) {
        self.stop_mission_narration();
        let was_map = self.screen == SELECT_SCREEN;
        let is_map = screen == SELECT_SCREEN;
        if was_map && !is_map {
            if let Some(frontend) = &self.frontend {
                frontend.set_arrows_visible(false);
            }
        }
        self.screen = screen.to_string();
        self.hovered = None;
        self.spot_hover = None;
        self.dragging_slider = None;
        self.on_screen_start(screen);
        if reset_camera && matches!(screen, "start" | "singlePlayer" | BRIEFING_SCREEN) {
            self.ensure_frontend();
            match screen {
                "singlePlayer" => self.apply_camera_sweep("EnginePath274", true),
                BRIEFING_SCREEN => self.apply_camera_sweep("EnginePath251", false),
                _ => self.apply_camera_sweep("EnginePath250", true),
            }
        }
        if is_map {
            prepare_map_buttons(&mut self.doc);
            self.ensure_frontend();
            if reset_camera { self.apply_camera_sweep("EnginePath251", false); }
            self.choices = if self.frontend.is_none() {
                fallback_campaign_choices(&self.progress, crate::full_moon::is_full_moon_now())
            } else {
                campaign_choices(&self.progress)
            };
            self.choices.retain(|level| level.resolve_path(&self.dk2_root).is_file());
            self.choice = self.choices.iter().position(|level| level.kind == LevelType::Level
                && level.level == self.progress.next_playable_level())
                .unwrap_or_else(|| self.choices.len().saturating_sub(1));
            if let Some(frontend) = &self.frontend {
                let now = self.start.elapsed().as_secs_f32();
                frontend.set_arrows_visible(true);
                frontend.restart_highlight(now);
            }
        }
    }

    /// Действия `onStartScreen`: заполнить списки и значения из настроек.
    fn on_screen_start(&mut self, screen: &str) {
        let mentor_event = match screen {
            BRIEFING_SCREEN => self.briefing_mentor,
            "debriefing" => self.debrief_level.as_ref().and_then(|level| {
                cutscene::mentor_level_event_id(level.level, if self.debrief_won { 1 } else { 2 })
            }),
            _ => None,
        };
        if let Some((event, audio)) = mentor_event.zip(self.audio.as_ref()) {
            self.mission_narration = audio.play_speech(u32::from(event));
        }

        match screen {
            BRIEFING_SCREEN => {
                if let Some((window, page)) = self.window.as_ref().zip(self.doc.screen_mut(screen)) {
                    let size = window.inner_size();
                    reflow_briefing_objectives(page, &self.fonts, Some(&self.textures), size.width as f32, size.height as f32);
                }
            }
            SKIRMISH_LOBBY_SCREEN | SKIRMISH_MAP_SCREEN if self.lobby.is_some() => {
                self.refresh_lobby()
            }
            OPTIONS_GRAPHICS => {
                self.pending_display = self.settings.display;
                if let Some(page) = self.doc.screen_mut(OPTIONS_GRAPHICS) {
                    prepare_graphics_backend_ui(&mut page.root);
                    page.set_drop_down_value("openGl", "Direct3D 9");
                    page.set_checked("gammaCorrection", self.pending_display.gamma);
                    for key in ["resolution", "antialiasing", "anisotropicFiltering", "refreshRate", "bitDepth"] {
                        page.set_drop_down_value(key, &self.pending_display.label(key));
                    }
                    page.set_checked("fullscreen", self.pending_display.fullscreen);
                    page.set_checked("verticalSync", self.pending_display.vsync);
                }
            }
            OPTIONS_SOUND => {
                self.pending_output = self.settings.output;
                self.apply_settings_to_sound_screen();
            }
            OPTIONS_CONTROL => {
                prepare_keyboard_table(&mut self.doc, &self.assets.texts, 0);
                self.apply_settings_to_control_screen();
            }
            HISCORES_SCREEN => fill_hiscores(&mut self.doc, &self.dk2_root, &self.assets.texts),
            MOVIES_SCREEN => fill_movies(&mut self.doc, &self.progress, &self.assets),
            CREDITS_SCREEN => {
                self.credits_scroll = 0.0;
                self.credits_last = Instant::now();
                fill_credits(&mut self.doc, &self.assets.texts);
            }
            // `unlockMPDMaps`: уровень открыт, если предыдущий MPD пройден.
            "myPetDungeon" => unlock_mpd_maps(&mut self.doc, &self.progress),
            CUSTOM_MPD_MAP_SCREEN => {
                self.custom_mpd_maps = crate::campaign::list_custom_mpd_maps(&self.dk2_root);
                self.custom_mpd_selection = self.custom_mpd_selection.min(self.custom_mpd_maps.len().saturating_sub(1));
                fill_custom_mpd_map_screen(&mut self.doc, &self.custom_mpd_maps, self.custom_mpd_selection);
            }
            _ => {}
        }
    }

    /// Показать сохранённые громкости на экране звука (`setSoundSettingsToGUI`).
    fn apply_settings_to_sound_screen(&self) {
        let Some(screen) = self.doc.screen(OPTIONS_SOUND) else {
            return;
        };
        for (id, value) in [
            ("masterVolume", self.settings.master_volume),
            ("musicVolume", self.settings.music_volume),
            ("voiceVolume", self.settings.voice_volume),
            ("sfxVolume", self.settings.sfx_volume),
        ] {
            screen.set_slider_absolute(id, value);
        }
        screen.set_checked("musicEnabled", self.settings.music_enabled);
        screen.set_checked("voiceEnabled", self.settings.voice_enabled);
        screen.set_checked("sfxEnabled", self.settings.sfx_enabled);
        screen.set_drop_down_value("audioOutputMode", self.settings.output.label());
    }

    /// Показать сохранённые управление/скорость (`setControlSettingsToGUI`).
    fn apply_settings_to_control_screen(&self) {
        let Some(screen) = self.doc.screen(OPTIONS_CONTROL) else {
            return;
        };
        for (id, value) in [
            ("mouseSensitivity", self.settings.mouse_sensitivity),
            ("gameSpeed", self.settings.game_speed),
            ("scrollSpeed", self.settings.scroll_speed),
        ] {
            screen.set_slider_absolute(id, value);
        }
        screen.set_checked("invertMouse", self.settings.mouse_invert);
    }

    /// `applySoundSettings`: сохранить ползунки/чекбоксы и применить звук.
    fn commit_sound_settings(&mut self) {
        let Some(screen) = self.doc.screen(OPTIONS_SOUND) else {
            return;
        };
        for (id, target) in [
            ("masterVolume", &mut self.settings.master_volume),
            ("musicVolume", &mut self.settings.music_volume),
            ("voiceVolume", &mut self.settings.voice_volume),
            ("sfxVolume", &mut self.settings.sfx_volume),
        ] {
            if let Some(value) = screen.slider_absolute_value(id) {
                *target = value;
            }
        }
        self.settings.music_enabled = screen.is_checked("musicEnabled");
        self.settings.voice_enabled = screen.is_checked("voiceEnabled");
        self.settings.sfx_enabled = screen.is_checked("sfxEnabled");
        self.settings.output = self.pending_output;
        if let Some(audio) = &self.audio {
            audio.set_output_mode(self.settings.output);
            audio.set_volumes(self.settings.volumes());
        }
        self.save_settings();
        log::warn!("меню: настройки звука сохранены");
        self.show_screen(OPTIONS_MAIN);
    }

    /// OK экрана управления: сохранить скорости/чувствительность мыши.
    fn commit_control_settings(&mut self) {
        let Some(screen) = self.doc.screen(OPTIONS_CONTROL) else {
            return;
        };
        for (id, target) in [
            ("mouseSensitivity", &mut self.settings.mouse_sensitivity),
            ("gameSpeed", &mut self.settings.game_speed),
            ("scrollSpeed", &mut self.settings.scroll_speed),
        ] {
            if let Some(value) = screen.slider_absolute_value(id) {
                *target = value;
            }
        }
        self.settings.mouse_invert = screen.is_checked("invertMouse");
        self.save_settings();
        log::warn!("меню: настройки управления сохранены");
        self.show_screen(OPTIONS_MAIN);
    }

    /// Записать [`MenuSettings`] в `openkeeper.properties`.
    fn save_settings(&mut self) {
        self.settings.save(&mut self.progress);
        if let Err(error) = self.progress.save() {
            log::error!("меню: сохранить настройки: {error}");
        }
    }

    /// `playMovie`: ролик из списка (или `trailer` из extras).
    fn play_movie(&mut self, movie: &str) {
        let found = cutscene::cutscenes()
            .iter()
            .find(|def| def.click == movie)
            .cloned();
        let (def, return_screen) = match found {
            Some(def) => (def, MOVIES_SCREEN),
            None => (
                CutsceneDef {
                    level: 0,
                    image: String::new(),
                    click: movie.to_string(),
                    movie: movie.to_string(),
                    speech_id: None,
                },
                EXTRAS_SCREEN,
            ),
        };
        self.start_cutscene(def, false);
        if self.cutscene.is_some() {
            self.cutscene_return = Some(return_screen.to_string());
        }
    }

    /// Прокрутить титры (вызывается из `about_to_wait`).
    fn update_credits(&mut self) {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.credits_last)
            .as_secs_f32();
        self.credits_last = now;
        self.credits_scroll += dt * CREDITS_SCROLL_SPEED;
        // После последней строки титры начинаются заново.
        if self.credits_scroll > CREDITS_LENGTH {
            self.credits_scroll = 0.0;
        }
        apply_credits_scroll(&mut self.doc, self.credits_scroll);
    }

    /// `restartCredits`: сбросить прокрутку с начала.
    fn restart_credits(&mut self) {
        self.credits_scroll = 0.0;
        self.credits_last = Instant::now();
        apply_credits_scroll(&mut self.doc, 0.0);
    }

    /// Порт `newCampaign`: если прогресс уже есть — подтверждение сброса.
    fn new_campaign(&mut self) {
        let next = self.progress.next_playable_level();
        if next > 1 {
            log::warn!("меню: прогресс есть (следующий {next}) — confirmNewCampaign");
            self.show_screen("confirmNewCampaign");
            return;
        }
        self.open_campaign_level();
    }

    /// Порт `confirmNewCampaign`: сброс прогресса и выбор уровня на карте.
    fn confirm_new_campaign(&mut self) {
        // Не применять сброс, пока предыдущая победа ещё ожидает записи.
        if self.pending_win.is_some() {
            self.retry_pending_win(true);
            if self.pending_win.is_some() {
                return;
            }
        }
        reset_campaign_progress(&mut self.progress);
        if let Err(error) = self.progress.save() {
            log::error!("меню: сохранить сброс кампании: {error}");
        }
        log::warn!("меню: прогресс сброшен — карта кампании");
        self.open_campaign_level();
    }

    /// Порт `startSkirmish`: локальное лобби и переход на экран
    /// `skirmishLobby` (Java: `createLocalLobby` +
    /// `doTransition("271", "skirmishLobby", "273")`).
    fn start_skirmish(&mut self) {
        let maps = crate::campaign::list_maps(&self.dk2_root);
        let mut lobby = LocalLobby::new(maps);
        lobby.select_random_map();
        self.map_selection = lobby.selected_map_index().unwrap_or(0);
        self.lobby = Some(lobby);
        self.lobby_selection = 0;
        self.transition_to(271, SKIRMISH_LOBBY_SCREEN, Some(273));
    }

    /// Перезаполнить экраны лобби из состояния (`showSkirmishLobbyScreen`
    /// и `populateMapSelection`).
    fn refresh_lobby(&mut self) {
        let Some(lobby) = self.lobby.clone() else {
            return;
        };
        self.lobby_selection = self.lobby_selection.min(lobby.players.len().saturating_sub(1));
        fill_lobby_screen(&mut self.doc, &lobby, &self.assets.texts, self.lobby_selection);
        fill_map_select_screen(&mut self.doc, &lobby, &self.assets.texts, self.map_selection);
        if self.screen == SKIRMISH_MAP_SCREEN {
            set_map_thumbnail(&mut self.doc, &self.textures, &self.dk2_root, SKIRMISH_MAP_SCREEN,
                lobby.maps().get(self.map_selection));
        } else if self.screen == SKIRMISH_LOBBY_SCREEN {
            set_map_thumbnail(&mut self.doc, &self.textures, &self.dk2_root, SKIRMISH_LOBBY_SCREEN,
                lobby.map.as_ref());
        }
    }

    /// `setPlayerReady`: переключить готовность; когда готовы все, игра
    /// стартует с выбранной картой (`LobbyState.startGame`).
    fn set_player_ready(&mut self) {
        let Some(lobby) = self.lobby.as_mut() else {
            return;
        };
        lobby.toggle_ready();
        let start = lobby.all_ready().then(|| lobby.map.clone()).flatten();
        self.refresh_lobby();
        if let Some(map) = start {
            self.start_lobby_level(map);
        }
    }

    /// Схватка сразу запускает карту лобби без кампанийного брифинга.
    fn start_lobby_level(&mut self, map: MapEntry) {
        let name = map.file.file_stem().unwrap_or_default().to_string_lossy();
        self.pending = Some(CampaignLevel::with_variation(LevelType::Skirmish, 0, name));
        self.begin_pending_level();
    }

    /// Выбрать уровень и показать его брифинг (`showBriefing`), не запуская
    /// игру. Запуск — по кнопке `startLevel(campaign)`.
    fn select_level(&mut self, number: u8) {
        let level = choose_level(&self.dk2_root, number);
        self.select_campaign(level);
    }

    fn cancel_level_select(&mut self) {
        let kind = self.pending.take().map(|level| level.kind).or_else(|| {
            (self.screen == "debriefing")
                .then(|| self.debrief_level.as_ref().map(|level| level.kind)).flatten()
        });
        match kind {
            Some(LevelType::CustomMpd) => self.show_screen(CUSTOM_MPD_MAP_SCREEN),
            Some(LevelType::MPD) => self.show_screen("myPetDungeon"),
            Some(LevelType::Level | LevelType::Secret) => self.transition_to(254, SELECT_SCREEN, None),
            _ => self.transition_to(272, "singlePlayer", Some(274)),
        }
    }

    /// Показать брифинг выбранного уровня (клик по карте или fallback).
    fn select_campaign(&mut self, level: CampaignLevel) {
        log::warn!("меню: выбран {} — брифинг", level.file_name());
        self.briefing_mentor = fill_briefing(
            &mut self.doc,
            &self.assets,
            &self.textures,
            &self.dk2_root,
            &level,
        );
        let campaign = matches!(level.kind, LevelType::Level | LevelType::Secret);
        self.pending = Some(level);
        // Новая «карточка менеджера» в Java: выбор существ по типам с нуля.
        self.hud_creature_selection.clear();
        if campaign {
            self.transition_to(253, BRIEFING_SCREEN, None);
        } else {
            self.show_screen_with_camera(BRIEFING_SCREEN, false);
        }
    }

    /// `startLevel(campaign)`: запустить `pending` в дочернем процессе.
    fn begin_pending_level(&mut self) {
        if self.pending_win.is_some() {
            self.retry_pending_win(true);
            if self.pending_win.is_some() {
                return;
            }
        }
        let Some(level) = self.pending.take() else {
            log::warn!("меню: нет выбранного уровня для запуска");
            return;
        };
        log::warn!("меню: старт {}", level.file_name());
        // `LoadingState`: экран загрузки с картинкой, полосой и именами
        // загружаемого; уровень стартует сразу, прогресс приблизительный.
        self.loading_level = Some(level.clone());
        self.loading_progress = 0.0;
        self.prepare_loading_screen(&level);
        self.show_screen(LOADING_SCREEN);
        self.spawn_level(level);
    }

    /// Запустить KWD-уровень дочерним процессом, не блокируя event loop.
    ///
    /// Почему отдельный процесс: winit на Windows не даёт создать второй
    /// `EventLoop` в том же процессе, а `scene::run` создаёт свой. Меню
    /// скрывается до выхода игры, итог сообщается через
    /// `OPENKEEPER_RESULT_FILE` (см. `scene.rs`).
    fn spawn_level(&mut self, level: CampaignLevel) {
        let path = if level.kind == LevelType::Skirmish {
            let Some(map) = self.lobby.as_ref().and_then(|lobby| lobby.map.as_ref()) else {
                self.show_screen("start");
                return;
            };
            map.file.clone()
        } else {
            level.resolve_path(&self.dk2_root)
        };
        if !path.is_file() {
            crate::launch::show_error(&format!(
                "Файл уровня {} не найден. Проверьте папку установки DK2.", path.display()
            ));
            self.show_screen("start");
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                crate::launch::show_error(&format!("Не удалось найти исполняемый файл уровня: {error}"));
                self.show_screen("start");
                return;
            }
        };
        let result_path = result_file_path();
        let progress_path = level_progress_file_path();
        // Как Java PlayerState.endGame: попытка засчитывается только при
        // победе (см. finish_game), а не при запуске уровня.
        log::warn!("меню: игра {} ({})", level.file_name(), path.display());
        let mut command = std::process::Command::new(&exe);
        command.env_remove("OPENKEEPER_OPPONENTS").env_remove("OPENKEEPER_SECRET");
        if level.kind == LevelType::Skirmish {
            let Some(lobby) = self.lobby.take() else {
                self.show_screen("start");
                return;
            };
            command.env("OPENKEEPER_OPPONENTS", lobby.opponents());
        } else if CampaignProgress::located_secret_level(&level).is_some() {
            let secret = result_path.with_extension("secret");
            let _ = std::fs::remove_file(&secret);
            command.env("OPENKEEPER_SECRET", secret);
        }
        match command
            .arg("--dk2")
            .arg(&self.dk2_root)
            .arg("render")
            .arg(&path)
            .env("OPENKEEPER_RESULT_FILE", &result_path)
            .env("OPENKEEPER_PROGRESS_FILE", &progress_path)
            .env(crate::launch::STARTUP_ERROR_FILE, progress_path.with_extension("error"))
            .spawn()
        {
            Ok(child) => {
                // Окно меню остаётся видимым с полосой загрузки: честный
                // процент приходит из дочернего процесса, и меню прячется
                // только когда тот сообщает о готовности (100).
                self.stop_ambient();
                log::warn!("меню: игра запущена, pid {}", child.id());
                self.game = Some(PendingGame {
                    child,
                    recorded: false,
                    outcome: LevelOutcome::None,
                    elapsed: None,
                    level,
                    result_path,
                    progress_path,
                });
            }
            Err(error) => {
                crate::launch::show_error(&format!("Не удалось запустить уровень {}: {error}", level.file_name()));
                let _ = std::fs::remove_file(&result_path);
                let _ = std::fs::remove_file(&progress_path);
                self.show_screen("start");
            }
        }
    }

    /// Кадр экрана загрузки: полоса движется по этапам дочернего процесса
    /// (порт `LoadingState.setProgress` из потока загрузки уровня; этапы
    /// пишет `write_load_progress` в `scene.rs` через
    /// `OPENKEEPER_PROGRESS_FILE`). 100 — готовность: окно меню
    /// прячется, дальше игрока ведёт окно уровня.
    fn update_loading(&mut self) {
        if self.screen != LOADING_SCREEN || self.game.is_none() {
            return;
        }
        if let Some(game) = &self.game {
            if let Some(percent) = std::fs::read_to_string(&game.progress_path)
                .ok()
                .and_then(|text| parse_loading_progress(&text))
            {
                self.loading_progress = f32::from(percent) / 100.0;
            }
        }
        if let Some(screen) = self.doc.screen_mut(LOADING_SCREEN) {
            screen.set_slider_value("loadingBar", self.loading_progress);
        }
        if let Some(window) = &self.window {
            if self.loading_progress >= 1.0 {
                window.set_visible(false);
            } else {
                window.request_redraw();
            }
        }
    }

    fn observe_outcome(game: &mut PendingGame, code: Option<i32>) {
        if game.outcome != LevelOutcome::None {
            return;
        }
        // Обратный канал на случай, когда TEMP не позволил опубликовать итог.
        let fallback = LevelOutcome::from_exit_code(code);
        let (outcome, elapsed) = match read_level_outcome(&game.result_path) {
            Ok((LevelOutcome::None, _)) => (fallback, None),
            Ok(report) => report,
            Err(error) => {
                log::warn!("меню: результат {}: {error}", game.result_path.display());
                (fallback, None)
            }
        };
        if outcome != LevelOutcome::None {
            game.outcome = outcome;
            game.elapsed = elapsed;
        }
    }

    fn persist_observed_win(progress: &mut CampaignProgress, game: &mut PendingGame) {
        if game.outcome != LevelOutcome::Won || game.recorded || !game.level.kind.records_campaign_progress() {
            return;
        }
        match persist_campaign_win(progress.path(), &game.level) {
            Ok(next) => {
                game.recorded = true;
                *progress = next;
            }
            Err(error) => log::warn!("меню: сохранить победу {}: {error}", game.level.file_name()),
        }
    }

    /// Игра может ещё показывать итог или уже закрыться. Для обеих веток
    /// проверяем канал повторно и не сохраним одну победу дважды.
    fn poll_game(&mut self) {
        let now = Instant::now();
        let retry_due = now >= self.next_win_retry;
        if retry_due {
            self.next_win_retry = now + Duration::from_secs(1);
            self.retry_pending_win(false);
        }
        if let Some(game) = self.game.as_mut() {
            Self::observe_outcome(game, None);
            if retry_due {
                Self::persist_observed_win(&mut self.progress, game);
            }
            if CampaignProgress::located_secret_level(&game.level).is_some() {
                let path = game.result_path.with_extension("secret");
                if path.is_file() {
                    Self::collect_secret(&mut self.progress, &game.level, &path);
                }
            }
        }
        match self.game.as_mut().map(|game| game.child.try_wait()) {
            Some(Ok(Some(status))) => {
                if let Some(mut game) = self.game.take() {
                    Self::observe_outcome(&mut game, status.code());
                    let failure = if game.outcome == LevelOutcome::None && !status.success() {
                        Some(std::fs::read_to_string(game.progress_path.with_extension("error"))
                            .unwrap_or_else(|_| format!(
                                "Не удалось запустить уровень {} ({status}). Проверьте файлы DK2 и драйвер видеокарты.",
                                game.level.file_name()
                            )))
                    } else {
                        None
                    };
                    self.finish_game(game, failure);
                }
            }
            Some(Err(error)) => {
                if let Some(mut game) = self.game.take() {
                    let _ = game.child.kill();
                    let code = game.child.wait().ok().and_then(|status| status.code());
                    Self::observe_outcome(&mut game, code);
                    self.finish_game(game, Some(format!("Связь с уровнем потеряна: {error}")));
                }
            }
            None | Some(Ok(None)) => {}
        }
    }

    /// Игра завершилась: показать окно меню и экран итога.
    fn finish_game(&mut self, mut game: PendingGame, failure: Option<String>) {
        // Without a simulation timestamp (legacy result or exit-code
        // fallback), keep Java's empty-time value instead of wall clock.
        self.mission_seconds = game.elapsed.unwrap_or(0);
        // Пауза дочерней игры пишет тот же файл, что и меню.
        if let Ok(latest) = CampaignProgress::load(self.progress.path()) {
            self.progress = latest;
            self.settings = MenuSettings::load(&self.progress);
            if let Some(audio) = &self.audio {
                audio.set_output_mode(self.settings.output);
                audio.set_volumes(self.settings.volumes());
            }
        }
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.focus_window();
            window.request_redraw();
        }
        // Предмет мог быть взят между последним опросом и завершением процесса.
        let secret = game.result_path.with_extension("secret");
        if secret.is_file() {
            Self::collect_secret(&mut self.progress, &game.level, &secret);
        }
        Self::persist_observed_win(&mut self.progress, &mut game);
        if game.outcome == LevelOutcome::Won && !game.recorded && game.level.kind.records_campaign_progress() {
            self.pending_win = Some((game.level.clone(), game.result_path));
            self.show_win_write_error();
        } else {
            let _ = std::fs::remove_file(&game.result_path);
        }
        let _ = std::fs::remove_file(&game.progress_path);
        let _ = std::fs::remove_file(game.progress_path.with_extension("error"));
        match game.outcome {
            LevelOutcome::Won => {
                self.debrief_level = Some(game.level.clone());
                if !game.level.kind.records_campaign_progress() {
                    self.start_ambient();
                    self.show_debriefing(true);
                    return;
                }
                // Порт `pendingCutsceneLevel`: катсцена победы только у
                // кампанейного уровня типа Level, затем дебрифинг.
                let level_cutscene = if game.level.kind == LevelType::Level {
                    cutscene::cutscene(game.level.level).cloned()
                } else {
                    None
                };
                match level_cutscene {
                    Some(def) => self.start_cutscene(def, true),
                    None => {
                        self.start_ambient();
                        self.show_debriefing(true);
                    }
                }
            }
            // Поражение: Java показывает только дебрифинг, прогресс и
            // попытки не трогаются.
            LevelOutcome::Lost => {
                self.debrief_level = Some(game.level.clone());
                self.start_ambient();
                self.show_debriefing(false);
            }
            LevelOutcome::None => {
                log::warn!(
                    "меню: {} закрыт без результата — start",
                    game.level.file_name()
                );
                self.show_screen("start");
                if let Some(error) = failure {
                    crate::launch::show_error(&error);
                }
                self.start_ambient();
            }
        }
    }

    fn show_win_write_error(&self) {
        crate::launch::show_error(&format!(
            "Уровень пройден, но записать прогресс пока не удалось. Проверьте доступ и свободное место для файла {}. Оставьте меню открытым: запись повторяется автоматически.",
            self.progress.path().display(),
        ));
    }

    fn retry_pending_win(&mut self, show_error: bool) {
        let Some((level, result_path)) = &self.pending_win else { return };
        match persist_campaign_win(self.progress.path(), level) {
            Ok(next) => {
                self.progress = next;
                let _ = std::fs::remove_file(result_path);
                self.pending_win = None;
            }
            Err(error) if show_error => {
                log::warn!("меню: повтор сохранения победы {}: {error}", level.file_name());
                self.show_win_write_error();
            }
            Err(_) => {}
        }
    }

    fn collect_secret(progress: &mut CampaignProgress, level: &CampaignLevel, path: &Path) {
        if !path.is_file() {
            return;
        }
        let Ok(mut next) = CampaignProgress::load(progress.path()) else { return };
        if next.discover_secret_level(level) {
            if let Err(error) = next.save() {
                log::error!("меню: сохранить секрет: {error}");
                return;
            }
            *progress = next;
        }
        let _ = std::fs::remove_file(path);
    }

    /// Дебрифинг с итогом (`fillDebriefingScreen`) или `start`, если его нет.
    fn show_debriefing(&mut self, won: bool) {
        self.debrief_won = won;
        if fill_debriefing(&mut self.doc, &self.assets.texts, won) {
            // Заголовок (`GameLevel.getTitle`), картинки целей и речь
            // ментора — как в Java для сыгранного уровня.
            if let Some(level) = self.debrief_level.clone() {
                // Попытки на уровне (единственная строка статистики, которая
                // есть в прогрессе); остальные счётчики Java тоже оставляет
                // заглушками "?" — их данные приходят от игрового сервера.
                if let Some(screen) = self.doc.screen_mut("debriefing") {
                    screen.set_text("attemptsAtLevel", &self.progress.level_attempts(&level).to_string());
                    screen.set_text("timeTaken", &time_to_string(self.mission_seconds));
                }
                let info = load_briefing_level_info(&level, &self.dk2_root);
                let base = briefing_image_base(&level, info.as_ref());
                if let Some(bundle) = load_briefing_bundle(&self.assets, &level, info.as_ref()) {
                    let level_name = bundle.get(&0).cloned().unwrap_or_default();
                    let subtitle = bundle.get(&1).cloned().unwrap_or_default();
                    let title = if level_name.is_empty() {
                        subtitle
                    } else {
                        format!("\"{level_name}\" - {subtitle}")
                    };
                    if let Some(screen) = self.doc.screen_mut("debriefing") {
                        screen.set_text("dLevelTitle", &title);
                    }
                }
                if let Some(screen) = self.doc.screen_mut("debriefing") {
                    hide_briefing_image(screen, "dMainObjectiveImage");
                    hide_briefing_image(screen, "dSubObjectiveImage");
                }
                let legacy_base = briefing_legacy_image_base(info.as_ref());
                if let Some(texture) = briefing_image(&self.assets, &self.textures, &base, legacy_base, 0) {
                    if let Some(screen) = self.doc.screen_mut("debriefing") {
                        show_briefing_image(screen, "dMainObjectiveImage", &texture);
                    }
                }
                if level.kind == LevelType::Level {
                    if let Some(texture) = briefing_image(&self.assets, &self.textures, &base, legacy_base, 1) {
                        if let Some(screen) = self.doc.screen_mut("debriefing") {
                            show_briefing_image(screen, "dSubObjectiveImage", &texture);
                        }
                    }
                }
            }
            self.show_screen("debriefing");
        } else {
            self.show_screen("start");
        }
    }

    /// Остановить дочернюю игру (при выходе из меню) и убрать её результат.
    fn stop_game(&mut self) {
        let Some(mut game) = self.game.take() else {
            return;
        };
        let _ = game.child.kill();
        let code = game.child.wait().ok().and_then(|status| status.code());
        Self::observe_outcome(&mut game, code);
        Self::persist_observed_win(&mut self.progress, &mut game);
        if game.outcome == LevelOutcome::Won && !game.recorded && game.level.kind.records_campaign_progress() {
            self.pending_win = Some((game.level.clone(), game.result_path));
        } else {
            let _ = std::fs::remove_file(&game.result_path);
        }
        let _ = std::fs::remove_file(&game.progress_path);
        let _ = std::fs::remove_file(game.progress_path.with_extension("error"));
        if let Some(window) = &self.window {
            window.set_visible(true);
        }
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let (width, height) = (size.width as f32, size.height as f32);
        if let Some(audio) = &self.audio {
            audio.set_listener_pose(
                ok_audio::Position::new(self.camera.eye[0], self.camera.eye[2]),
                self.camera.audio_right(),
            );
        }
        let Some(screen) = self.doc.screen(&self.screen) else {
            log::warn!("меню: экран {} не найден", self.screen);
            return;
        };
        let mut commands = screen.layout(width, height);
        if self.screen == SELECT_SCREEN {
            let title = if self.choices.is_empty() { "Карты кампании не найдены" } else { "Выберите миссию" };
            commands.push(DrawCommand { rect: [0., 8., width, 52.], kind: DrawKind::Text {
                text: title.into(), font: "Frontend20".into(), size: 24, color: 0xffff_d377,
                halign: ok_ui::HAlign::Center, valign: ok_ui::VAlign::Center,
            }});
        }
        for (rect, text, action) in self.campaign_buttons(width, height) {
            let over = self.cursor.is_some_and(|p| (rect[0]..rect[0]+rect[2]).contains(&(p.x as f32))
                && (rect[1]..rect[1]+rect[3]).contains(&(p.y as f32)));
            commands.push(DrawCommand { rect, kind: DrawKind::Solid {
                color: if over { 0xff50_3721 } else if action >= 3 && action as usize == self.choice + 3 {
                    0xff58_185c
                } else { 0xef20_1814 }
            }});
            commands.push(DrawCommand { rect, kind: DrawKind::Text {
                text, font: "Frontend20".into(), size: 18, color: 0xffff_d377,
                halign: ok_ui::HAlign::Center, valign: ok_ui::VAlign::Center,
            }});
        }
        if let Some(action) = self.hovered.clone() {
            if let Some(label) = hover_label(&screen.root, &action) {
                highlight(&mut commands, &label);
            }
        }

        // MovieState/MovieMaterial: black outside the frame on wide
        // displays, full-quad playback on narrower displays.
        let mut cutscene_frame_dirty = false;
        if self.cutscene.is_some() {
            commands.insert(
                0,
                DrawCommand {
                    rect: [0.0, 0.0, width, height],
                    kind: DrawKind::Solid {
                        color: 0xFF00_0000,
                    },
                },
            );
            let mut frame_size = None;
            if let Some(player) = self.cutscene.as_mut() {
                if let Some(index) = player.current_frame_index() {
                    if self.cutscene_frame != Some(index) {
                        if let Some((fw, fh, pixels)) = player.current_frame() {
                            self.textures.put(
                                cutscene::FRAME_TEXTURE_NAME,
                                fw,
                                fh,
                                pixels,
                            );
                            self.cutscene_frame = Some(index);
                            self.cutscene_frame_size = Some((fw, fh));
                            cutscene_frame_dirty = true;
                        }
                    }
                }
                frame_size = self.cutscene_frame_size;
            }
            if let Some((fw, fh)) = frame_size {
                commands.push(DrawCommand {
                    rect: cutscene::movie_frame_rect(width, height, (fw, fh)),
                    kind: DrawKind::Image {
                        texture: cutscene::FRAME_TEXTURE_NAME.to_string(),
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: 0xFFFF_FFFF,
                    },
                });
            }
        }

        let elapsed = self.start.elapsed().as_secs_f32();
        // 3D-карта кампании: сцена строится каждый кадр (база внутри клона).
        let frontend_scene = if self.frontend_motion.is_some() || matches!(
            self.screen.as_str(), "start" | "singlePlayer" | SELECT_SCREEN | BRIEFING_SCREEN
        ) {
            self.frontend.as_ref().map(|frontend| {
                frontend.scene(&self.progress, self.spot_hover, elapsed)
            })
        } else {
            None
        };
        let scene = frontend_scene.as_ref().unwrap_or(&self.scene);
        let scene_textures = if frontend_scene.is_some() {
            self.frontend.as_ref().and_then(|frontend| frontend.textures())
        } else {
            None
        };
        // Катсцена идёт без курсора (Java скрывает указатель).
        let in_cutscene = self.cutscene.is_some();
        let use_cursors = self.settings.use_cursors;
        let cursor_image = if in_cutscene || !use_cursors {
            None
        } else {
            self.cursor.and_then(|position| {
                // `MainMenuState`: `CursorType.POINTER` (статический Idle.png),
                // а не анимированная рука `IDLE` (Point.png).
                let image = self.cursors.load_with_fallback(CursorKind::Pointer)?;
                Some(CursorDraw {
                    image,
                    screen: [position.x as f32, position.y as f32],
                    frame: image.frame_index(elapsed),
                })
            })
        };
        let cursor_position = if in_cutscene || !use_cursors {
            None
        } else {
            self.cursor.map(|position| [position.x, position.y])
        };

        let Some(renderer) = self.renderer.as_mut() else { return };
        if frontend_scene.is_some() && !scene.vertices.is_empty() {
            if let Err(error) = renderer.upload_scene(scene) {
                log::error!("меню: загрузка геометрии сцены: {error}");
                return;
            }
        }
        if cutscene_frame_dirty {
            renderer.invalidate_texture(cutscene::FRAME_TEXTURE_NAME);
        }
        let result = renderer.render_frame_with_ui(
            &self.camera,
            scene,
            scene_textures,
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
        if elapsed >= 0.8 {
            if let Some(path) = self.capture.take() {
                let result = renderer.screenshot_rgba().and_then(|(w, h, pixels)|
                    crate::scene::save_png(&path, w, h, &pixels).map_err(|e| e.to_string()));
                if let Err(error) = result {
                    log::error!("menu capture: {error}");
                }
                event_loop.exit();
            }
        }
    }
}

#[cfg(windows)]
impl ApplicationHandler for MenuApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = self.settings.display.window("OpenKeeper-rs — меню", (1024.0, 768.0));
        match event_loop.create_window(attrs) {
            Ok(window) => {
                if self.settings.display.fullscreen {
                    self.settings.display.apply_window(&window, (1024.0, 768.0));
                }
                let size = window.inner_size();
                self.cursor = Some(PhysicalPosition::new(
                    size.width as f64 / 2.0,
                    size.height as f64 / 2.0,
                ));
                self.window = Some(window);
                if let Err(error) = self.init_renderer() {
                    if let Some(window) = &self.window {
                        window.set_visible(false);
                    }
                    self.startup_error = Some(error);
                    event_loop.exit();
                    return;
                }
                // `MainMenuState`: системный курсор виден всегда; при
                // `USE_CURSORS` поверх рисуется курсор DK2.
                let use_cursors = self.settings.use_cursors;
                if let Some(window) = &self.window {
                    window.set_cursor_visible(!use_cursors);
                }
                #[cfg(windows)]
                if use_cursors {
                    unsafe {
                        use windows::Win32::UI::WindowsAndMessaging::ShowCursor;
                        while ShowCursor(false) >= 0 {}
                    }
                }
                self.init_audio();
                // Старт меню: фон фронтенда включает `FrontEndSounds.start`.
                self.start_ambient();
                match menu_startup(self.skip_intro, self.capture.is_some()) {
                    MenuStartup::Intro => self.start_intro(),
                    MenuStartup::Main => self.show_screen("start"),
                    MenuStartup::Capture => match std::env::var("OPENKEEPER_MENU_PAGE").as_deref() {
                        Ok("graphics") => self.show_screen(OPTIONS_GRAPHICS),
                        Ok("sound") => self.show_screen(OPTIONS_SOUND),
                        Ok("skirmish") => self.start_skirmish(),
                        Ok("campaign") => self.show_screen(SELECT_SCREEN),
                        Ok("singlePlayer") => self.show_screen("singlePlayer"),
                        Ok("briefing") => self.select_level(self.progress.next_playable_level().min(LAST_LEVEL)),
                        Ok("debriefing") => {
                            self.debrief_level = Some(choose_level(&self.dk2_root, 1));
                            self.show_debriefing(false);
                        }
                        _ => self.show_screen("start"),
                    },
                }
            }
            Err(error) => {
                self.startup_error = Some(format!("Не удалось открыть окно главного меню: {error}"));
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
            WindowEvent::CloseRequested => {
                // Если игра ещё идёт — сначала убить дочерний процесс.
                self.stop_game();
                event_loop.exit();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if self.frontend_motion.is_some() {
                    // This cinematic displays Java's empty screen, not the destination's controls.
                    return;
                }
                // Swallow skip keys during speech too, but only MovieState responds on release.
                if self.cutscene.is_some()
                    && matches!(
                        event.physical_key,
                        PhysicalKey::Code(
                            KeyCode::Escape | KeyCode::Space | KeyCode::Enter
                        )
                    )
                {
                    if event.state == ElementState::Released {
                        self.skip_cutscene_movie();
                    }
                    return;
                }
                if event.state == ElementState::Pressed && !event.repeat && self.game.is_none()
                    && matches!(self.screen.as_str(), SELECT_SCREEN | BRIEFING_SCREEN | "debriefing") {
                    match event.physical_key {
                        PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => self.campaign_action(0),
                        PhysicalKey::Code(KeyCode::ArrowLeft) if self.screen == SELECT_SCREEN => self.campaign_action(-1),
                        PhysicalKey::Code(KeyCode::ArrowRight) if self.screen == SELECT_SCREEN => self.campaign_action(1),
                        _ => {}
                    }
                }
                if event.state == ElementState::Pressed && !event.repeat
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
                {
                    match menu_escape_action(&self.screen, self.game.is_some()) {
                        MenuEscapeAction::Stay => {}
                        MenuEscapeAction::Navigate(target) => self.show_screen(target),
                        MenuEscapeAction::CancelBriefing => self.cancel_level_select(),
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                if self.dragging_slider.is_some() {
                    self.drag_slider_to(position.x as f32);
                }
                self.update_hover();
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Released,
                ..
            } => {
                self.dragging_slider = None;
                if self.cutscene.as_mut().is_some_and(CutscenePlayer::release_pointer) {
                    self.finish_cutscene();
                }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } => {
                if let Some(player) = &mut self.cutscene {
                    player.press_pointer();
                } else {
                    self.click(event_loop);
                }
            }
            WindowEvent::Touch(touch) => {
                if let Some(player) = &mut self.cutscene {
                    match touch.phase {
                        TouchPhase::Started => player.press_pointer(),
                        TouchPhase::Cancelled => player.cancel_pointer(),
                        TouchPhase::Ended if player.release_pointer() => self.finish_cutscene(),
                        _ => {}
                    }
                }
            }
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    if self.screen == BRIEFING_SCREEN {
                        if let Some(page) = self.doc.screen_mut(BRIEFING_SCREEN) {
                            reflow_briefing_objectives(page, &self.fonts, Some(&self.textures), size.width as f32, size.height as f32);
                        }
                    }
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
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(audio) = &self.audio { audio.tick_throttle(); }
        self.poll_game();
        self.update_loading();
        if self.game.is_some() {
            // Игра в дочернем процессе: без периодического пробуждения
            // event loop не узнает о её выходе (своих оконных событий нет).
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(100),
            ));
            return;
        }
        // Катсцена требует покадрового `dt`, даже без оконных событий.
        if self.cutscene.is_some() {
            self.update_cutscene();
        }
        if self.frontend_motion.is_some() {
            self.update_frontend_motion();
            event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16)));
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            return;
        }
        if self.screen == CREDITS_SCREEN {
            self.update_credits();
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(33),
            ));
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            return;
        }
        event_loop.set_control_flow(if self.pending_win.is_some() {
            ControlFlow::WaitUntil(self.next_win_retry)
        } else {
            ControlFlow::Wait
        });
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Страховка для всех путей выхода: не оставлять игру-сироту.
        self.stop_game();
        self.shutdown_audio();
        self.retry_pending_win(false);
        if let Some((level, result_path)) = &self.pending_win {
            let recovery = if result_path.is_file() {
                format!(" Временный файл результата сохранён: {}.", result_path.display())
            } else {
                String::new()
            };
            crate::launch::show_error(&format!(
                "Победа в {} не сохранена. Проверьте доступ к {}.{recovery}",
                level.file_name(), self.progress.path().display()
            ));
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

fn find_node_mut<'a>(node: &'a mut UiNode, id: &str) -> Option<&'a mut UiNode> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find_node_mut(child, id))
}

/// Порт `Utils.timeToString`: дни без ведущего пробела, часы и минуты и
/// секунды через `:`, итог обрезан по краям.
fn time_to_string(mut time: i32) -> String {
    let mut result = String::new();
    let days = time / 86400;
    if days != 0 {
        time -= days * 86400;
        result += &days.to_string();
    }
    let hours = time / 3600;
    if hours != 0 {
        time -= hours * 3600;
        result += &format!(" {hours:02}:");
    }
    let minutes = time / 60;
    time -= minutes * 60;
    result += &format!("{minutes:02}:{time:02}");
    result.trim().to_string()
}

/// Заполнить экран `debriefing` (порт `fillDebriefingScreen`).
///
/// `levelWon` — текст `menu.21` (победа) или `menu.22` (поражение) из
/// `Text.str`. Время берётся как в Java: `timeTaken` захардкожен в 0
/// (данные `TIME_TAKEN` у оригинала закомментированы, FIXME там же), то
/// есть `Utils.timeToString(0)` = `"00:00"`. Заголовок, картинки и речь —
/// в `show_debriefing`.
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
    screen.set_text("timeTaken", &time_to_string(0));
    true
}

/// Заполнить экран `briefing` (порт `MainMenuScreenController.showBriefing`).
///
/// Значения берутся из STR-бандла `LEVEL<n>_BRIEFING`: `0` — имя уровня,
/// `1` — подзаголовок, `2` — главная цель, `3..=5` — подцели. Заголовок
/// собирается как в Java: `"имя" - подзаголовок` (имя пустое у секретных
/// уровней). Картинки `Textures/Obj_Shots/<имя>-0/1.png` берутся из
/// `FrontEnd.WAD`; отсутствующая картинка просто не рисуется. Без бандла —
/// `No Briefing available`, панели целей скрыты, но `startLevel` доступен.
fn fill_briefing(
    doc: &mut UiDocument,
    assets: &MenuAssets,
    textures: &TextureCache,
    dk2_root: &Path,
    level: &CampaignLevel,
) -> Option<u16> {
    let Some(screen) = doc.screen_mut(BRIEFING_SCREEN) else {
        log::warn!("меню: в MainMenu.xml нет экрана briefing");
        return None;
    };

    prepare_briefing_buttons(screen);
    prepare_briefing_objective_panels(screen);
    screen.set_visible("mainObjectivePanel", true);
    screen.set_visible("subObjectivePanel", true);
    // Картинки по умолчанию не рисуются (у узлов нет `filename`).
    hide_briefing_image(screen, "mainObjectiveImage");
    hide_briefing_image(screen, "subObjectiveImage");

    let info = load_briefing_level_info(level, dk2_root);
    let base = briefing_image_base(level, info.as_ref());
    let Some(bundle) = load_briefing_bundle(assets, level, info.as_ref())
    else {
        hide_briefing_panel(screen, "mainObjectivePanel");
        hide_briefing_panel(screen, "subObjectivePanel");
        if level.kind == LevelType::CustomMpd {
            let title = info.as_ref().filter(|level| !level.name.is_empty()).map_or_else(
                || level.file_name(), |level| level.name.clone(),
            );
            screen.set_text("levelTitle", &title);
            if let Some(info) = info.filter(|level| !level.description.trim().is_empty()) {
                screen.set_visible("mainObjectivePanel", true);
                set_briefing_caption(screen, "mainObjective", &info.description);
            }
            return None;
        }
        screen.set_text("levelTitle", NO_BRIEFING);
        return None;
    };

    let text = |index: u32| bundle.get(&index).cloned().unwrap_or_default();
    let level_name = text(0);
    let subtitle = text(1);
    let title = if level_name.is_empty() {
        subtitle
    } else {
        format!("\"{level_name}\" - {subtitle}")
    };
    screen.set_text("levelTitle", &title);
    set_briefing_caption(screen, "mainObjective", &text(2));

    let subobjectives = [text(3), text(4), text(5)];
    let regular_subobjectives = set_briefing_subobjectives(
        screen, level.kind, subobjectives.each_ref().map(String::as_str),
    );

    let legacy_base = briefing_legacy_image_base(info.as_ref());
    if let Some(texture) = briefing_image(assets, textures, &base, legacy_base, 0) {
        show_briefing_image(screen, "mainObjectiveImage", &texture);
    }
    // The ordinary campaign's second illustration and briefing line share
    // an authored gate, but missing artwork must never suppress the line.
    if !regular_subobjectives {
        return None;
    }
    if let Some(texture) = briefing_image(assets, textures, &base, legacy_base, 1) {
        show_briefing_image(screen, "subObjectiveImage", &texture);
    }
    cutscene::mentor_level_event_id(level.level, 0)
}

const BRIEFING_SUBOBJECTIVE_IDS: [&str; 3] = ["subObjective1", "subObjective2", "subObjective3"];
const BRIEFING_OBJECTIVE_PANELS: [(&str, &str); 2] = [
    ("mainObjectivePanel", "mainObjectiveImage"),
    ("subObjectivePanel", "subObjectiveImage"),
];

/// Nifty's nested percentage heights fill their resolved parent; they do
/// not set the intrinsic height of either outer auto-sized objective panel.
/// In the port's generic XML layout, the image's 100% and right column's 90%
/// would otherwise grow the outer panel almost to a full screen.
fn prepare_briefing_objective_panels(screen: &mut Screen) {
    for (panel_id, image_id) in BRIEFING_OBJECTIVE_PANELS {
        if let Some(panel) = find_node_mut(&mut screen.root, panel_id) {
            if let Some(right) = panel.children.get_mut(1) {
                right.attrs.remove("height");
                if let Some(body) = right.children.get_mut(1) {
                    body.attrs.remove("height");
                }
            }
            if let Some(image) = find_node_mut(panel, image_id) {
                image.attrs.remove("height");
            }
        }
    }
}

fn set_briefing_caption(screen: &mut Screen, id: &str, text: &str) {
    if let Some(node) = find_node_mut(&mut screen.root, id) {
        // Preserve the original words across multiple window resizes.
        node.text = Some(text.to_owned());
        node.attrs.remove("height");
    }
    screen.set_text(id, text);
}

/// Java MainMenuScreenController.setupSubObjectiveLabel leaves empty slots
/// blank; collapsing them here keeps the remaining objectives together.
fn set_briefing_subobjectives(screen: &mut Screen, kind: LevelType, captions: [&str; 3]) -> bool {
    let mut any = false;
    for (id, caption) in BRIEFING_SUBOBJECTIVE_IDS.into_iter().zip(captions) {
        let visible = !caption.is_empty();
        let text = if visible { format!("- {caption}") } else { String::new() };
        set_briefing_caption(screen, id, &text);
        screen.set_visible(id, visible);
        any |= visible;
    }
    screen.set_visible("subObjectivePanel", any);
    any && kind == LevelType::Level
}

fn reflow_briefing_objectives(
    screen: &mut Screen, fonts: &[FontAsset], textures: Option<&TextureCache>, w: f32, h: f32,
) {
    if w <= 0.0 || h <= 0.0 { return; }
    prepare_briefing_objective_panels(screen);
    let ids = std::iter::once("mainObjective").chain(BRIEFING_SUBOBJECTIVE_IDS);
    for id in ids.clone() {
        if let Some(node) = find_node_mut(&mut screen.root, id) {
            node.attrs.remove("height");
        }
    }
    // Capture each XML label's computed width and font at the current window
    // size. Explicit line breaks keep the normal UI drawing path.
    let draft = screen.layout(w, h);
    for id in ids {
        let Some(rect) = screen.rect(id) else { continue };
        let Some((font, size)) = draft.iter().find_map(|command| match &command.kind {
            DrawKind::Text { font, size, .. } if command.rect == rect => Some((font, *size)),
            _ => None,
        }) else { continue };
        let Some(node) = find_node_mut(&mut screen.root, id) else { continue };
        let Some((lines, height)) = node.text.as_deref().filter(|t| !t.is_empty()).and_then(|text| {
            crate::ui_draw::wrap_to_natural_height(text, font, size, rect[2], fonts)
        }) else { continue };
        node.attrs.insert("height".to_owned(), format!("{height}px"));
        screen.set_text(id, &lines);
    }
    screen.layout(w, h);

    // Use the pictures' natural aspect ratios, but leave room for both
    // authored text panels and the footer buttons on shorter displays.
    if let Some(textures) = textures {
        let artwork = BRIEFING_OBJECTIVE_PANELS.map(|(panel, image)| {
            let panel = screen.rect(panel)?;
            let bounds = screen.rect(image)?;
            let node = find_node_mut(&mut screen.root, image)?;
            let texture = node.attrs.get("filename")?;
            let (width, height, _) = textures.get(texture)?;
            let natural = bounds[2] * height as f32 / width.max(1) as f32;
            Some((image, panel, natural))
        });
        let bottom = BRIEFING_OBJECTIVE_PANELS.iter()
            .filter_map(|(panel, _)| screen.rect(panel).map(|r| r[1] + r[3]))
            .fold(0.0, f32::max);
        let space = (h - bottom - 64.0).max(0.0);
        let extra: f32 = artwork.iter().flatten().map(|(_, panel, natural)| (natural - panel[3]).max(0.0)).sum();
        let factor = if extra > space { space / extra } else { 1.0 };
        for (image, panel, natural) in artwork.into_iter().flatten() {
            if let Some(node) = find_node_mut(&mut screen.root, image) {
                let height = natural.min(panel[3] + (natural - panel[3]).max(0.0) * factor);
                node.attrs.insert("height".to_owned(), format!("{}px", height.floor()));
            }
        }
        // Refresh element rectangles and click targets after dimensions change.
        screen.layout(w, h);
    }
}

fn load_briefing_level_info(level: &CampaignLevel, dk2_root: &Path) -> Option<ok_assets::kwd::LevelInfo> {
    KwdFile::load(level.resolve_path(dk2_root)).map(|kwd| kwd.level)
        .unwrap_or_else(|error| {
            log::debug!("меню: KWD {}: {error}", level.file_name());
            None
        })
}

/// Briefing illustrations use the KWD's name, unlike the briefing STR.
fn briefing_image_base(level: &CampaignLevel, info: Option<&ok_assets::kwd::LevelInfo>) -> String {
    info.map(|info| info.name.as_str()).filter(|name| !name.is_empty())
        .map(str::to_owned).unwrap_or_else(|| level.file_name())
}

/// Use Java's briefing metadata and preserve numbered-package fallbacks.
fn load_briefing_bundle(
    assets: &MenuAssets,
    level: &CampaignLevel,
    info: Option<&ok_assets::kwd::LevelInfo>,
) -> Option<HashMap<u32, String>> {
    let mut candidates = info.map_or_else(Vec::new, ok_assets::kwd::LevelInfo::briefing_bundle_names);
    let file_name = format!("{}_BRIEFING", level.file_name());
    if !candidates.iter().any(|name| name.eq_ignore_ascii_case(&file_name)) {
        candidates.push(file_name);
    }
    let prefix = match level.kind {
        LevelType::Level => "LEVEL",
        LevelType::Secret => "LEVELS",
        LevelType::MPD => "LEVELMPD",
        LevelType::CustomMpd | LevelType::Skirmish => "",
    };
    let fallback = format!(
        "{prefix}{}{}_BRIEFING",
        level.level,
        level.variation().to_uppercase()
    );
    if !candidates
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(&fallback))
    {
        candidates.push(fallback);
    }

    for name in candidates {
        match assets.load_str_bundle(&name) {
            Ok(bundle) if !bundle.is_empty() => return Some(bundle),
            Ok(_) => {},
            // Нет файла (обычный случай) или битый бандл — пробуем дальше.
            Err(error) => log::debug!("меню: бандл {name}: {error}"),
        }
    }
    log::warn!("меню: брифинг для {} не найден", level.file_name());
    None
}

#[cfg(test)]
#[test]
fn loading_screen_prefers_java_width_and_locale_before_package_fallback() {
    assert_eq!(loading_screen_names(1366, true), [
        "Textures/LoadingScreen-Japanese/LoadingScreen1600x1200.png",
        "Textures/LoadingScreen-Japanese/LoadingScreen1280x1024.png",
        "Textures/LoadingScreen/LoadingScreen1600x1200.png",
        "Textures/LoadingScreen/LoadingScreen1280x1024.png",
    ]);
    assert_eq!(loading_screen_names(1024, false), ["Textures/LoadingScreen/LoadingScreen1024x768.png"]);
}

fn loading_screen_names(width: u32, japanese: bool) -> Vec<String> {
    const SCREENS: [(u32, u32); 7] = [
        (400, 300), (512, 384), (640, 480), (800, 600),
        (1024, 768), (1280, 1024), (1600, 1200),
    ];
    let index = SCREENS.binary_search_by_key(&width, |&(w, _)| w)
        .unwrap_or_else(|insertion| (insertion + 1).min(SCREENS.len() - 1));
    let (w, h) = SCREENS[index];
    let (nearest_w, nearest_h) = *SCREENS.iter()
        .min_by_key(|&&(w, _)| width.abs_diff(w)).expect("nonempty screen table");
    let mut names = Vec::new();
    for folder in ["LoadingScreen-Japanese", "LoadingScreen"]
        .into_iter().skip(usize::from(!japanese))
    {
        for (w, h) in [(w, h), (nearest_w, nearest_h)] {
            let name = format!("Textures/{folder}/LoadingScreen{w}x{h}.png");
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

#[cfg(windows)]
fn japanese_loading_locale() -> bool {
    // Primary language occupies the low ten bits of the Windows LANGID.
    (unsafe { windows::Win32::Globalization::GetUserDefaultLCID() } & 0x3ff) == 0x11
}

fn briefing_legacy_image_base(info: Option<&ok_assets::kwd::LevelInfo>) -> Option<&'static str> {
    info.and_then(ok_assets::kwd::LevelInfo::text_table)
        .and_then(ok_assets::kwd::TextTable::level_dict_file)
}

/// Пиксели `Textures/Obj_Shots/<base>-<index>.png` в кеш текстур.
fn briefing_image(
    assets: &MenuAssets,
    textures: &TextureCache,
    base: &str,
    legacy_base: Option<&str>,
    index: u8,
) -> Option<String> {
    let legacy_base = legacy_base.filter(|legacy| !legacy.eq_ignore_ascii_case(base));
    for base in std::iter::once(base).chain(legacy_base) {
        let name = format!("{OBJECTIVE_IMAGE_URL}/{base}-{index}.png");
        if let Some((width, height, pixels)) = assets.frontend_image(&name) {
            textures.put(&name, width, height, logo_argb(&pixels));
            return Some(name);
        }
        if textures.get(&name).is_some() {
            return Some(name);
        }
    }
    None
}

fn show_briefing_image(screen: &mut Screen, id: &str, texture: &str) {
    if let Some(node) = find_node_mut(&mut screen.root, id) {
        node.attrs
            .insert("filename".to_string(), texture.to_string());
    }
}

fn hide_briefing_image(screen: &mut Screen, id: &str) {
    if let Some(node) = find_node_mut(&mut screen.root, id) {
        node.attrs.remove("filename");
    }
}

/// Панель используется повторно при выборе другой миссии.
fn hide_briefing_panel(screen: &mut Screen, id: &str) {
    screen.set_visible(id, false);
}

/// Дать кнопкам брифинга видимый размер и подпись: Nifty-шаблоны
/// `okButton`/`cancelButton` в порте не описаны, а без размера у control
/// нулевая высота и он не попадает в hit-тест.
#[allow(clippy::field_reassign_with_default)]
fn prepare_briefing_buttons(screen: &mut Screen) {
    for (name, label, click) in [
        ("okButton", "OK", "startLevel(campaign)"),
        ("cancelButton", "Cancel", "cancelLevelSelect()"),
    ] {
        let Some(button) = find_control_mut(&mut screen.root, name) else {
            continue;
        };
        button.attrs.insert("click".to_string(), click.to_string());
        button.attrs.insert("width".to_string(), "140px".to_string());
        button.attrs.insert("height".to_string(), "36px".to_string());
        button
            .attrs
            .insert("backgroundColor".to_string(), "#222222".to_string());
        button.text = Some(label.to_string());
        let mut caption = UiNode::default();
        caption.tag = "text".to_string();
        caption
            .attrs
            .insert("font".to_string(), "Interface/Fonts/Frontend20.fnt".to_string());
        caption
            .attrs
            .insert("color".to_string(), "#bbbcbb".to_string());
        caption
            .attrs
            .insert("align".to_string(), "center".to_string());
        caption.text = Some(label.to_string());
        button.children = vec![caption];
    }
}

/// Сделать кнопку Cancel на 3D-карте видимой и кликабельной (как в брифинге).
#[allow(clippy::field_reassign_with_default)]
fn prepare_map_buttons(doc: &mut UiDocument) {
    let Some(screen) = doc.screen_mut(SELECT_SCREEN) else {
        return;
    };
    let Some(button) = find_control_mut(&mut screen.root, "cancelButton") else {
        return;
    };
    button
        .attrs
        .insert("click".to_string(), "doTransition(252,singlePlayer,274)".to_string());
    button.attrs.insert("width".to_string(), "140px".to_string());
    button.attrs.insert("height".to_string(), "36px".to_string());
    button
        .attrs
        .insert("backgroundColor".to_string(), "#222222".to_string());
    button.text = Some("Cancel".to_string());
    let mut caption = UiNode::default();
    caption.tag = "text".to_string();
    caption
        .attrs
        .insert("font".to_string(), "Interface/Fonts/Frontend20.fnt".to_string());
    caption
        .attrs
        .insert("color".to_string(), "#bbbcbb".to_string());
    caption
        .attrs
        .insert("align".to_string(), "center".to_string());
    caption.text = Some("Cancel".to_string());
    button.children = vec![caption];
}

/// Подготовить экраны настроек/дополнений: кнопкам нужны размеры и подписи,
/// ползункам/чекбоксам — размеры, иначе у Nifty-контролов нулевая высота.
fn prepare_extra_screens(doc: &mut UiDocument) {
    for screen in [SKIRMISH_LOBBY_SCREEN, SKIRMISH_MAP_SCREEN] {
        prepare_screen_buttons(doc, screen, &[("okButton", "OK", None), ("cancelButton", "Cancel", None)]);
    }
    prepare_screen_buttons(doc, OPTIONS_MAIN, &[("okButton", "OK", None)]);
    prepare_screen_buttons(
        doc,
        OPTIONS_GRAPHICS,
        &[
            ("okButton", "OK", None),
            ("cancelButton", "Cancel", None),
        ],
    );
    prepare_screen_buttons(
        doc,
        OPTIONS_SOUND,
        &[
            ("okButton", "OK", None),
            ("cancelButton", "Cancel", None),
        ],
    );
    prepare_screen_buttons(
        doc,
        OPTIONS_CONTROL,
        &[
            ("okButton", "OK", Some("applyControlSettings()")),
            ("cancelButton", "Cancel", Some(OPTIONS_MAIN)),
        ],
    );
    prepare_screen_buttons(doc, EXTRAS_SCREEN, &[("okButton", "OK", None)]);
    prepare_screen_buttons(doc, HISCORES_SCREEN, &[("okButton", "OK", None)]);
    prepare_screen_buttons(doc, MOVIES_SCREEN, &[("okButton", "OK", None)]);
    prepare_screen_buttons(
        doc,
        CUTSCENE_LOCKED_SCREEN,
        &[("okButton", "OK", None)],
    );
    prepare_screen_buttons(doc, CREDITS_SCREEN, &[("okButton", "OK", None)]);
    for screen_id in [OPTIONS_GRAPHICS, OPTIONS_SOUND, OPTIONS_CONTROL] {
        if let Some(screen) = doc.screen_mut(screen_id) {
            prepare_controls(&mut screen.root);
        }
    }
    if let Some(screen) = doc.screen_mut(CREDITS_SCREEN) {
        if let Some(panel) = find_control_mut(&mut screen.root, "creditsPanel") {
            panel
                .attrs
                .insert("childLayout".to_string(), "vertical".to_string());
            panel.attrs.insert("height".to_string(), "*".to_string());
            panel.attrs.insert("width".to_string(), "80%".to_string());
        }
    }
}

/// Подготовить кнопки одного экрана; `Some(click)` заменяет действие из XML.
fn prepare_screen_buttons(
    doc: &mut UiDocument,
    screen_id: &str,
    buttons: &[(&str, &str, Option<&str>)],
) {
    let Some(screen) = doc.screen_mut(screen_id) else {
        return;
    };
    for &(name, label, click) in buttons {
        let Some(button) = find_control_mut(&mut screen.root, name) else {
            continue;
        };
        prepare_button(button, label);
        if let Some(click) = click {
            let action = if click.contains('(') {
                click.to_string()
            } else {
                format!("goToScreen({click})")
            };
            button.attrs.insert("click".to_string(), action);
        }
    }
}

/// Кнопка с видимым размером и подписью (шаблоны Nifty не подключены).
#[allow(clippy::field_reassign_with_default)]
fn prepare_button(button: &mut UiNode, label: &str) {
    button.attrs.insert("width".to_string(), "140px".to_string());
    button.attrs.insert("height".to_string(), "36px".to_string());
    button
        .attrs
        .insert("backgroundColor".to_string(), "#222222".to_string());
    button.text = Some(label.to_string());
    let mut caption = UiNode::default();
    caption.tag = "text".to_string();
    caption
        .attrs
        .insert("font".to_string(), "Interface/Fonts/Frontend20.fnt".to_string());
    caption
        .attrs
        .insert("color".to_string(), "#bbbcbb".to_string());
    caption
        .attrs
        .insert("align".to_string(), "center".to_string());
    caption.text = Some(label.to_string());
    button.children = vec![caption];
}

/// Дать ползункам/чекбоксам/спискам минимальный видимый размер.
/// The bundled Java layout advertises two features not supplied by the
/// D3D9 backend. Do not give the user fake checkboxes for those features.
fn prepare_graphics_backend_ui(node: &mut UiNode) {
    node.children.retain(|child| {
        !child.children.iter().any(|control| matches!(control.id.as_deref(), Some("ssao" | "hdTextures")))
    });
    if node.children.iter().any(|control| control.id.as_deref() == Some("openGl")) {
        for label in node.children.iter_mut().filter(|child| child.tag == "text") {
            label.attrs.insert("text".into(), "Renderer:".into());
        }
    }
    for child in &mut node.children {
        prepare_graphics_backend_ui(child);
    }
}

fn prepare_controls(node: &mut UiNode) {
    if node.tag == "control" {
        match node.attrs.get("name").map(String::as_str) {
            Some("horizontalSlider") => {
                node.attrs
                    .entry("height".to_string())
                    .or_insert_with(|| "20px".to_string());
            }
            Some("checkbox") => {
                node.attrs
                    .entry("width".to_string())
                    .or_insert_with(|| "20px".to_string());
                node.attrs
                    .entry("height".to_string())
                    .or_insert_with(|| "20px".to_string());
            }
            Some("dropDown") => {
                node.attrs
                    .entry("height".to_string())
                    .or_insert_with(|| "24px".to_string());
            }
            _ => {}
        }
    }
    for child in &mut node.children {
        prepare_controls(child);
    }
}

/// Java Settings.CONTROLS in declaration order, and its menu string IDs.
/// This is a reference table; it does not enable multiplayer hotkeys.
const DEFAULT_CONTROL_KEYS: &[(u32, &str)] = &[
    (124, "Ctrl + W"),
    (125, "Ctrl + S"),
    (118, "W"),
    (119, "S"),
    (106, "A"),
    (107, "D"),
    (122, "Ctrl + A"),
    (123, "Ctrl + D"),
    (1748, "Insert"),
    (1729, "Num 0"),
    (2044, "Space"),
    (1730, "Ctrl"),
    (1732, "Shift"),
    (1733, "1"),
    (1734, "2"),
    (1735, "3"),
    (1736, "4"),
    (1737, "5"),
    (1738, "6"),
    (1739, "7"),
    (1740, "Ctrl + G"),
    (121, "Shift"),
    (1727, "Esc"),
    (1728, "Print Screen"),
    (1744, "Page Up"),
    (2831, "Tab"),
    (2830, "Alt + A"),
    (2832, "Alt + 1"),
    (2833, "Alt + 2"),
    (2834, "Alt + 3"),
    (2835, "Alt + 4"),
    (2848, "Ctrl + P"),
    (1749, "="),
    (1750, "-"),
    (1741, "F1"),
    (1742, "F2"),
    (1743, "F3"),
    (1486, "F4"),
    (1487, "F5"),
    (1488, "F6"),
    (1751, "A"),
    (126, "F"),
    (1745, "G"),
    (1298, "H"),
    (1752, "I"),
    (533, "M"),
    (1299, "P"),
    (1746, "X"),
    (1747, "Z"),
    (1761, "Shift + ."),
    (1762, "Shift + ,"),
    (1757, "Ctrl + Home"),
    (1758, "Ctrl + End"),
    (1756, "Ctrl + Insert"),
    (1755, "Ctrl + Delete"),
    (1759, "Ctrl + Page Up"),
    (1760, "Ctrl + Page Down"),
    (1763, "Ctrl + ."),
    (1764, "Ctrl + ,"),
    (1753, "Ctrl + L"),
    (1754, "Ctrl + S"),
    (1269, "Ctrl + R"),
];

fn prepare_keyboard_table(doc: &mut UiDocument, texts: &HashMap<u32, String>, page: usize) {
    let Some(screen) = doc.screen_mut(OPTIONS_CONTROL) else { return };
    let Some(table) = find_control_mut(&mut screen.root, "keyboardSetup") else { return };
    const ROWS: usize = 4;
    let pages = DEFAULT_CONTROL_KEYS.len().div_ceil(ROWS);
    let page = page.min(pages - 1);
    let translate = |id: u32| crate::menu_assets::substitute(&format!("${{menu.{id}}}"), texts);
    table.attrs.insert("childLayout".into(), "vertical".into());
    table.attrs.insert("height".into(), "*".into());
    let action = translate(2845);
    let keys = translate(2846);
    table.children = vec![list_row(&[(&action, "55%", "left"), (&keys, "45%", "left")])];
    for &(id, keys) in &DEFAULT_CONTROL_KEYS[page * ROWS..((page + 1) * ROWS).min(DEFAULT_CONTROL_KEYS.len())] {
        table.children.push(list_row(&[(&translate(id), "55%", "left"), (keys, "45%", "left")]));
    }
    let label = format!("{}/{}", page + 1, pages);
    let mut pager = list_row(&[("<", "33%", "center"), (&label, "34%", "center"), (">", "33%", "center")]);
    for (cell, dest) in [(0, page.checked_sub(1)), (2, (page + 1 < pages).then_some(page + 1))] {
        if let Some(dest) = dest {
            pager.children[cell].attrs.insert("click".into(), format!("keyboardPage({dest})"));
        }
    }
    table.children.push(pager);
}

/// Найти узел `control` по атрибуту `name`.
fn find_control_mut<'a>(node: &'a mut UiNode, name: &str) -> Option<&'a mut UiNode> {
    if node.attrs.get("name").map(String::as_str) == Some(name) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find_control_mut(child, name))
}

/// Найти узел по id (неизменяемая версия [`find_node_mut`]).
fn find_node<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_node(child, id))
}

/// Текстовая строка списка: подпись, шрифт, цвет, ширина и выравнивание.
fn list_text(text: &str, width: &str, align: &str) -> UiNode {
    let mut attrs = HashMap::new();
    attrs.insert(
        "font".to_string(),
        "Interface/Fonts/Frontend20.fnt".to_string(),
    );
    attrs.insert("color".to_string(), "#bbbcbb".to_string());
    attrs.insert("width".to_string(), width.to_string());
    attrs.insert("textHAlign".to_string(), align.to_string());
    UiNode {
        tag: "text".to_string(),
        attrs,
        text: Some(text.to_string()),
        ..UiNode::default()
    }
}

/// Строка таблицы: панель с несколькими текстами.
fn list_row(columns: &[(&str, &str, &str)]) -> UiNode {
    let mut attrs = HashMap::new();
    attrs.insert("childLayout".to_string(), "horizontal".to_string());
    attrs.insert("width".to_string(), "100%".to_string());
    attrs.insert("height".to_string(), "28px".to_string());
    UiNode {
        tag: "panel".to_string(),
        attrs,
        children: columns
            .iter()
            .map(|&(text, width, align)| list_text(text, width, align))
            .collect(),
        ..UiNode::default()
    }
}

/// Таблица Java HiScores.okh, либо оригинальный DAT при её отсутствии.
fn fill_hiscores(doc: &mut UiDocument, dk2_root: &Path, texts: &HashMap<u32, String>) {
    let Some(screen) = doc.screen_mut(HISCORES_SCREEN) else {
        return;
    };
    let Some(list) = find_node_mut(&mut screen.root, "hiscoreList") else {
        return;
    };
    list.children.clear();
    let header = [
        ("${menu.80}", "15%", "right"),
        ("${menu.82}", "25%", "right"),
        ("${menu.2042}", "15%", "center"),
        ("${menu.83}", "*", "left"),
    ];
    let header = header
        .map(|(key, width, align)| {
            (crate::menu_assets::substitute(key, texts), width, align)
        });
    list.children.push(list_row(&[
        (header[0].0.as_str(), header[0].1, header[0].2),
        (header[1].0.as_str(), header[1].1, header[1].2),
        (header[2].0.as_str(), header[2].1, header[2].2),
        (header[3].0.as_str(), header[3].1, header[3].2),
    ]));

    let entries = match std::env::current_dir()
        .map_err(ok_assets::hiscores::HiScoresError::from)
        .and_then(|java_directory| HiScoresFile::open_ranked(&java_directory, dk2_root))
    {
        Ok(entries) => entries,
        Err(error) => {
            log::warn!("меню: таблица рекордов: {error}");
            Vec::new()
        }
    };
    for (index, entry) in entries.iter().enumerate() {
        let rank = (index + 1).to_string();
        let score = entry.score.to_string();
        list.children.push(list_row(&[
            (rank.as_str(), "15%", "right"),
            (score.as_str(), "25%", "right"),
            (entry.level.as_str(), "15%", "center"),
            (entry.name.as_str(), "*", "left"),
        ]));
    }
}

/// `generateMovieList`: список роликов с locked-состоянием.
fn fill_movies(doc: &mut UiDocument, progress: &CampaignProgress, assets: &MenuAssets) {
    let Some(screen) = doc.screen_mut(MOVIES_SCREEN) else {
        return;
    };
    let Some(list) = find_node_mut(&mut screen.root, "movieList") else {
        return;
    };
    list.children.clear();
    for def in cutscene::cutscenes() {
        let viewable = cutscene_viewable(def, progress);
        let name = assets.substitute(&def.movie);
        let label = if viewable {
            name
        } else {
            format!("{name} (locked)")
        };
        let action = movie_action(def, progress);
        let mut attrs = HashMap::new();
        attrs.insert("childLayout".to_string(), "horizontal".to_string());
        attrs.insert("width".to_string(), "100%".to_string());
        attrs.insert("height".to_string(), "28px".to_string());
        attrs.insert("click".to_string(), action);
        let row = UiNode {
            tag: "panel".to_string(),
            attrs,
            children: vec![list_text(&label, "*", "left")],
            ..UiNode::default()
        };
        list.children.push(row);
    }
}

/// `unlockMPDMaps`: экран `myPetDungeon` открывает `mpdN`, когда пройден
/// `MPD(N-1)`. В разметке заблокированные строки помечены стилем
/// `menuTextDisabled` и без действия; открытая получает стиль `menuText`
/// и `selectMPDLevel(N)`.
fn unlock_mpd_maps(doc: &mut UiDocument, progress: &CampaignProgress) {
    let Some(screen) = doc.screen_mut("myPetDungeon") else {
        return;
    };
    let Some(list) = find_node_mut(&mut screen.root, "mpdList") else {
        return;
    };
    for index in 2..=6u8 {
        let previous = CampaignLevel::new(LevelType::MPD, index - 1);
        if progress.level_status(&previous) != LevelStatus::Completed {
            continue;
        }
        let id = format!("mpd{index}");
        let Some(node) = find_node_mut_in(list, &id) else {
            continue;
        };
        if node
            .attrs
            .get("style")
            .map(String::as_str)
            != Some("menuTextDisabled")
        {
            continue;
        }
        node.attrs.insert("style".to_string(), "menuText".to_string());
        node.attrs.insert(
            "click".to_string(),
            format!("selectMPDLevel({index})"),
        );
    }
}

/// Найти узел по id в поддереве (для `unlock_mpd_maps`, где список может
/// быть вложенным).
fn find_node_mut_in<'a>(node: &'a mut UiNode, id: &str) -> Option<&'a mut UiNode> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find_node_mut_in(child, id))
}

/// Экран лобби (`showSkirmishLobbyScreen`): таблица участников в
/// `playersPanel`, название карты, число игроков и изображение карты.
/// `selected` — строка таблицы участников под курсором/выбором.
fn fill_lobby_screen(
    doc: &mut UiDocument,
    lobby: &LocalLobby,
    texts: &HashMap<u32, String>,
    selected: usize,
) {
    let Some(screen) = doc.screen_mut(SKIRMISH_LOBBY_SCREEN) else {
        return;
    };
    // Таблица игроков строится заново в playersPanel (в Java она тоже
    // пересоздаётся при входе на экран).
    if let Some(panel) = find_node_mut(&mut screen.root, "playersPanel") {
        panel.children.retain(|child| child.id.as_deref() != Some("playersTable"));
        let mut table_attrs = HashMap::new();
        table_attrs.insert("childLayout".to_string(), "vertical".to_string());
        table_attrs.insert("width".to_string(), "100%".to_string());
        let header = [
            (texts.get(&1688).cloned().unwrap_or_default(), "34%"),
            (String::new(), "33%"),
            (String::new(), "11%"),
            (String::new(), "11%"),
            (String::new(), "11%"),
        ];
        let header = list_row(
            &header
                .iter()
                .map(|(text, width)| (text.as_str(), *width, "left"))
                .collect::<Vec<_>>(),
        );
        let mut rows = vec![header];
        for (index, player) in lobby.players.iter().enumerate() {
            let mut name = player.display_name();
            if name.is_empty() {
                name = format!("Keeper {}", player.keeper_id - LocalLobby::FIRST_KEEPER_ID + 1);
            }
            let mut row = list_row(&[(&name, "34%", "left")]);
            // Остальные ячейки пустые в офлайн-лобби (ping/память/готовность
            // показываются только онлайн); готовность ИИ видна по игроку.
            for (text, width) in [("", "33%"), ("", "11%"), ("", "11%"), ("", "11%")] {
                let _ = text;
                row.children.push(list_text("", width, "left"));
            }
            let mut attrs = row.attrs.clone();
            attrs.insert("click".to_string(), format!("lobbySelectPlayer({index})"));
            if index == selected {
                attrs.insert("backgroundColor".to_string(), "#40ffffff".to_string());
            }
            row.attrs = attrs;
            rows.push(row);
        }
        let table = UiNode {
            id: Some("playersTable".to_string()),
            tag: "panel".to_string(),
            attrs: table_attrs,
            children: rows,
            ..UiNode::default()
        };
        panel.children.push(table);
    }
    screen.set_visible("ipPanel", false);
    if let Some(map) = &lobby.map {
        screen.set_text("mapNameTitle", &map.name);
        screen.set_text(
            "playerCount",
            &format!(": {}", map.player_count.unwrap_or(0)),
        );
    }
    // Чат есть только в онлайн-лобби (`chatPanel` скрыт).
    screen.set_visible("chatPanel", false);
}

/// Экран выбора карты (`populateMapSelection`): список карт в `mapsTable`
/// и выбранная карта справа (название, игроки, размер).
fn fill_map_select_screen(
    doc: &mut UiDocument,
    lobby: &LocalLobby,
    _texts: &HashMap<u32, String>,
    selected: usize,
) {
    let Some(screen) = doc.screen_mut(SKIRMISH_MAP_SCREEN) else {
        return;
    };
    let maps = lobby.maps();
    fill_map_rows(screen, maps, selected, "skirmish-map", "lobbySelectMap", "lobbySelectMap");
    if let Some(map) = maps.get(selected) {
        screen.set_text("mapNameTitle", &map.name);
        screen.set_text(
            "playerCount",
            &format!(": {}", map.player_count.unwrap_or(0)),
        );
        screen.set_text("mapSize", &format!("{} x {}", map.width, map.height));
    }
}

fn fill_custom_mpd_map_screen(doc: &mut UiDocument, maps: &[MapEntry], selected: usize) {
    let Some(screen) = doc.screen_mut(CUSTOM_MPD_MAP_SCREEN) else { return };
    fill_map_rows(screen, maps, selected, "custom-mpd-map", "selectCustomMpd", "pageCustomMpd");
    if maps.is_empty() {
        if let Some(table) = find_node_mut(&mut screen.root, "mapsTable") {
            table.children.push(list_row(&[("Нет карт My Pet Dungeon", "100%", "center")]));
        }
    }
}

/// Port of MapThumbnailGenerator.drawMap for the level selector (not the
/// keeper's fogged live minimap). Use only MAP and TERRAIN under the DK2 root.
fn map_thumbnail_index(kwd: &KwdFile, width: u32, height: u32, x: u32, y: u32, tile: &ok_assets::kwd::Tile) -> usize {
    use ok_assets::kwd::terrain::terrain_flag as f;
    if x == 0 || y == 0 || x + 1 == width || y + 1 == height {
        return 46;
    }
    if kwd.lava_terrain_id == Some(tile.terrain_id) { return 10; }
    if kwd.water_terrain_id == Some(tile.terrain_id) { return 8; }
    let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|defs| defs.get(&tile.terrain_id)) else {
        return 0;
    };
    if terrain.has_flag(f::IMPENETRABLE) {
        return if terrain.gold_value > 0 { 4 } else { 2 };
    }
    if terrain.gold_value > 0 { return 6; }
    if !terrain.has_flag(f::OWNABLE) {
        return if terrain.has_flag(f::SOLID) { 3 } else { 1 };
    }
    usize::from(tile.player_id) + if terrain.has_flag(f::ROOM) { 35 }
        else if terrain.has_flag(f::SOLID) { 15 } else { 25 }
}

fn set_map_thumbnail(
    doc: &mut UiDocument, textures: &TextureCache, root: &Path, screen_id: &str, entry: Option<&MapEntry>,
) {
    let Some(screen) = doc.screen_mut(screen_id) else { return };
    let placeholder = "Textures/Unique_NoTextureName.png";
    let image = entry.and_then(|map| map_thumbnail(textures, root, map));
    let (texture, width, height) = image.unwrap_or_else(|| (placeholder.into(), 128, 128));
    screen.set_image("mapImage", &texture, [0.0, 0.0, 1.0, 1.0]);
    if let Some(node) = find_node_mut(&mut screen.root, "mapImage") {
        node.attrs.insert("width".into(), format!("{width}px"));
        node.attrs.insert("height".into(), format!("{height}px"));
    }
}

fn map_thumbnail(textures: &TextureCache, root: &Path, entry: &MapEntry) -> Option<(String, u32, u32)> {
    use std::hash::{Hash, Hasher};
    use std::path::Component;
    use ok_assets::kwd::MapDataType;
    let root = root.canonicalize().ok()?;
    let map_file = entry.file.canonicalize().ok()?;
    if !map_file.starts_with(&root) || entry.width == 0 || entry.height == 0 {
        return None;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    map_file.hash(&mut hash);
    let key = format!("__menu_map_thumbnail_{:016x}", hash.finish());
    let max_side = u64::from(entry.width.max(entry.height));
    let side = |dim| ((128 * u64::from(dim) / max_side) as u32).max(1);
    let (w, h) = (side(entry.width), side(entry.height));
    if !textures.has(&key) {
        let (columns, _, palette) = textures.get("Textures/Thumbnails/MapColours.png")?;
        let first_row = palette.get(..usize::try_from(columns).ok()?)?;
        let mut kwd = KwdFile::load(&map_file).ok()?;
        let paths = kwd.level.as_ref()?.paths.clone();
        for kind in [MapDataType::MAP, MapDataType::TERRAIN] {
            for path in paths.iter().filter(|path| path.id == kind) {
                let relative = Path::new(&path.path);
                if !relative.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
                    return None;
                }
                let file = ok_assets::kwd::resolve_real_file_name(&root, relative).ok()?.canonicalize().ok()?;
                if !file.starts_with(&root) {
                    return None;
                }
                kwd.load_file(file).ok()?;
            }
        }
        let map = kwd.map.as_ref()?;
        if (map.width, map.height) != (entry.width, entry.height) {
            return None;
        }
        let mut pixels = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let coordinate = |i, input, output| (u64::from(i) * u64::from(input) / u64::from(output)) as u32;
                let (tx, ty) = (coordinate(x, map.width, w), coordinate(y, map.height, h));
                let index = map_thumbnail_index(&kwd, map.width, map.height, tx, ty, map.tile(tx, ty)?);
                pixels.push(first_row.get(index).copied().unwrap_or(0) | 0xFF00_0000);
            }
        }
        textures.put(&key, w, h, pixels);
    }
    Some((key, w, h))
}

fn fill_map_rows(
    screen: &mut Screen, maps: &[MapEntry], selected: usize,
    prefix: &str, choose: &str, page: &str,
) {
    if let Some(table) = find_node_mut(&mut screen.root, "mapsTable") {
        table.children.clear();
        table.tag = "panel".into();
        table.attrs.insert("childLayout".into(), "vertical".into());
        table.attrs.insert("width".into(), "100%".into());
        let page_size = 8;
        let start = selected / page_size * page_size;
        for (index, map) in maps.iter().enumerate().skip(start).take(page_size) {
            let players = map.player_count.unwrap_or(0).to_string();
            let size = format!("{} x {}", map.width, map.height);
            let mut row = list_row(&[
                (map.localized_name.as_deref().unwrap_or(&map.name), "50%", "left"),
                (players.as_str(), "25%", "right"),
                (size.as_str(), "25%", "right"),
            ]);
            let mut attrs = row.attrs.clone();
            attrs.insert("click".to_string(), format!("{choose}({index})"));
            if index == selected {
                attrs.insert("backgroundColor".to_string(), "#40ffffff".to_string());
            }
            row.id = Some(format!("{prefix}-{index}"));
            row.attrs = attrs;
            table.children.push(row);
        }
        if maps.len() > page_size {
            let counter = format!("{}/{}", start / page_size + 1, maps.len().div_ceil(page_size));
            let mut pager = list_row(&[("<", "33%", "center"), (&counter, "34%", "center"), (">", "33%", "center")]);
            for (column, next) in [(0, start.saturating_sub(page_size)), (2, (start + page_size).min(maps.len() - 1))] {
                pager.children[column].attrs.insert("click".into(), format!("{page}({next})"));
            }
            table.children.push(pager);
        }
    }
}

/// Текст титров (`CreditsControl.xml`): пары «имя — роль».
const CREDIT_LINES: &[(&str, &str)] = &[
    ("Colin Robinson", "${menu.2733}"),
    ("Nick Goldsworthy", "${menu.377}"),
    ("Pete Blow", "${menu.379}"),
    ("Graham Harbour", "${menu.379}"),
    ("Wayne Frost", "${menu.379}"),
    ("Jon Lawrence", "${menu.2734}"),
    ("Alex Peters", "${menu.381}"),
    ("Martin Bell", "${menu.402}"),
    ("Andy Cakebread", "${menu.380}"),
    ("Paul Carpenter", "${menu.380}"),
    ("Michael A Carr", "${menu.380}"),
    ("Alex Dowdeswell", "${menu.380}"),
    ("David Foskett", "${menu.380}"),
    ("Colin Moore", "${menu.380}"),
    ("Mark Stacey", "${menu.380}"),
    ("Matthew Whitton", "${menu.380}"),
    ("Thomas Anderson", "${menu.380}"),
    ("Carsten Sorenson", "${menu.380}"),
    ("Mark Huntley", "${menu.416}"),
    ("Ian Shaw", "${menu.415}"),
    ("Robin Green", "${menu.415}"),
    ("Jarl Ostensen", "${menu.415}"),
    ("Mark Feldman", "${menu.415}"),
    ("Martin Griffiths", "${menu.2735}"),
    ("Austin Ellis", "${menu.2737}"),
    ("Mark Lamport", "${menu.385}"),
];

/// Собрать прокручиваемую ленту титров в `creditsPanel`.
fn fill_credits(doc: &mut UiDocument, texts: &HashMap<u32, String>) {
    let Some(screen) = doc.screen_mut(CREDITS_SCREEN) else {
        return;
    };
    let Some(panel) = find_control_mut(&mut screen.root, "creditsPanel") else {
        return;
    };
    let mut attrs = HashMap::new();
    attrs.insert("childLayout".to_string(), "vertical".to_string());
    attrs.insert("width".to_string(), "100%".to_string());
    attrs.insert("marginTop".to_string(), "0px".to_string());
    let mut scroll = UiNode {
        id: Some("creditScroll".to_string()),
        tag: "panel".to_string(),
        attrs,
        ..UiNode::default()
    };
    let mut gap = HashMap::new();
    gap.insert("height".to_string(), "200px".to_string());
    scroll.children.push(UiNode {
        tag: "panel".to_string(),
        attrs: gap,
        ..UiNode::default()
    });
    for &(name, role) in CREDIT_LINES {
        let role = crate::menu_assets::substitute(role, texts);
        scroll.children.push(list_row(&[
            (name, "50%", "left"),
            (role.as_str(), "50%", "right"),
        ]));
    }
    panel.children = vec![scroll];
}

/// Сдвинуть ленту титров на `scroll` пикселей вверх.
fn apply_credits_scroll(doc: &mut UiDocument, scroll: f32) {
    if let Some(screen) = doc.screen_mut(CREDITS_SCREEN) {
        if let Some(node) = find_node_mut(&mut screen.root, "creditScroll") {
            node.attrs
                .insert("marginTop".to_string(), format!("-{scroll:.1}px"));
        }
    }
}

/// Развернуть ссылки на словари прямо в узлах разметки.
fn apply_texts(doc: &mut UiDocument, assets: &MenuAssets) {
    for screen in &mut doc.screens {
        substitute_node(&mut screen.root, assets);
    }
}

fn substitute_node(node: &mut UiNode, assets: &MenuAssets) {
    if let Some(text) = &node.text {
        let replaced = assets.substitute(text);
        if replaced != *text {
            node.text = Some(replaced);
        }
    }
    for child in &mut node.children {
        substitute_node(child, assets);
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

#[cfg(test)]
mod tests {
    #[test]
    fn nomovies_changes_only_the_initial_menu_transition() {
        assert_eq!(menu_startup(false, false), MenuStartup::Intro);
        assert_eq!(menu_startup(true, false), MenuStartup::Main);
        // The established automation override must keep its own destination.
        assert_eq!(menu_startup(false, true), MenuStartup::Capture);
        assert_eq!(menu_startup(true, true), MenuStartup::Capture);
    }

    #[test]
    fn computer_player_setting_defaults_on_and_reads_profile_override() {
        let mut profile = super::CampaignProgress::new("unused.properties");
        assert!(super::MenuSettings::load(&profile).computer_player);
        profile.set("ComputerPlayer", "false");
        assert!(!super::MenuSettings::load(&profile).computer_player);
        assert!(profile.to_properties().contains("ComputerPlayer(bool)=false"));
    }

    use super::*;

    fn temp_properties(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "openkeeper-menu-{}-{tag}.properties",
            std::process::id()
        ))
    }

    #[test]
    fn fallback_map_keeps_the_same_discovered_and_full_moon_secrets() {
        let mut progress = CampaignProgress::new("fallback.properties");
        for n in 1..=4 {
            progress.mark_completed(&CampaignLevel::new(LevelType::Level, n));
        }
        let first = CampaignLevel::new(LevelType::Secret, 1);
        let second = CampaignLevel::new(LevelType::Secret, 2);
        let hidden = CampaignLevel::new(LevelType::Secret, 3);
        let full_moon = CampaignLevel::new(LevelType::Secret, 5);
        progress.set_secret_level_status(&first, SecretLevelStatus::Discovered);
        progress.set_secret_level_status(&second, SecretLevelStatus::InProgress);
        let regular = fallback_campaign_choices(&progress, false);
        assert!(regular.contains(&first) && regular.contains(&second));
        assert!(!regular.contains(&hidden) && !regular.contains(&full_moon));
        assert!(fallback_campaign_choices(&progress, true).contains(&full_moon));
    }

    #[test]
    fn all_campaign_routes_survive_reloads_and_replays() {
        for six in ["a", "b"] {
            for eleven in ["a", "b", "c"] {
                for fifteen in ["a", "b"] {
                    let path = temp_properties(&format!("route-{six}{eleven}{fifteen}"));
                    let mut progress = CampaignProgress::new(&path);
                    progress.set("MusicVolume", "0.25");
                    for n in 1..=LAST_LEVEL {
                        assert_eq!(progress.next_playable_level(), n);
                        let levels = campaign_choices(&progress);
                        assert!(levels.iter().all(|l| l.level <= n));
                        let suffix = match n { 6 => six, 11 => eleven, 15 => fifteen, _ => "" };
                        let mission = levels.iter().find(|l| l.level == n && l.variation() == suffix).unwrap();
                        progress.record_win(mission);
                        progress.save().unwrap();
                        progress = CampaignProgress::load(&path).unwrap();
                        assert_eq!(progress.level_status(mission), LevelStatus::Completed);
                        assert_eq!(progress.level_number(), n + 1);
                    }
                    assert_eq!(campaign_choices(&progress).len(), 24);
                    for kind in [LevelType::Level, LevelType::Secret, LevelType::MPD, LevelType::Skirmish] {
                        progress.record_win(&CampaignLevel::new(kind, 1));
                        // Java records last win + 1 even on replay or
                        // alternate mode; map unlocks still use statuses.
                        assert_eq!(progress.level_number(), 2);
                        assert_eq!(progress.next_playable_level(), 21);
                    }
                    assert_eq!(progress.get("MusicVolume"), Some("0.25"));
                    std::fs::remove_file(path).unwrap();
                }
            }
        }
    }

    /// Файл этапов загрузки: целое 0..=100, остальное игнорируется.
    #[test]
    fn result_channel_distinguishes_missing_corrupt_and_real_outcomes() {
        let path = result_file_path();
        assert_eq!(read_level_outcome(&path).unwrap(), (LevelOutcome::None, None));
        crate::launch::publish(&path, "error").unwrap();
        assert_eq!(read_level_outcome(&path).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        std::fs::remove_file(&path).unwrap();
        crate::launch::publish(&path, "won").unwrap();
        assert_eq!(read_level_outcome(&path).unwrap(), (LevelOutcome::Won, None));
        std::fs::write(&path, "lost\nseconds=42\n").unwrap();
        assert_eq!(read_level_outcome(&path).unwrap(), (LevelOutcome::Lost, Some(42)));
        assert_eq!(LevelOutcome::from_exit_code(Some(1)), LevelOutcome::None);
        assert_eq!(LevelOutcome::from_exit_code(Some(i32::from(crate::launch::RESULT_WON_EXIT))), LevelOutcome::Won);
        assert_eq!(LevelOutcome::from_exit_code(Some(i32::from(crate::launch::RESULT_LOST_EXIT))), LevelOutcome::Lost);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn campaign_win_is_recorded_once_when_storage_becomes_available() {
        let blocked = result_file_path();
        std::fs::write(&blocked, "not a directory").unwrap();
        let path = blocked.join("openkeeper.properties");
        let level = CampaignLevel::new(LevelType::Level, 1);
        assert!(persist_campaign_win(&path, &level).is_err());
        std::fs::remove_file(&blocked).unwrap();
        let progress = persist_campaign_win(&path, &level).unwrap();
        assert_eq!(progress.level_attempts(&level), 1);
        assert_eq!(CampaignProgress::load(&path).unwrap().level_attempts(&level), 1);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&blocked).unwrap();
    }

    #[test]
    fn parse_loading_progress_reads_percent() {
        assert_eq!(parse_loading_progress(""), None);
        assert_eq!(parse_loading_progress("40"), Some(40));
        assert_eq!(parse_loading_progress("  70  "), Some(70));
        assert_eq!(parse_loading_progress("100"), Some(100));
        assert_eq!(parse_loading_progress("101"), None);
        assert_eq!(parse_loading_progress("abc"), None);
    }

    /// Java `CreditsControl.xml`: autoScroll length=70000 мс на 8500 nifty-px —
    /// цикл титров длится ровно 70 с.
    #[test]
    fn credits_cycle_is_70_seconds() {
        assert!((CREDITS_LENGTH / CREDITS_SCROLL_SPEED - 70.0).abs() < 1e-4);
    }

    #[test]
    fn time_to_string_matches_java_utils() {
        assert_eq!(time_to_string(0), "00:00");
        assert_eq!(time_to_string(65), "01:05");
        assert_eq!(time_to_string(3661), "01:01:01");
        assert_eq!(time_to_string(90061), "1 01:01:01");
    }

    #[test]
    fn escape_returns_to_java_parent_screen() {
        assert_eq!(escape_target(SELECT_SCREEN), Some("singlePlayer"));
        assert_eq!(escape_target(OPTIONS_MAIN), Some("start"));
        assert_eq!(escape_target(OPTIONS_GRAPHICS), Some(OPTIONS_MAIN));
        assert_eq!(escape_target(OPTIONS_SOUND), Some(OPTIONS_MAIN));
        assert_eq!(escape_target(OPTIONS_CONTROL), Some(OPTIONS_MAIN));
        assert_eq!(escape_target(EXTRAS_SCREEN), Some("start"));
        assert_eq!(escape_target(HISCORES_SCREEN), Some(EXTRAS_SCREEN));
        assert_eq!(escape_target(MOVIES_SCREEN), Some(EXTRAS_SCREEN));
        assert_eq!(escape_target(CREDITS_SCREEN), Some(EXTRAS_SCREEN));
        assert_eq!(escape_target(CUTSCENE_LOCKED_SCREEN), Some(EXTRAS_SCREEN));
        assert_eq!(escape_target("start"), None);
    }

    #[test]
    fn escape_never_exits_the_launcher_or_a_running_level() {
        assert_eq!(menu_escape_action("start", false), MenuEscapeAction::Stay);
        assert_eq!(menu_escape_action("loading", true), MenuEscapeAction::Stay);
        assert_eq!(menu_escape_action("start", true), MenuEscapeAction::Stay);
        assert_eq!(menu_escape_action("unknown-subscreen", false), MenuEscapeAction::Navigate("start"));
        assert_eq!(menu_escape_action(OPTIONS_SOUND, false), MenuEscapeAction::Navigate(OPTIONS_MAIN));
        assert_eq!(menu_escape_action(BRIEFING_SCREEN, false), MenuEscapeAction::CancelBriefing);
    }

    #[test]
    fn lobby_map_page_has_visible_clickable_rows() {
        let mut doc = UiDocument::parse(MAIN_MENU_XML).unwrap();
        prepare_extra_screens(&mut doc);
        let maps = (0..11).map(|n| MapEntry {
            file: PathBuf::from(format!("map{n}.kwd")), name: format!("Map {n}"), localized_name: None, player_count: Some(2),
            width: 32, height: 32,
        }).collect();
        let lobby = LocalLobby::new(maps);
        for index in [0, 7, 8, 10] {
            fill_map_select_screen(&mut doc, &lobby, &HashMap::new(), index);
            let screen = doc.screen(SKIRMISH_MAP_SCREEN).unwrap();
            screen.layout(960.0, 600.0);
            let [x,y,w,h] = screen.rect(&format!("skirmish-map-{index}")).unwrap();
            assert!(w > 0.0 && h > 0.0 && y >= 0.0 && y+h <= 600.0);
            assert_eq!(screen.hit(x+w/2.0, y+h/2.0), Some(format!("lobbySelectMap({index})")));
        }
    }

    #[test]
    fn custom_mpd_map_rows_select_briefing_not_skirmish() {
        let mut doc = UiDocument::parse(MAIN_MENU_XML).unwrap();
        prepare_extra_screens(&mut doc);
        let maps: Vec<_> = (0..11).map(|n| MapEntry {
            file: PathBuf::from(format!("pet{n}.kwd")), name: format!("Pet {n}"),
            localized_name: Some("Localized MPD".to_string()), player_count: Some(1), width: 32, height: 32,
        }).collect();
        for index in [0, 8, 10] {
            fill_custom_mpd_map_screen(&mut doc, &maps, index);
            let screen = doc.screen(CUSTOM_MPD_MAP_SCREEN).unwrap();
            let commands = screen.layout(960.0, 600.0);
            assert!(commands.iter().any(|cmd| matches!(
                &cmd.kind, ok_ui::DrawKind::Text { text, .. } if text == "Localized MPD"
            )));
            let [x, y, w, h] = screen.rect(&format!("custom-mpd-map-{index}")).unwrap();
            assert!(w > 0.0 && h > 0.0 && y >= 0.0 && y + h <= 600.0);
            assert_eq!(screen.hit(x+w/2.0, y+h/2.0), Some(format!("selectCustomMpd({index})")));
        }
        assert_eq!(escape_target(CUSTOM_MPD_MAP_SCREEN), Some("myPetDungeon"));
    }

    #[cfg(windows)]
    #[test]
    fn secret_requires_item_and_preserves_child_settings() {
        use crate::campaign::SecretLevelStatus;
        let path = temp_properties("hidden-land");
        let marker = path.with_extension("secret");
        let _ = std::fs::remove_file(&marker);
        let mut progress = CampaignProgress::new(&path);
        progress.save().unwrap();
        let level = CampaignLevel::new(LevelType::Level, 5);
        let secret = CampaignLevel::new(LevelType::Secret, 1);
        MenuApp::collect_secret(&mut progress, &level, &marker);
        assert_eq!(progress.secret_level_status(&secret), SecretLevelStatus::NotDiscovered);
        let mut child = CampaignProgress::load(&path).unwrap();
        child.set("AudioOutputMode", "SPEAKERS");
        child.save().unwrap();
        std::fs::write(&marker, b"discovered").unwrap();
        MenuApp::collect_secret(&mut progress, &level, &marker);
        let saved = CampaignProgress::load(&path).unwrap();
        assert_eq!(saved.secret_level_status(&secret), SecretLevelStatus::Discovered);
        assert_eq!(saved.get("AudioOutputMode"), Some("SPEAKERS"));
        assert!(!marker.exists());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rates_follow_monitor_and_wrap_to_auto() {
        let mut display = DisplaySettings::default();
        display.select_rate([120, 60].into_iter());
        assert_eq!(display.hz, 0);
        display.cycle("fullscreen");
        for expected in [60, 120, 0] {
            display.select_rate([120, 60, 60].into_iter());
            assert_eq!(display.hz, expected);
        }
        assert!(display.gamma);
        display.cycle("gammaCorrection");
        assert!(!display.gamma);
    }

    #[test]
    fn gamma_defaults_to_java_srgb_but_explicitly_disabled_wins() {
        let mut progress = CampaignProgress::new("unused.properties");
        assert!(MenuSettings::load(&progress).display.gamma);
        progress.set("GammaCorrection", "false");
        assert!(!MenuSettings::load(&progress).display.gamma);
    }

    #[test]
    fn depth_settings_cycle_with_adapter_safe_fallback_order() {
        let mut display = DisplaySettings::default();
        assert_eq!(display.depth_order(), [16, 24, 32]);
        for (selected, expected) in [(24, [24, 16, 32]), (32, [32, 24, 16]), (16, [16, 24, 32])] {
            display.cycle("bitDepth");
            assert_eq!(display.depth_bits, selected);
            assert_eq!(display.depth_order(), expected);
        }
        let mut progress = CampaignProgress::new("unused.properties");
        progress.set("DepthBits", "8");
        assert_eq!(MenuSettings::load(&progress).display.depth_bits, 16);
    }

    #[test]
    fn menu_settings_round_trip_through_properties() {
        let path = temp_properties("round-trip");
        let mut progress = CampaignProgress::new(&path);
        let settings = MenuSettings {
            display: DisplaySettings { resolution: Some((1280, 720)), fullscreen: true,
                vsync: false, samples: 4, anisotropy: 8, gamma: true, hz: 120, depth_bits: 24 },
            master_volume: 0.25,
            music_volume: 0.5,
            voice_volume: 0.75,
            sfx_volume: 0.1,
            music_enabled: false,
            voice_enabled: true,
            sfx_enabled: false,
            game_speed: 2.0,
            scroll_speed: 0.5,
            mouse_sensitivity: 1.5,
            mouse_invert: true,
            use_cursors: false,
            computer_player: false,
            output: ok_audio::mixer::OutputMode::Headphones,
        };
        settings.save(&mut progress);
        progress.save().expect("save properties");
        let loaded = CampaignProgress::load(&path).expect("load properties");
        assert_eq!(MenuSettings::load(&loaded), settings);
        let _ = std::fs::remove_file(&path);
    }

    /// Экран `myPetDungeon` с заблокированными строками mpd2..mpd6 —
    /// минимальный документ для `unlock_mpd_maps`.
    fn mpd_screen_doc() -> UiDocument {
        let mut list = UiNode {
            id: Some("mpdList".to_string()),
            tag: "panel".to_string(),
            ..UiNode::default()
        };
        for index in 2..=6u8 {
            let mut row = UiNode {
                tag: "panel".to_string(),
                ..UiNode::default()
            };
            row.id = Some(format!("mpd{index}"));
            row.attrs
                .insert("style".to_string(), "menuTextDisabled".to_string());
            list.children.push(row);
        }
        let root = UiNode {
            tag: "layer".to_string(),
            children: vec![list],
            ..UiNode::default()
        };
        UiDocument {
            screens: vec![Screen::new("myPetDungeon", root)],
            ..UiDocument::default()
        }
    }

    /// `unlockMPDMaps`: mpdN открывается (стиль `menuText` + действие
    /// `selectMPDLevel(N)`) только когда пройден предыдущий MPD-уровень;
    /// остальные строки остаются заблокированными и без действия.
    #[test]
    fn unlock_mpd_maps_gates_on_previous_mpd_level() {
        let path = temp_properties("mpd-unlock");
        let mut progress = CampaignProgress::new(&path);

        // Ни один MPD-уровень не пройден — всё остаётся заблокированным.
        let mut doc = mpd_screen_doc();
        unlock_mpd_maps(&mut doc, &progress);
        for index in 2..=6u8 {
            let root = &mut doc.screens[0].root;
            let node = find_node_mut_in(root, &format!("mpd{index}")).unwrap();
            assert_eq!(
                node.attrs.get("style").map(String::as_str),
                Some("menuTextDisabled"),
                "mpd{index} должен оставаться заблокированным"
            );
            assert!(
                !node.attrs.contains_key("click"),
                "mpd{index} не должен иметь действия"
            );
        }

        // Пройден MPD1 — открывается только mpd2.
        progress.mark_completed(&CampaignLevel::new(LevelType::MPD, 1));
        unlock_mpd_maps(&mut doc, &progress);
        let node = find_node_mut_in(&mut doc.screens[0].root, "mpd2").unwrap();
        assert_eq!(node.attrs.get("style").map(String::as_str), Some("menuText"));
        assert_eq!(
            node.attrs.get("click").map(String::as_str),
            Some("selectMPDLevel(2)")
        );
        for index in 3..=6u8 {
            let root = &mut doc.screens[0].root;
            let node = find_node_mut_in(root, &format!("mpd{index}")).unwrap();
            assert_eq!(
                node.attrs.get("style").map(String::as_str),
                Some("menuTextDisabled"),
                "mpd{index} ещё не открыт: предыдущий MPD не пройден"
            );
            assert!(!node.attrs.contains_key("click"));
        }

        // Пройден ещё и MPD5 — открывается и mpd6.
        progress.mark_completed(&CampaignLevel::new(LevelType::MPD, 5));
        unlock_mpd_maps(&mut doc, &progress);
        let node = find_node_mut_in(&mut doc.screens[0].root, "mpd6").unwrap();
        assert_eq!(node.attrs.get("style").map(String::as_str), Some("menuText"));
        assert_eq!(
            node.attrs.get("click").map(String::as_str),
            Some("selectMPDLevel(6)")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn movie_list_follows_campaign_progress() {
        let progress = CampaignProgress::new("unused.properties");
        let intro = cutscene::cutscene(0).expect("intro cutscene");
        assert!(cutscene_viewable(intro, &progress));
        assert_eq!(movie_action(intro, &progress), "playMovie(INTRO)");

        let level1 = cutscene::cutscene(1).expect("level 1 cutscene");
        assert!(!cutscene_viewable(level1, &progress));
        assert_eq!(
            movie_action(level1, &progress),
            format!("goToScreen({CUTSCENE_LOCKED_SCREEN})")
        );

        let mut progress = CampaignProgress::new("unused.properties");
        progress.mark_completed(&CampaignLevel::new(LevelType::Level, 1));
        assert!(cutscene_viewable(level1, &progress));
        assert_eq!(
            movie_action(level1, &progress),
            "playMovie(CutSceneLevel1)"
        );
    }
}


#[cfg(test)]
#[test]
fn offline_map_thumbnail_uses_java_palette_indexes() {
    use ok_assets::kwd::terrain::{terrain_flag as f, Terrain};
    let kwd = KwdFile {
        water_terrain_id: Some(2),
        terrain_tiles: Some([(1, Terrain {
            terrain_id: 1, flags: f::ROOM | f::OWNABLE, ..Default::default()
        })].into_iter().collect()),
        ..Default::default()
    };
    let mut tile = ok_assets::kwd::Tile {
        terrain_id: 1, player_id: 3, bridge: ok_assets::kwd::BridgeTerrainType::None, unknown: 0
    };
    assert_eq!(map_thumbnail_index(&kwd, 10, 10, 1, 2, &tile), 38);
    tile.terrain_id = 2;
    assert_eq!(map_thumbnail_index(&kwd, 10, 10, 1, 2, &tile), 8);
    assert_eq!(map_thumbnail_index(&kwd, 10, 10, 0, 2, &tile), 46);
}

#[test]
fn menu_cinematic_samples_between_authored_keys_then_holds_the_last_pose() {
    let spec = FrontendTransition::parse("doTransition(253, briefing, null)").unwrap();
    assert_eq!((spec.path, spec.target, spec.static_path), (253, "briefing", None));
    let skirmish = FrontendTransition::parse("doTransition(271,skirmishLobby,273)").unwrap();
    assert_eq!(skirmish.static_path, Some(273));
    assert!(FrontendTransition::parse("doTransition(271,screen,null,spurious)").is_none());
    let key = KcsEntry {
        position: [0., 0., 0.], direction: [1., 0., 0.],
        left: [0., 0., 1.], up: [0., -1., 0.], lens: 0.5, near: 0.1,
    };
    let end = KcsEntry { position: [12., 0., 0.], lens: 0.9, ..key };
    let mut camera = PlayerCamera::new(CameraPreset::default(), [1., 1.]);
    let motion = FrontendMotion::new(&spec, vec![key, end], [3., 1., 4.],
        camera.clone(), Instant::now()).unwrap();
    assert!(!motion.sample(0., &mut camera));
    assert_eq!(camera.eye, [3., 1., 4.]);
    assert!(!motion.sample(1. / 30., &mut camera));
    assert!((camera.eye[0] - 9.).abs() < 0.0001);
    assert!(motion.sample(2. / 30., &mut camera));
    assert_eq!(camera.eye, [15., 1., 4.]);
}

#[cfg(test)]
#[test]
fn briefing_renders_only_the_authored_subobjectives_and_gates_campaign_extras() {
    use ok_ui::DrawKind;
    let mut doc = UiDocument::parse(MAIN_MENU_XML).unwrap();
    let screen = doc.screen_mut(BRIEFING_SCREEN).unwrap();
    prepare_briefing_objective_panels(screen);
    let expected = [("- Первая цель", "- Третья цель"), ("- First", "- Third")];

    // The same screen is reused. Neither a hidden row nor a hidden panel
    // from a previous level should suppress a newly supplied caption.
    for (index, kind) in [LevelType::Level, LevelType::Secret].into_iter().enumerate() {
        let input = if index == 0 { ["Первая цель", "", "Третья цель"] } else { ["First", "", "Third"] };
        assert_eq!(set_briefing_subobjectives(screen, kind, input), kind == LevelType::Level);
        for (width, height) in [(1024., 768.), (1366., 768.)] {
            let commands = screen.layout(width, height);
            let y = |wanted: &str| commands.iter().find_map(|command| match &command.kind {
                DrawKind::Text { text, .. } if text == wanted => Some(command.rect[1]),
                _ => None,
            }).expect("localized objective drawn");
            assert!(y(expected[index].0) < y(expected[index].1));
        }
    }
    assert!(!set_briefing_subobjectives(screen, LevelType::MPD, ["", "", ""]));
    let next = screen.layout(1024., 768.);
    assert!(!next.iter().any(|c| matches!(&c.kind, DrawKind::Text { text, .. } if text == "- Third")));
    assert!(!set_briefing_subobjectives(screen, LevelType::CustomMpd, ["", "Pet Dungeon goal", ""]));
    assert!(!set_briefing_subobjectives(screen, LevelType::Level, ["", "", ""]));
}


#[cfg(test)]
#[test]
fn briefing_resizes_long_objective_rows_without_losing_authored_words() {
    let mut doc = UiDocument::parse(MAIN_MENU_XML).unwrap();
    let screen = doc.screen_mut(BRIEFING_SCREEN).unwrap();
    let glyphs = (' '..='~').map(|ch| ok_assets::font::Glyph {
        character: ch as u32, x: 0, y: 0, width: 10, height: 14,
        x_offset: 0, y_offset: 0, x_advance: 10, page: 0,
    }).collect();
    let fonts = [FontAsset {
        fnt: "info face=\"Frontend14\" size=14
common lineHeight=14
".to_owned(),
        pages: Vec::new(), glyphs, page_file_names: Vec::new(), image_size: 16,
    }];
    let long = "Build rooms for your creatures and claim a Portal before digging any more passages.";
    set_briefing_subobjectives(screen, LevelType::Level, [long, "A second objective", ""]);
    reflow_briefing_objectives(screen, &fonts, None, 480., 720.);
    let narrow = screen.text("subObjective1").unwrap().to_owned();
    assert!(narrow.contains('\n'));
    let first = screen.rect("subObjective1").unwrap();
    let second = screen.rect("subObjective2").unwrap();
    assert!(first[1] + first[3] <= second[1], "the rows overlap: {first:?}, {second:?}");
    reflow_briefing_objectives(screen, &fonts, None, 1600., 900.);
    let wide = screen.text("subObjective1").unwrap();
    assert!(wide.lines().count() < narrow.lines().count());
    assert_eq!(wide.split_whitespace().collect::<Vec<_>>(), format!("- {long}").split_whitespace().collect::<Vec<_>>());
}
