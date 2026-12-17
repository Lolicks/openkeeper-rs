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
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::campaign::{
    CampaignLevel, CampaignProgress, LevelStatus, LevelType, LocalLobby, MapEntry,
    SecretLevelStatus, LAST_LEVEL,
};
#[cfg(windows)]
use crate::campaign_session::{self, LevelProfile, ManagedChild};
use crate::cursor::{CursorKind, CursorManager};
use crate::cutscene::{self, CutsceneDef, CutscenePlayer};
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
/// HiScores.dat из установки (Java конвертирует его в HiScores.okh).
const HISCORES_FILE: &str = "Data/Settings/HiScores.dat";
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

/// Запуск главного меню. При ошибке запуска возвращаем причину вызывающему коду.
///
/// `EventLoop` и окно создаются ровно один раз: winit на Windows не даёт
/// пересоздать event loop в том же процессе. Выбранный уровень запускается
/// дочерним процессом из самого event loop (см. [`MenuApp::spawn_level`]),
/// а после его выхода меню просто показывает дебрифинг / `start`, не
/// закрывая и не пересоздавая окно.
#[cfg(windows)]
pub fn run(dk2_root: PathBuf) -> Result<(), String> {
    let assets = MenuAssets::load(&dk2_root)
        .map_err(|error| format!("Не удалось загрузить ассеты меню: {error}"))?;
    let mut app = MenuApp::new(dk2_root, assets)?;
    let event_loop = EventLoop::new().map_err(|error| format!("event loop: {error}"))?;
    let result = event_loop.run_app(&mut app);
    // Запрос выхода из resumed сам по себе не является ошибкой winit.
    app.startup_result.and(result.map_err(|error| format!("run_app: {error}")))
}

/// До готовности рендера не скрывать системный курсор и не запускать звук
/// или вступительные ролики. Окно, созданное до отказа D3D9, здесь же отпускается.
#[cfg(any(windows, test))]
trait MenuStartup {
    type Window;

    fn init_renderer(&mut self, window: &Self::Window) -> Result<(), String>;
    fn activate_window(&mut self, window: Self::Window);
    fn start_media(&mut self);

    fn resume_menu(
        &mut self,
        window: Result<Self::Window, String>,
        exit: impl FnOnce(),
    ) -> Result<(), String> {
        let result = window.and_then(|window| {
            self.init_renderer(&window)?;
            self.activate_window(window);
            self.start_media();
            Ok(())
        });
        if result.is_err() {
            exit();
        }
        result
    }
}

/// When a menu action launches a movie without a mentor line, decide whether
/// to advance it immediately or leave playback to the first menu update.
#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
pub(crate) enum SpeechlessMovieStart {
    PreRoll,
    FirstMenuUpdate,
}

#[cfg(any(windows, test))]
pub(crate) fn prepare_menu_cutscene(
    dk2_root: &Path,
    def: CutsceneDef,
    audio: Option<&AudioEngine>,
    start: SpeechlessMovieStart,
) -> CutscenePlayer {
    let no_speech = def.speech_id.is_none();
    let mut player = CutscenePlayer::open(dk2_root, def, audio);
    if no_speech {
        match start {
            SpeechlessMovieStart::PreRoll => player.update(cutscene::READING_DELAY_SECONDS),
            // Java queues MovieState; it initializes on the next update.
            SpeechlessMovieStart::FirstMenuUpdate => player.skip_reading_delay(),
        }
    }
    player
}

