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
use ok_assets::kwd::KwdFile;
use ok_audio::{AudioEngine, SoundHandle, Volumes};
use ok_ui::{DrawCommand, DrawKind, Screen, UiDocument, UiNode};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::campaign::{
    CampaignLevel, CampaignProgress, LevelStatus, LevelType, SecretLevelStatus, LAST_LEVEL,
};
use crate::cursor::{CursorKind, CursorManager};
use crate::cutscene::{self, CutsceneDef, CutscenePlayer, Phase};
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
/// Чёрный экран катсцены: название ролика, затем сам ролик.
const CUTSCENE_SCREEN: &str = "cutscene";
/// Экран 3D-карты кампании (выбор уровня).
const SELECT_SCREEN: &str = "selectCampaignLevel";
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

/// Запуск главного меню. Ошибки загрузки логируются, окно не открывается.
///
/// `EventLoop` и окно создаются ровно один раз: winit на Windows не даёт
/// пересоздать event loop в том же процессе. Выбранный уровень запускается
/// дочерним процессом из самого event loop (см. [`MenuApp::spawn_level`]),
/// а после его выхода меню просто показывает дебрифинг / `start`, не
/// закрывая и не пересоздавая окно.
pub fn run(dk2_root: PathBuf) {
    let assets = match MenuAssets::load(&dk2_root) {
        Ok(assets) => assets,
        Err(error) => {
            log::error!("меню: ассеты не загружены: {error}");
            eprintln!("Не удалось загрузить ассеты меню: {error}");
            return;
        }
    };
    let Some(mut app) = MenuApp::new(dk2_root, assets) else {
        return;
    };

    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            log::error!("меню: event loop: {error}");
            return;
        }
    };
    if let Err(error) = event_loop.run_app(&mut app) {
        log::error!("меню: run_app: {error}");
    }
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
    /// Уровень, чей брифинг сейчас показан (стартует по `startLevel(campaign)`).
    pending: Option<CampaignLevel>,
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
}

/// Дочерний процесс уровня: итог читается после его выхода.
struct PendingGame {
    child: std::process::Child,
    level: CampaignLevel,
    result_path: PathBuf,
}