#[cfg(any(windows, test))]
pub(crate) fn menu_movie_entry(movie: &str) -> (CutsceneDef, &'static str, SpeechlessMovieStart) {
    match cutscene::cutscenes().iter().find(|def| def.click == movie).cloned() {
        Some(def) => (def, MOVIES_SCREEN, SpeechlessMovieStart::FirstMenuUpdate),
        None => (
            CutsceneDef {
                level: 0,
                image: String::new(),
                click: movie.to_string(),
                movie: movie.to_string(),
                speech_id: None,
            },
            EXTRAS_SCREEN,
            SpeechlessMovieStart::PreRoll,
        ),
    }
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

/// Load the same profile after every proven child exit, even without a result.
#[cfg(any(windows, test))]
pub(crate) fn read_menu_profile(path: &Path) -> std::io::Result<(CampaignProgress, MenuSettings)> {
    let progress = CampaignProgress::load(path)?;
    let settings = MenuSettings::load(&progress);
    Ok((progress, settings))
}

/// Called only after the level process exits: its pause menu may have saved
/// preferences since this menu loaded its progress snapshot.
#[cfg(any(windows, test))]
fn save_victory_progress(
    progress: &mut CampaignProgress,
    level: &CampaignLevel,
) -> std::io::Result<u32> {
    let mut latest = CampaignProgress::load(progress.path())?;
    let attempts = latest.increase_attempts(level);
    latest.mark_completed(level);
    latest.set_level_number(level.level.saturating_add(1));
    latest.save()?;
    *progress = latest;
    Ok(attempts)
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

/// Настройки меню, сохраняемые в `openkeeper.properties` теми же ключами,
/// что и Java `Settings.Setting` (`MasterVolume`, `GameSpeed`, ...).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuSettings {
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
}

impl Default for MenuSettings {
    fn default() -> Self {
        Self {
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
        }
    }

    /// Записать настройки в Properties (файл сохраняет вызывающий).
    pub(crate) fn save(&self, progress: &mut CampaignProgress) {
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
        SELECT_SCREEN => Some("singlePlayer"),
        OPTIONS_MAIN => Some("start"),
        OPTIONS_GRAPHICS | OPTIONS_SOUND | OPTIONS_CONTROL => Some(OPTIONS_MAIN),
        EXTRAS_SCREEN => Some("start"),
        HISCORES_SCREEN | MOVIES_SCREEN | CUTSCENE_LOCKED_SCREEN | CREDITS_SCREEN => {
            Some(EXTRAS_SCREEN)
        }
        _ => None,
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

#[cfg(windows)]
struct MenuApp {
    startup_result: Result<(), String>,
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
    /// Корень установки DK2 — путь к картам кампании.
    dk2_root: PathBuf,
    /// Ассеты меню: бандлы брифинга и картинки FrontEnd.WAD.
    assets: MenuAssets,
    /// Прогресс кампании (Java Properties).
    progress: CampaignProgress,
    /// A failed post-child read must not authorize writing the old snapshot.
    profile_current: bool,
    /// Настройки звука/управления из тех же Properties.
    settings: MenuSettings,
    /// Ползунок, который сейчас тянут мышью.
    dragging_slider: Option<String>,
    /// Прокрутка титров и время прошлого шага.
    credits_scroll: f32,
    credits_last: Instant,
    /// Куда вернуться после ролика из списка (`movies`), иначе как Java.
    cutscene_return: Option<String>,
    /// Уровень, чей брифинг сейчас показан (стартует по `startLevel(campaign)`).
    pending: Option<CampaignLevel>,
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
    /// Локальное лобби (`LobbyState` + `LocalLobby`): участники, карта,
    /// готовность. Создаётся при `startSkirmish`, живёт до запуска уровня.
    lobby: Option<LocalLobby>,
    /// Выбранная строка таблиц лобби (`playersTable`, `mapsTable`).
    lobby_selection: usize,
    map_selection: usize,
}

/// Дочерний процесс уровня: итог читается после его выхода.
struct PendingGame {
    child: std::process::Child,
    level: CampaignLevel,
    result_path: PathBuf,
    /// Файл этапов загрузки (`OPENKEEPER_PROGRESS_FILE`): дочерний
    /// процесс пишет честный процент, меню двигает полосу.
    progress_path: PathBuf,
    poll_error_logged: bool,
}

#[cfg(windows)]
impl ManagedChild for PendingGame {
    fn exited(&mut self) -> std::io::Result<bool> {
        Ok(self.child.try_wait()?.is_some())
    }

    fn kill(&mut self) -> std::io::Result<()> {
        self.child.kill()
    }

    fn wait(&mut self) -> std::io::Result<()> {
        self.child.wait().map(|_| ())
    }
}

#[cfg(windows)]
impl MenuApp {
    /// Собрать меню: разметка, ассеты и прогресс.
    fn new(dk2_root: PathBuf, assets: MenuAssets) -> Result<MenuApp, String> {
        let mut doc = UiDocument::parse(MAIN_MENU_XML)
            .map_err(|error| format!("MainMenu.xml: {error}"))?;
        if doc.screen("start").is_none() {
            return Err("в MainMenu.xml нет экрана start".into());
        }
        // Попап подтверждения не собирается `UiDocument` (это `<popup>`),
        // поэтому добавляем его синтетическим экраном с оригинальными текстами.
        doc.screens.push(confirm_screen());
        apply_texts(&mut doc, &assets.texts);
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

        let path = LevelProfile::menu_path().map_err(|error| format!("меню: путь профиля: {error}"))?;
        let (progress, settings, profile_current) = match read_menu_profile(&path) {
            Ok((progress, settings)) => (progress, settings, true),
            Err(error) => {
                log::warn!("меню: профиль {}: {error}", path.display());
                let progress = CampaignProgress::new(path);
                let settings = MenuSettings::load(&progress);
                (progress, settings, false)
            }
        };
        Ok(MenuApp {
            startup_result: Ok(()),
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
            dk2_root,
            assets,
            progress,
            profile_current,
            settings,
            dragging_slider: None,
            credits_scroll: 0.0,
            credits_last: Instant::now(),
            cutscene_return: None,
            pending: None,
            loading_progress: 0.0,
            loading_level: None,
            hud_creature_selection: std::collections::HashMap::new(),
            game: None,
            audio: None,
            ambient: Vec::new(),
            cutscene: None,
            cutscene_last: Instant::now(),
            cutscene_to_debriefing: false,
            cutscene_frame: None,
            cutscene_frame_size: None,
            cutscene_queue: Vec::new(),
            lobby: None,
            lobby_selection: 0,
            map_selection: 0,
            debrief_level: None,
        })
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

    /// Выход: снять фоновые голоса и все голоса меню.
    fn shutdown_audio(&mut self) {
        self.stop_ambient();
        let Some(audio) = &self.audio else { return };
        for category in [FRONT_END, OBJECT_FE_PARCHMENT, ONE_SHOT_ATMOS, ROOM_HERO_GATE] {
            audio.stop_all(category);
        }
    }

    /// Запустить катсцену (порт `playLevelWonCutscene` + `showCutscene`).
    ///
    /// Чёрный экран `cutscene` получает название ролика из `Text.str`,
    /// речь ментора и TGQ-ролик играет [`CutscenePlayer`]. Звукоряд меню
    /// умолкает на время катсцены (Java отключает `FrontEndSounds`).
    fn start_cutscene(
        &mut self,
        def: CutsceneDef,
        to_debriefing: bool,
        start: SpeechlessMovieStart,
    ) {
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
        let player = prepare_menu_cutscene(&self.dk2_root, def.clone(), self.audio.as_ref(), start);
        let movie_name = crate::menu_assets::substitute(&def.movie, &self.assets.texts);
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
        self.start_cutscene(bullfrog, false, SpeechlessMovieStart::PreRoll);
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
            let audio = self.audio.as_ref();
            player.update_from_menu(dt, |handle| {
                audio.is_some_and(|audio| audio.is_playing(handle))
            });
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
            self.start_cutscene(next, false, SpeechlessMovieStart::PreRoll);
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

    /// Пропуск катсцены (Esc/Space/Enter/ЛКМ): сразу к следующему экрану.
    fn skip_cutscene(&mut self) {
        {
            let Some(player) = self.cutscene.as_mut() else {
                return;
            };
            log::warn!("меню: катсцена пропущена");
            player.skip();
        }
        // Пропуск intro пропускает всю последовательность роликов.
        self.cutscene_queue.clear();
        self.finish_cutscene();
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

    /// Запись свипа камеры из `Data/Paths.WAD` (`EnginePath251.KCS` и т.п.):
    /// первая по `first=true`, иначе последняя (Java на стопе перехода
    /// применяет последнюю запись свипа, `Cinematic.onStop`).
    fn sweep_entry(&self, path_name: &str, first: bool) -> Option<KcsEntry> {
        let wad_path = self.dk2_root.join("Data").join("Paths.WAD");
        let wad = match WadFile::open(&wad_path) {
            Ok(wad) => wad,
            Err(error) => {
                log::warn!("меню: {}: {error}", wad_path.display());
                return None;
            }
        };
        let target = format!("{path_name}.KCS");
        let name = wad
            .wad_file_entries()
            .find(|entry| entry.eq_ignore_ascii_case(&target))?;
        let data = wad.get_file_data(name).ok()?;
        let kcs = KcsFile::parse(&data).ok()?;
        if first {
            kcs.entries.first().copied()
        } else {
            kcs.entries.last().copied()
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
        self.ensure_frontend();
        if self.frontend.is_some() {
            self.apply_camera_sweep("EnginePath251", false);
            self.show_screen(SELECT_SCREEN);
        } else {
            let next = self.progress.next_playable_level();
            log::warn!("меню: 3D-карта недоступна — брифинг уровня {next}");
            self.select_level(next);
        }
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

    fn click(&mut self, event_loop: &ActiveEventLoop) {
        if self.game.is_some() {
            return;
        }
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
            // Звук клика — до dispatch: смена экрана не должна его обрывать.
            self.play_click(&action);
            let kind = self
                .doc
                .screen(&self.screen)
                .and_then(|screen| find_node(&screen.root, &action))
                .and_then(|node| node.attrs.get("name"))
                .map(|name| name.trim().to_string());
            match kind.as_deref() {
                Some("horizontalSlider") => {
                    self.dragging_slider = Some(action);
                    self.drag_slider_to(position.x as f32);
                    return;
                }
                Some("checkbox") => {
                    if let Some(screen) = self.doc.screen(&self.screen) {
                        let checked = screen.is_checked(&action);
                        screen.set_checked(&action, !checked);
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
        if self.game.is_some() {
            return;
        }
        match action {
            "quitToOS()" => {
                if self.stop_game() {
                    event_loop.exit();
                }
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
                // `MainMenuScreenController.cancelLevelSelect`: выбранный
                // уровень есть (кампания) -> назад на 3D-карту, иначе (после
                // дебрifинга сирмиша) -> экран одиночной игры.
                if self.pending.is_some() {
                    log::warn!("меню: брифинг закрыт — карта кампании");
                    self.pending = None;
                    self.ensure_frontend();
                    if self.frontend.is_some() {
                        self.apply_camera_sweep("EnginePath251", false);
                        self.show_screen(SELECT_SCREEN);
                    } else {
                        self.show_screen("singlePlayer");
                    }
                } else {
                    log::warn!("меню: отмена без уровня — singlePlayer");
                    self.show_screen("singlePlayer");
                }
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
                // Звук/управление портированы; графику пока не применяем.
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
                    if self.stop_game() {
                        event_loop.exit();
                    }
                }
                other if self.doc.screen(other).is_some() => {
                    log::warn!("меню: экран {other}");
                    self.show_screen(other);
                }
                other => log::warn!("меню: нет экрана {other} в действии {action}"),
            }
            return;
        }
        // `doTransition(...,selectCampaignLevel,...)` из XML: 3D-карта.
        if action.starts_with("doTransition(") && action.contains(",selectCampaignLevel,") {
            self.open_campaign_level();
            return;
        }
        // Остальные `doTransition(id, screen, static)` просто меняют экран.
        if let Some(target) = action
            .strip_prefix("doTransition(")
            .and_then(|rest| rest.strip_suffix(')'))
            .and_then(|inner| inner.split(',').nth(1))
        {
            let target = target.trim();
            if self.doc.screen(target).is_some() {
                self.show_screen(target);
            } else {
                log::warn!("меню: нет экрана {target} в действии {action}");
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
        // Разрешение ближе всего к окну (`SingleBarLoadingState`:
        // двоичный поиск по доступным ширинам).
        let width = self
            .window
            .as_ref()
            .map(|window| window.inner_size().width.max(1))
            .unwrap_or(1024);
        let screens = [
            (400u32, 300u32),
            (512, 384),
            (640, 480),
            (800, 600),
            (1024, 768),
            (1280, 1024),
            (1600, 1200),
        ];
        let &(w, h) = screens
            .iter()
            .min_by_key(|&&(w, _)| (w as i64 - width as i64).abs())
            .unwrap_or(&(1024, 768));
        let name = format!("Textures/LoadingScreen/LoadingScreen{w}x{h}.png");
        if let Some((iw, ih, pixels)) = self.assets.frontend_image(&name) {
            self.textures.put(&name, iw, ih, logo_argb(&pixels));
            screen.set_image("loadingImage", &name, [0.0, 0.0, 1.0, 1.0]);
        }
        screen.set_text("loadingText", &level.file_name());
        screen.set_slider_value("loadingBar", self.loading_progress);
    }

    fn show_screen(&mut self, screen: &str) {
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
        if is_map {
            prepare_map_buttons(&mut self.doc);
            self.ensure_frontend();
            if let Some(frontend) = &self.frontend {
                let now = self.start.elapsed().as_secs_f32();
                frontend.set_arrows_visible(true);
                frontend.restart_highlight(now);
            }
        }
    }

    /// Действия `onStartScreen`: заполнить списки и значения из настроек.
    fn on_screen_start(&mut self, screen: &str) {
        match screen {
            SKIRMISH_LOBBY_SCREEN | SKIRMISH_MAP_SCREEN if self.lobby.is_some() => {
                self.refresh_lobby()
            }
            OPTIONS_SOUND => self.apply_settings_to_sound_screen(),
            OPTIONS_CONTROL => self.apply_settings_to_control_screen(),
            HISCORES_SCREEN => fill_hiscores(&mut self.doc, &self.dk2_root, &self.assets.texts),
            MOVIES_SCREEN => fill_movies(&mut self.doc, &self.progress, &self.assets.texts),
            CREDITS_SCREEN => {
                self.credits_scroll = 0.0;
                self.credits_last = Instant::now();
                fill_credits(&mut self.doc, &self.assets.texts);
            }
            // `unlockMPDMaps`: уровень открыт, если предыдущий MPD пройден.
            "myPetDungeon" => unlock_mpd_maps(&mut self.doc, &self.progress),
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
        if !self.can_write_profile() {
            return;
        }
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
        if let Some(audio) = &self.audio {
            audio.set_volumes(self.settings.volumes());
        }
        self.save_settings();
        log::warn!("меню: настройки звука сохранены");
        self.show_screen(OPTIONS_MAIN);
    }

    /// OK экрана управления: сохранить скорости/чувствительность мыши.
    fn commit_control_settings(&mut self) {
        if !self.can_write_profile() {
            return;
        }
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
        if self.game.is_some() || !self.profile_current {
            return;
        }
        self.settings.save(&mut self.progress);
        if let Err(error) = self.progress.save() {
            log::error!("меню: сохранить настройки: {error}");
        }
    }

    /// `playMovie`: ролик из списка (или `trailer` из extras).
    fn play_movie(&mut self, movie: &str) {
        let (def, return_screen, start) = menu_movie_entry(movie);
        self.start_cutscene(def, false, start);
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
        if !self.can_write_profile() {
            return;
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
        if let Some(map) = lobby.maps().first().cloned() {
            lobby.set_map(map);
        }
        self.lobby = Some(lobby);
        self.lobby_selection = 0;
        self.map_selection = 0;
        self.show_screen(SKIRMISH_LOBBY_SCREEN);
    }

    /// Перезаполнить экраны лобби из состояния (`showSkirmishLobbyScreen`
    /// и `populateMapSelection`).
    fn refresh_lobby(&mut self) {
        let Some(lobby) = self.lobby.clone() else {
            return;
        };
        fill_lobby_screen(&mut self.doc, &lobby, &self.assets.texts, self.lobby_selection);
        fill_map_select_screen(&mut self.doc, &lobby, &self.assets.texts, self.map_selection);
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

    /// Запуск уровня из лобби: карта каталога становится `CampaignLevel`
    /// вида `Level` (брифинг и загрузка те же, что у кампании).
    fn start_lobby_level(&mut self, map: MapEntry) {
        log::warn!("меню: лобби стартует {}", map.name);
        self.lobby = None;
        // Карта лобби не уровня кампании: `CampaignLevel` без номера
        // разрешается в тот же `Data/editor/maps/<file>.kwd`, что выбрало лобби.
        self.select_campaign(CampaignLevel::with_variation(
            LevelType::Level,
            0,
            map.file,
        ));
    }

    /// Выбрать уровень и показать его брифинг (`showBriefing`), не запуская
    /// игру. Запуск — по кнопке `startLevel(campaign)`.
    fn select_level(&mut self, number: u8) {
        let level = choose_level(&self.dk2_root, number);
        self.select_campaign(level);
    }

    /// Показать брифинг выбранного уровня (клик по карте или fallback).
    fn select_campaign(&mut self, level: CampaignLevel) {
        log::warn!("меню: выбран {} — брифинг", level.file_name());
        fill_briefing(
            &mut self.doc,
            &self.assets,
            &self.textures,
            &self.dk2_root,
            &level,
        );
        self.pending = Some(level);
        // Новая «карточка менеджера» в Java: выбор существ по типам с нуля.
        self.hud_creature_selection.clear();
        self.show_screen(BRIEFING_SCREEN);
    }

    /// `startLevel(campaign)`: запустить `pending` в дочернем процессе.
    fn begin_pending_level(&mut self) {
        if self.game.is_some() {
            return;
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
        if self.game.is_some() {
            return;
        }
        let profile = match LevelProfile::for_launch(self.progress.path(), &level) {
            Ok(profile) => profile,
            Err(error) => {
                log::error!("меню: профиль дочерней игры: {error}");
                self.show_screen("start");
                return;
            }
        };
        let path = level.resolve_path(&self.dk2_root);
        if !path.is_file() {
            log::error!("меню: {}: файл уровня не найден", path.display());
            self.show_screen("start");
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                log::error!("меню: текущий exe: {error}");
                self.show_screen("start");
                return;
            }
        };
        let result_path = result_file_path();
        let _ = std::fs::remove_file(&result_path);
        let progress_path = level_progress_file_path();
        let _ = std::fs::remove_file(&progress_path);
        // Как Java PlayerState.endGame: попытка засчитывается только при
        // победе (см. finish_game), а не при запуске уровня.
        log::warn!("меню: игра {} ({})", level.file_name(), path.display());
        let mut child = std::process::Command::new(&exe);
        profile.configure(&mut child);
        match child.arg("--dk2")
            .arg(&self.dk2_root)
            .arg("render")
            .arg(&path)
            .env("OPENKEEPER_RESULT_FILE", &result_path)
            .env("OPENKEEPER_PROGRESS_FILE", &progress_path)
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
                    level,
                    result_path,
                    progress_path,
                    poll_error_logged: false,
                });
            }
            Err(error) => {
                log::error!("меню: {} не запущен: {error}", level.file_name());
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

    /// Опрос дочерней игры; вызывается из `about_to_wait` каждый тик.
    fn poll_game(&mut self) {
        match campaign_session::take_exited(&mut self.game) {
            Ok(Some(game)) => self.finish_game(game),
            Ok(None) => {}
            Err(error) => {
                // A failed poll proves nothing. Keep the process handle and
                // the child's profile ownership until a later proof of exit.
                if let Some(game) = &mut self.game {
                    if !game.poll_error_logged {
                        log::warn!("меню: опрос игры: {error}");
                        game.poll_error_logged = true;
                    }
                }
            }
        }
    }

    fn apply_profile_settings(&mut self, settings: MenuSettings) {
        self.settings = settings;
        if let Some(audio) = &self.audio {
            audio.set_volumes(self.settings.volumes());
        }
    }

    fn reload_campaign_profile(&mut self) -> bool {
        debug_assert!(self.game.is_none());
        self.profile_current = match read_menu_profile(self.progress.path()) {
            Ok((progress, settings)) => {
                self.progress = progress;
                self.apply_profile_settings(settings);
                true
            }
            Err(error) => {
                log::error!("меню: перечитать профиль: {error}");
                false
            }
        };
        self.profile_current
    }

    fn can_write_profile(&mut self) -> bool {
        self.game.is_none() && (self.profile_current || self.reload_campaign_profile())
    }

    /// Игра завершилась: показать окно меню и экран итога.
    fn finish_game(&mut self, game: PendingGame) {
        self.reload_campaign_profile();
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.focus_window();
            window.request_redraw();
        }
        let outcome = read_level_outcome(&game.result_path);
        let _ = std::fs::remove_file(&game.result_path);
        let _ = std::fs::remove_file(&game.progress_path);
        match outcome {
            LevelOutcome::Won => {
                self.debrief_level = Some(game.level.clone());
                // Java PlayerState.endGame (только победа): увеличить
                // попытки, отметить COMPLETED, LEVEL_NUMBER = level + 1 и
                // сохранить настройки. Поражение прогресс не меняет.
                match save_victory_progress(&mut self.progress, &game.level) {
                    Ok(attempts) => {
                        self.profile_current = true;
                        self.apply_profile_settings(MenuSettings::load(&self.progress));
                        log::warn!(
                            "меню: {} пройден (попытка {attempts}), LevelNumber={}",
                            game.level.file_name(),
                            self.progress.level_number(),
                        );
                    }
                    Err(error) => log::error!(
                        "меню: сохранить прохождение {}: {error}",
                        game.level.file_name()
                    ),
                }
                // Порт `pendingCutsceneLevel`: катсцена победы только у
                // кампанейного уровня типа Level, затем дебрифинг.
                let level_cutscene = if game.level.kind == LevelType::Level {
                    cutscene::cutscene(game.level.level).cloned()
                } else {
                    None
                };
                match level_cutscene {
                    Some(def) => self.start_cutscene(def, true, SpeechlessMovieStart::PreRoll),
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
                self.start_ambient();
                self.show_screen("start");
            }
        }
    }

    /// Дебрифинг с итогом (`fillDebriefingScreen`) или `start`, если его нет.
    fn show_debriefing(&mut self, won: bool) {
        if fill_debriefing(&mut self.doc, &self.assets.texts, won) {
            // Заголовок (`GameLevel.getTitle`), картинки целей и речь
            // ментора — как в Java для сыгранного уровня.
            if let Some(level) = self.debrief_level.clone() {
                // Попытки на уровне (единственная строка статистики, которая
                // есть в прогрессе); остальные счётчики Java тоже оставляет
                // заглушками "?" — их данные приходят от игрового сервера.
                if let Some(screen) = self.doc.screen_mut("debriefing") {
                    screen.set_text("attemptsAtLevel", &self.progress.level_attempts(&level).to_string());
                }
                let base = briefing_base_name(&level, &self.dk2_root);
                if let Some(bundle) = load_briefing_bundle(&self.assets, &level, &base) {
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
                if let Some(texture) = briefing_image(&self.assets, &self.textures, &base, 0) {
                    if let Some(screen) = self.doc.screen_mut("debriefing") {
                        show_briefing_image(screen, "dMainObjectiveImage", &texture);
                    }
                }
                if level.kind == LevelType::Level {
                    if let Some(texture) = briefing_image(&self.assets, &self.textures, &base, 1) {
                        if let Some(screen) = self.doc.screen_mut("debriefing") {
                            show_briefing_image(screen, "dSubObjectiveImage", &texture);
                        }
                    }
                }
                // `playLevelSpeech(level, won ? 1 : 2)` (`SPEECH_MENTOR`).
                if let Some(event) = cutscene::mentor_level_event_id(level.level, if won { 1 } else { 2 }) {
                    if let Some(audio) = &self.audio {
                        audio.play_speech(u32::from(event));
                    }
                }
            }
            self.show_screen("debriefing");
        } else {
            self.show_screen("start");
        }
    }

    /// Остановить дочернюю игру (при выходе из меню) и убрать её результат.
    fn stop_game(&mut self) -> bool {
        match campaign_session::stop_and_take(&mut self.game) {
            Ok(Some(game)) => {
                let _ = std::fs::remove_file(&game.result_path);
                let _ = std::fs::remove_file(&game.progress_path);
                self.reload_campaign_profile();
                if let Some(window) = &self.window {
                    window.set_visible(true);
                }
                true
            }
            Ok(None) => true,
            Err(error) => {
                log::warn!("меню: выход из дочерней игры не подтверждён: {error}");
                false
            }
        }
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

        // Катсцена: чёрный фон (letterbox) и кадр ролика по центру с
        // сохранением пропорций. Название ролика рисует экран `cutscene`.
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
                let (fw, fh) = (fw.max(1) as f32, fh.max(1) as f32);
                let scale = (width / fw).min(height / fh);
                let (dw, dh) = (fw * scale, fh * scale);
                commands.push(DrawCommand {
                    rect: [
                        (width - dw) * 0.5,
                        (height - dh) * 0.5,
                        dw,
                        dh,
                    ],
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
        let frontend_scene = if self.screen == SELECT_SCREEN {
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
    }
}

#[cfg(windows)]
impl MenuStartup for MenuApp {
    type Window = Window;

    fn init_renderer(&mut self, window: &Window) -> Result<(), String> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let size = window.inner_size();
        let handle = window
            .window_handle()
            .map_err(|error| format!("нет дескриптора окна: {error}"))?;
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return Err("платформа окна не Win32".into());
        };
        let hwnd = windows::Win32::Foundation::HWND(raw.hwnd.get() as *mut core::ffi::c_void);
        let mut renderer = d3d9::Renderer::new(hwnd, size.width.max(1), size.height.max(1))
            .map_err(|error| format!("D3D9 init ({}x{}): {error}", size.width, size.height))?;
        renderer.set_hud_enabled(false);
        log::warn!("D3D9 адаптер: {}", d3d9::adapter_info());
        self.renderer = Some(renderer);
        Ok(())
    }

    fn activate_window(&mut self, window: Window) {
        let use_cursors = self.settings.use_cursors;
        window.set_cursor_visible(!use_cursors);
        if use_cursors {
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::ShowCursor;
                while ShowCursor(false) >= 0 {}
            }
        }
        let size = window.inner_size();
        self.cursor = Some(PhysicalPosition::new(
            size.width as f64 / 2.0,
            size.height as f64 / 2.0,
        ));
        window.request_redraw();
        self.window = Some(window);
    }

    fn start_media(&mut self) {
        // Звук меню не критичен: без движка окно и ввод работают как раньше.
        match AudioEngine::new(&self.dk2_root) {
            Ok(audio) => {
                audio.set_volumes(self.settings.volumes());
                self.audio = Some(audio);
            }
            Err(error) => log::warn!("меню: звук недоступен: {error}"),
        }
        self.start_ambient();
        self.start_intro();
    }
}

#[cfg(windows)]
impl ApplicationHandler for MenuApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() || self.startup_result.is_err() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("OpenKeeper-rs — меню")
            .with_inner_size(winit::dpi::LogicalSize::new(1024.0, 768.0));
        let window = event_loop
            .create_window(attrs)
            .map_err(|error| format!("create_window: {error}"));
        self.startup_result = self.resume_menu(window, || event_loop.exit());
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.startup_result.is_err() {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                // Если игра ещё идёт — сначала убить дочерний процесс.
                if self.stop_game() {
                    event_loop.exit();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if self.game.is_some() {
                    return;
                }
                // Катсцену пропускают Esc/Space/Enter (до обработки экранов).
                if event.state == ElementState::Pressed
                    && self.cutscene.is_some()
                    && matches!(
                        event.physical_key,
                        PhysicalKey::Code(
                            KeyCode::Escape | KeyCode::Space | KeyCode::Enter
                        )
                    )
                {
                    self.skip_cutscene();
                    return;
                }
                if event.state == ElementState::Pressed
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
                {
                    // Esc/back как в Java: подэкран — к родителю, start — выход.
                    match escape_target(&self.screen) {
                        Some(target) => self.show_screen(target),
                        None if self.screen == "briefing" => {
                            // Esc на брифинге = Cancel (`cancelLevelSelect`).
                            if self.pending.is_some() {
                                self.pending = None;
                                self.ensure_frontend();
                                if self.frontend.is_some() {
                                    self.apply_camera_sweep("EnginePath251", false);
                                    self.show_screen(SELECT_SCREEN);
                                } else {
                                    self.show_screen("singlePlayer");
                                }
                            } else {
                                self.show_screen("singlePlayer");
                            }
                        }
                        None => event_loop.exit(),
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
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } => {
                // ЛКМ по катсцене — пропуск, а не клик по UI.
                if self.cutscene.is_some() {
                    self.skip_cutscene();
                } else {
                    self.click(event_loop);
                }
            }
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

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.startup_result.is_err() {
            return;
        }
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
        event_loop.set_control_flow(ControlFlow::Wait);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Best effort on forced event-loop exit; never write while the child is unconfirmed.
        let _ = self.stop_game();
        self.shutdown_audio();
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
) {
    let Some(screen) = doc.screen_mut(BRIEFING_SCREEN) else {
        log::warn!("меню: в MainMenu.xml нет экрана briefing");
        return;
    };

    prepare_briefing_buttons(screen);
    // Картинки по умолчанию не рисуются (у узлов нет `filename`).
    hide_briefing_image(screen, "mainObjectiveImage");
    hide_briefing_image(screen, "subObjectiveImage");

    let base = briefing_base_name(level, dk2_root);
    let Some(bundle) = load_briefing_bundle(assets, level, &base)
        .filter(|bundle| !bundle.is_empty())
    else {
        hide_briefing_panel(screen, "mainObjectivePanel");
        hide_briefing_panel(screen, "subObjectivePanel");
        screen.set_text("levelTitle", NO_BRIEFING);
        return;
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
    screen.set_text("mainObjective", &text(2));

    let sub1 = text(3);
    let sub2 = text(4);
    let sub3 = text(5);
    let has_subs = !(sub1.is_empty() && sub2.is_empty() && sub3.is_empty());
    screen.set_text("subObjective1", &sub1);
    screen.set_text("subObjective2", &sub2);
    screen.set_text("subObjective3", &sub3);

    if let Some(texture) = briefing_image(assets, textures, &base, 0) {
        show_briefing_image(screen, "mainObjectiveImage", &texture);
    }
    if has_subs {
        if let Some(texture) = briefing_image(assets, textures, &base, 1) {
            show_briefing_image(screen, "subObjectiveImage", &texture);
        }
    } else {
        hide_briefing_panel(screen, "subObjectivePanel");
    }
}

/// База бандла брифинга: `GameLevel.getResourceBundle` берёт
/// `TextTable.getLevelBriefingDictFile` (Level6a -> LEVEL6A_BRIEFING, секрет 1
/// -> LEVELS1_BRIEFING), а без text table — `getName() + "_BRIEFING"`.
fn briefing_base_name(level: &CampaignLevel, dk2_root: &Path) -> String {
    match KwdFile::load(level.resolve_path(dk2_root)) {
        Ok(kwd) => {
            if let Some(dict) = kwd
                .level
                .as_ref()
                .and_then(|info| info.text_table())
                .and_then(|table| table.level_dict_file())
            {
                return dict.to_string();
            }
            match kwd.level {
                Some(info) if !info.name.is_empty() => info.name,
                _ => level.file_name(),
            }
        }
        Err(error) => {
            log::debug!("меню: KWD {}: {error}", level.file_name());
            level.file_name()
        }
    }
}

/// Прочитать бандл `LEVEL<n>_BRIEFING`; порядок кандидатов как в Java.
fn load_briefing_bundle(
    assets: &MenuAssets,
    level: &CampaignLevel,
    base: &str,
) -> Option<HashMap<u32, String>> {
    let mut candidates = vec![format!("{base}_BRIEFING")];
    let prefix = match level.kind {
        LevelType::Level => "LEVEL",
        LevelType::Secret => "LEVELS",
        LevelType::MPD => "LEVELMPD",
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
            Ok(bundle) => return Some(bundle),
            // Нет файла (обычный случай) или битый бандл — пробуем дальше.
            Err(error) => log::debug!("меню: бандл {name}: {error}"),
        }
    }
    log::warn!("меню: брифинг для {} не найден", level.file_name());
    None
}

/// Пиксели `Textures/Obj_Shots/<base>-<index>.png` в кеш текстур.
fn briefing_image(
    assets: &MenuAssets,
    textures: &TextureCache,
    base: &str,
    index: u8,
) -> Option<String> {
    let name = format!("{OBJECTIVE_IMAGE_URL}/{base}-{index}.png");
    let (width, height, pixels) = assets.frontend_image(&name)?;
    textures.put(&name, width, height, logo_argb(&pixels));
    Some(name)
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

/// Скрыть панель: у `ok_ui` нет `hide`, поэтому убираем её содержимое.
fn hide_briefing_panel(screen: &mut Screen, id: &str) {
    if let Some(node) = find_node_mut(&mut screen.root, id) {
        node.children.clear();
    }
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
    prepare_keyboard_table(doc);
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

/// Заполнить `keyboardSetup` таблицей по умолчанию (только чтение).
fn prepare_keyboard_table(doc: &mut UiDocument) {
    let Some(screen) = doc.screen_mut(OPTIONS_CONTROL) else {
        return;
    };
    let Some(table) = find_control_mut(&mut screen.root, "keyboardSetup") else {
        return;
    };
    table
        .attrs
        .insert("childLayout".to_string(), "vertical".to_string());
    table.attrs.insert("height".to_string(), "*".to_string());
    table.children = vec![
        list_row(&[("Action", "55%", "left"), ("Keys", "45%", "left")]),
        list_row(&[("Camera up", "55%", "left"), ("W", "45%", "left")]),
        list_row(&[("Camera down", "55%", "left"), ("S", "45%", "left")]),
        list_row(&[("Camera left", "55%", "left"), ("A", "45%", "left")]),
        list_row(&[("Camera right", "55%", "left"), ("D", "45%", "left")]),
        list_row(&[("Pause / Options", "55%", "left"), ("Esc", "45%", "left")]),
    ];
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

/// `generateHiscoreList`: первые 10 записей из `HiScores.dat`.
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

    let path = dk2_root.join(HISCORES_FILE);
    let mut entries = match HiScoresFile::open(&path) {
        Ok(file) => file.entries,
        Err(error) => {
            log::warn!("меню: {}: {error}", path.display());
            Vec::new()
        }
    };
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.score));
    entries.truncate(10);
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
fn fill_movies(doc: &mut UiDocument, progress: &CampaignProgress, texts: &HashMap<u32, String>) {
    let Some(screen) = doc.screen_mut(MOVIES_SCREEN) else {
        return;
    };
    let Some(list) = find_node_mut(&mut screen.root, "movieList") else {
        return;
    };
    list.children.clear();
    for def in cutscene::cutscenes() {
        let viewable = cutscene_viewable(def, progress);
        let name = crate::menu_assets::substitute(&def.movie, texts);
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
            let mut row = list_row(&[(player.display_name().as_str(), "34%", "left")]);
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
    if let Some(map) = &lobby.map {
        screen.set_text("mapNameTitle", &map.name);
        screen.set_text(
            "playerCount",
            &format!(": {}", map.player_count.unwrap_or(1)),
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
    let maps: Vec<MapEntry> = lobby.maps().to_vec();
    if let Some(table) = find_node_mut(&mut screen.root, "mapsTable") {
        table.children.clear();
        for (index, map) in maps.iter().enumerate() {
            let players = map.player_count.unwrap_or(1).to_string();
            let size = format!("{} x {}", map.width, map.height);
            let mut row = list_row(&[
                (map.name.as_str(), "50%", "left"),
                (players.as_str(), "25%", "right"),
                (size.as_str(), "25%", "right"),
            ]);
            let mut attrs = row.attrs.clone();
            attrs.insert("click".to_string(), format!("lobbySelectMap({index})"));
            if index == selected {
                attrs.insert("backgroundColor".to_string(), "#40ffffff".to_string());
            }
            row.attrs = attrs;
            table.children.push(row);
        }
    }
    if let Some(map) = maps.get(selected) {
        screen.set_text("mapNameTitle", &map.name);
        screen.set_text(
            "playerCount",
            &format!(": {}", map.player_count.unwrap_or(1)),
        );
        screen.set_text("mapSize", &format!("{} x {}", map.width, map.height));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct StartupProbe {
        events: Vec<&'static str>,
        renderer_error: Option<String>,
    }

    impl MenuStartup for StartupProbe {
        type Window = ();

        fn init_renderer(&mut self, _: &()) -> Result<(), String> {
            self.events.push("renderer");
            self.renderer_error.take().map_or(Ok(()), Err)
        }

        fn activate_window(&mut self, _: ()) {
            self.events.push("cursor");
        }

        fn start_media(&mut self) {
            self.events.push("media");
        }
    }

    #[test]
    fn startup_renderer_failure_exits_before_cursor_or_media() {
        let error = "D3D9 init: CreateDevice SW VP: 0x8876086A";
        let mut app = StartupProbe {
            renderer_error: Some(error.into()),
            ..Default::default()
        };
        let mut exited = false;
        let result = app.resume_menu(Ok(()), || exited = true);
        assert_eq!(app.events, ["renderer"]);
        assert!(exited);
        assert_eq!(result.unwrap_err(), error);
    }

    #[test]
    fn startup_window_failure_skips_renderer() {
        let mut app = StartupProbe::default();
        let mut exited = false;
        let result = app.resume_menu(Err("create_window".into()), || exited = true);
        assert!(app.events.is_empty());
        assert!(exited);
        assert_eq!(result.unwrap_err(), "create_window");
    }

    #[test]
    fn startup_renderer_precedes_cursor_and_media() {
        let mut app = StartupProbe::default();
        app.resume_menu(Ok(()), || panic!("unexpected exit")).unwrap();
        assert_eq!(app.events, ["renderer", "cursor", "media"]);
    }

    fn temp_properties(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "openkeeper-menu-{}-{tag}.properties",
            std::process::id()
        ))
    }

    /// Файл этапов загрузки: целое 0..=100, остальное игнорируется.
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
    fn menu_settings_round_trip_through_properties() {
        let path = temp_properties("round-trip");
        let mut progress = CampaignProgress::new(&path);
        let settings = MenuSettings {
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
        };
        settings.save(&mut progress);
        progress.save().expect("save properties");
        let loaded = CampaignProgress::load(&path).expect("load properties");
        assert_eq!(MenuSettings::load(&loaded), settings);
        let _ = std::fs::remove_file(&path);
    }

    mod victory_after_child {
        use super::*;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const PROFILE_ENV: &str = "OPENKEEPER_SYNTHETIC_VICTORY_PROFILE_ROOT";
        const FIXTURE_MARK: &str = "VictoryFixtureMarker";
        const PREFIX: &str = "openkeeper-victory-after-child-";

        struct ProfileFixture(PathBuf);

        impl ProfileFixture {
            fn new() -> Self {
                static NEXT: AtomicUsize = AtomicUsize::new(0);
                loop {
                    let n = NEXT.fetch_add(1, Ordering::Relaxed);
                    let root = std::env::temp_dir().join(format!("{PREFIX}{}-{n}", std::process::id()));
                    match std::fs::create_dir(&root) {
                        Ok(()) => return Self(root),
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(error) => panic!("cannot make a synthetic victory profile: {error}"),
                    }
                }
            }

            fn path(&self) -> PathBuf {
                self.0.join("openkeeper.properties")
            }
        }

        impl Drop for ProfileFixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        #[ignore = "spawned explicitly by the after-child test with a disposable profile"]
        fn pause_apply_test_child() {
            let Some(root) = std::env::var_os(PROFILE_ENV) else { return };
            let root = PathBuf::from(root).canonicalize().unwrap();
            assert_eq!(root.parent(), Some(std::env::temp_dir().canonicalize().unwrap().as_path()));
            assert!(root.file_name().unwrap().to_string_lossy().starts_with(PREFIX));
            let profile = root.join("openkeeper.properties").canonicalize().unwrap();
            assert_eq!(profile.parent(), Some(root.as_path()));
            let mut editor = CampaignProgress::load(&profile).unwrap();
            assert_eq!(editor.get(FIXTURE_MARK), Some("synthetic"));

            // An unrelated late key, absent from the menu's launch snapshot.
            editor.set("ExternalPreference(string)", "created-after-launch");
            editor.save().unwrap();

            let mut settings = MenuSettings::load(&CampaignProgress::load(&profile).unwrap());
            let mut page = crate::pause_menu::PauseMenu::sound(&settings);
            let row = page.slider_rows.iter_mut().find(|row| row.id == "masterVolume").unwrap();
            row.value = 0.75;
            assert_eq!(CampaignProgress::load(&profile).unwrap().get(KEY_MASTER_VOLUME), Some("0.25"));

            // The persistence portion of Scene::apply_pause_sound_settings,
            // with real Pause Menu settings but no audio device or GUI.
            crate::pause_menu::apply_sound_page(&page, &mut settings);
            let mut latest = CampaignProgress::load(&profile).unwrap();
            settings.save(&mut latest);
            latest.save().unwrap();
            assert_eq!(CampaignProgress::load(&profile).unwrap().get(KEY_MASTER_VOLUME), Some("0.75"));
        }

        #[test]
        fn victory_after_wait_keeps_child_applied_sound_and_unrelated_keys() {
            let fixture = ProfileFixture::new();
            let path = fixture.path();
            std::fs::write(&path, concat!(
                "VictoryFixtureMarker=synthetic\n",
                "MasterVolume=0.25\n",
                "LEVEL_STATUS7=IN_PROGRESS\n",
                "LEVEL_ATTEMPTS7=2\n",
                "SECRET_LEVEL_STATUS1(string)=IN_PROGRESS\n",
                "UserFlag=keep\n",
            )).unwrap();
            let mut parent = CampaignProgress::load(&path).unwrap();
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "menu::tests::victory_after_child::pause_apply_test_child", "--ignored", "--nocapture"])
                .env(PROFILE_ENV, &fixture.0)
                .output()
                .unwrap();
            assert!(child.status.success(), "child test: {}\n{}", String::from_utf8_lossy(&child.stdout), String::from_utf8_lossy(&child.stderr));
            assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
            let mut expected = CampaignProgress::load(&path).unwrap();
            assert_eq!(expected.get(KEY_MASTER_VOLUME), Some("0.75"));
            assert_eq!(expected.get("ExternalPreference(string)"), Some("created-after-launch"));
            assert_eq!(parent.get(KEY_MASTER_VOLUME), Some("0.25"));
            assert_eq!(parent.get("ExternalPreference(string)"), None);

            let level = CampaignLevel::new(LevelType::Level, 7);
            assert_eq!(save_victory_progress(&mut parent, &level).unwrap(), 3);
            let saved = CampaignProgress::load(&path).unwrap();
            assert_eq!(saved.get(KEY_MASTER_VOLUME), Some("0.75"), "confirmed child Apply must survive victory");
            assert_eq!(saved.get("ExternalPreference(string)"), Some("created-after-launch"));
            assert_eq!(saved.get("UserFlag"), Some("keep"));
            assert_eq!(saved.get("SECRET_LEVEL_STATUS1(string)"), Some("IN_PROGRESS"));
            expected.set("LEVEL_STATUS7", "COMPLETED");
            expected.set("LEVEL_ATTEMPTS7", "3");
            expected.set("LevelNumber", "8");
            assert_eq!(saved.to_properties(), expected.to_properties());
            assert_eq!(parent.to_properties(), expected.to_properties());
            assert_eq!(MenuSettings::load(&parent).master_volume, 0.75);
        }

        #[test]
        fn victory_read_error_leaves_cached_progress_unchanged() {
            let fixture = ProfileFixture::new();
            let path = fixture.path();
            std::fs::write(&path, "MasterVolume=0.25\nLEVEL_ATTEMPTS7=2\n").unwrap();
            let mut parent = CampaignProgress::load(&path).unwrap();
            let before = parent.to_properties();
            // Existing but unreadable as a regular file even in privileged tests.
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
            let guarded = path.join("sentinel");
            std::fs::write(&guarded, "retain").unwrap();
            assert!(save_victory_progress(&mut parent, &CampaignLevel::new(LevelType::Level, 7)).is_err());
            assert_eq!(parent.to_properties(), before);
            assert_eq!(std::fs::read_to_string(guarded).unwrap(), "retain");
        }

        #[test]
        fn victory_with_missing_profile_creates_only_victory_fields() {
            let fixture = ProfileFixture::new();
            let path = fixture.path();
            let mut parent = CampaignProgress::new(&path);
            parent.set(KEY_MASTER_VOLUME, "0.25");
            assert!(!path.exists());
            assert_eq!(save_victory_progress(&mut parent, &CampaignLevel::new(LevelType::Level, 7)).unwrap(), 1);
            let persisted = "LEVEL_ATTEMPTS7=1\nLEVEL_STATUS7=COMPLETED\nLevelNumber=8\n";
            assert_eq!(std::fs::read_to_string(path).unwrap(), persisted);
            assert_eq!(parent.to_properties(), persisted);
        }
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