impl MenuApp {
    /// Собрать меню: разметка, ассеты и прогресс. `None` — ошибка разметки.
    fn new(dk2_root: PathBuf, assets: MenuAssets) -> Option<MenuApp> {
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
        enable_load_game(&mut doc);
        apply_texts(&mut doc, &assets.texts);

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
        let audio = match AudioEngine::new(&dk2_root) {
            Ok(audio) => {
                // Громкости по умолчанию — те же, что в настройках игры.
                audio.set_volumes(Volumes::default());
                Some(audio)
            }
            Err(error) => {
                log::warn!("меню: звук недоступен: {error}");
                None
            }
        };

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
            dk2_root,
            assets,
            progress: load_progress(),
            pending: None,
            game: None,
            audio,
            ambient: Vec::new(),
            cutscene: None,
            cutscene_last: Instant::now(),
            cutscene_to_debriefing: false,
            cutscene_frame: None,
            cutscene_frame_size: None,
            cutscene_queue: Vec::new(),
        })
    }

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
        let mut player = CutscenePlayer::open(&self.dk2_root, def.clone(), self.audio.as_ref());
        // Без речи Java запускает ролик сразу, без паузы на чтение названия.
        if def.speech_id.is_none() {
            player.update(cutscene::READING_DELAY_SECONDS);
        }
        let movie_name = crate::menu_assets::substitute(&def.movie, &self.assets.texts);
        if let Some(screen) = self.doc.screen_mut(CUTSCENE_SCREEN) {
            screen.set_text("cutsceneMovieName", &movie_name);
        }
        self.stop_ambient();
        self.cutscene_frame = None;
        self.cutscene_frame_size = None;
        self.cutscene_to_debriefing = to_debriefing;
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
                    Some(audio) if !handle.is_none() => audio.is_playing(handle),
                    _ => false,
                };
                if !playing {
                    player.finish_speech();
                }
            }
            player.update(dt);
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

    /// Загрузить 3D-фронтенд ровно один раз и настроить стартовую камеру.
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
        let limit = [
            frontend.world().width as f32,
            frontend.world().height as f32,
        ];
        let mut camera = match PlayerCamera::try_for_level(frontend.kwd(), limit) {
            Ok(camera) => camera,
            Err(error) => {
                log::warn!("меню: нет камеры GAME фронтенда ({error}) — default");
                PlayerCamera::new(CameraPreset::default(), limit)
            }
        };
        let start = frontend_start_tile(&frontend);
        camera.set_look_at(start);
        log::warn!("меню: 3D-карта загружена, стартовая камера {start:?}");
        self.camera = camera;
        self.frontend = Some(frontend);
    }

    /// Открыть выбор уровня: 3D-карта, либо прежний прямой брифинг.
    fn open_campaign_level(&mut self) {
        self.pending = None;
        self.ensure_frontend();
        if self.frontend.is_some() {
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
            "loadGame()" => {
                log::warn!("меню: loadGame not implemented");
                return;
            }
            "startLevel(campaign)" => {
                self.begin_pending_level();
                return;
            }
            "cancelLevelSelect()" => {
                // Отмена брифинга — возврат в главное меню.
                log::warn!("меню: брифинг закрыт — start");
                self.pending = None;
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
        // `doTransition(...,selectCampaignLevel,...)` из XML: 3D-карта.
        if action.starts_with("doTransition(") && action.contains(",selectCampaignLevel,") {
            self.open_campaign_level();
            return;
        }
        if action.starts_with("doTransition(") && action.contains(",singlePlayer,") {
            self.show_screen("singlePlayer");
            return;
        }
        log::warn!("меню: неизвестное действие {action} (игнорируется)");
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
        reset_campaign_progress(&mut self.progress);
        if let Err(error) = self.progress.save() {
            log::error!("меню: сохранить сброс кампании: {error}");
        }
        log::warn!("меню: прогресс сброшен — карта кампании");
        self.open_campaign_level();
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
        self.show_screen(BRIEFING_SCREEN);
    }

    /// `startLevel(campaign)`: запустить `pending` в дочернем процессе.
    fn begin_pending_level(&mut self) {
        let Some(level) = self.pending.take() else {
            log::warn!("меню: нет выбранного уровня для запуска");
            return;
        };
        log::warn!("меню: старт {}", level.file_name());
        self.spawn_level(level);
    }

    /// Запустить KWD-уровень дочерним процессом, не блокируя event loop.
    ///
    /// Почему отдельный процесс: winit на Windows не даёт создать второй
    /// `EventLoop` в том же процессе, а `scene::run` создаёт свой. Меню
    /// скрывается до выхода игры, итог сообщается через
    /// `OPENKEEPER_RESULT_FILE` (см. `scene.rs`).
    fn spawn_level(&mut self, level: CampaignLevel) {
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
        // Как Java PlayerState.endGame: попытка засчитывается только при
        // победе (см. finish_game), а не при запуске уровня.
        log::warn!("меню: игра {} ({})", level.file_name(), path.display());
        match std::process::Command::new(&exe)
            .arg("--dk2")
            .arg(&self.dk2_root)
            .arg("render")
            .arg(&path)
            .env("OPENKEEPER_RESULT_FILE", &result_path)
            .spawn()
        {
            Ok(child) => {
                if let Some(window) = &self.window {
                    window.set_visible(false);
                }
                // На время игры фон меню молчит (Java setEnabled(false)).
                self.stop_ambient();
                log::warn!("меню: игра запущена, pid {}", child.id());
                self.game = Some(PendingGame {
                    child,
                    level,
                    result_path,
                });
            }
            Err(error) => {
                log::error!("меню: {} не запущен: {error}", level.file_name());
                let _ = std::fs::remove_file(&result_path);
                self.show_screen("start");
            }
        }
    }

    /// Опрос дочерней игры; вызывается из `about_to_wait` каждый тик.
    fn poll_game(&mut self) {
        let poll = self.game.as_mut().map(|game| game.child.try_wait());
        match poll {
            None | Some(Ok(None)) => {}
            Some(Ok(Some(_status))) => {
                if let Some(game) = self.game.take() {
                    self.finish_game(game);
                }
            }
            Some(Err(error)) => {
                log::warn!("меню: опрос игры: {error}");
                if let Some(mut game) = self.game.take() {
                    let _ = game.child.kill();
                    let _ = game.child.wait();
                    let _ = std::fs::remove_file(&game.result_path);
                }
                self.show_screen("start");
                self.start_ambient();
            }
        }
    }

    /// Игра завершилась: показать окно меню и экран итога.
    fn finish_game(&mut self, mut game: PendingGame) {
        let _ = game.child.wait();
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.focus_window();
            window.request_redraw();
        }
        let outcome = read_level_outcome(&game.result_path);
        let _ = std::fs::remove_file(&game.result_path);
        match outcome {
            LevelOutcome::Won => {
                // Java PlayerState.endGame (только победа): увеличить
                // попытки, отметить COMPLETED, LEVEL_NUMBER = level + 1 и
                // сохранить настройки. Поражение прогресс не меняет.
                let next_level = game.level.level.saturating_add(1);
                let attempts = self.progress.increase_attempts(&game.level);
                self.progress.mark_completed(&game.level);
                self.progress.set_level_number(next_level);
                if let Err(error) = self.progress.save() {
                    log::error!(
                        "меню: сохранить прохождение {}: {error}",
                        game.level.file_name()
                    );
                } else {
                    log::warn!(
                        "меню: {} пройден (попытка {attempts}), LevelNumber={next_level}",
                        game.level.file_name()
                    );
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

    /// Дебрифинг с итогом (`fill_debriefing`) или `start`, если его нет.
    fn show_debriefing(&mut self, won: bool) {
        if fill_debriefing(&mut self.doc, &self.assets.texts, won) {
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
        let _ = game.child.wait();
        let _ = std::fs::remove_file(&game.result_path);
        if let Some(window) = &self.window {
            window.set_visible(true);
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
        let cursor_image = if in_cutscene {
            None
        } else {
            self.cursor.and_then(|position| {
                let image = self.cursors.load_with_fallback(CursorKind::Idle)?;
                Some(CursorDraw {
                    image,
                    screen: [position.x as f32, position.y as f32],
                    frame: image.frame_index(elapsed),
                })
            })
        };
        let cursor_position = if in_cutscene {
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
                // Старт меню: фон фронтенда включает `FrontEndSounds.start`.
                self.start_ambient();
                // Порт `playIntro`: ролики идут до появления экрана start.
                self.start_intro();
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
            WindowEvent::CloseRequested => {
                // Если игра ещё идёт — сначала убить дочерний процесс.
                self.stop_game();
                event_loop.exit();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                // Катсцену пропускают Esc/Space/Enter (до обработки экранов).
                if event.state == ElementState::Pressed && self.cutscene.is_some() {
                    if matches!(
                        event.physical_key,
                        PhysicalKey::Code(
                            KeyCode::Escape | KeyCode::Space | KeyCode::Enter
                        )
                    ) {
                        self.skip_cutscene();
                        return;
                    }
                }
                if event.state == ElementState::Pressed
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
                {
                    // Esc на singlePlayer возвращает в start, на попапе
                    // подтверждения — закрывает его; иначе выходит из игры.
                    match self.screen.as_str() {
                        "singlePlayer" => self.show_screen("start"),
                        "confirmNewCampaign" => self.show_screen("singlePlayer"),
                        "selectCampaignLevel" => self.show_screen("singlePlayer"),
                        "briefing" => {
                            self.pending = None;
                            self.show_screen("start");
                        }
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
        self.poll_game();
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
        event_loop.set_control_flow(ControlFlow::Wait);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Страховка для всех путей выхода: не оставлять игру-сироту.
        self.stop_game();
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

/// Имя уровня из KWD (`GameLevel.getName`), иначе имя файла карты.
fn briefing_base_name(level: &CampaignLevel, dk2_root: &Path) -> String {
    match KwdFile::load(level.resolve_path(dk2_root)) {
        Ok(kwd) => match kwd.level {
            Some(info) if !info.name.is_empty() => info.name,
            _ => level.file_name(),
        },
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

/// Найти узел `control` по атрибуту `name`.
fn find_control_mut<'a>(node: &'a mut UiNode, name: &str) -> Option<&'a mut UiNode> {
    if node.attrs.get("name").map(String::as_str) == Some(name) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find_control_mut(child, name))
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
