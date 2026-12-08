//! Оригинальный HUD из `GameHUD.xml` (Nifty-эталон OpenKeeper).
//!
//! Документ размечается тем же `ok-ui`, что и меню; шрифты — BF4-файлы
//! `Data/Text/Default/FONT_INGAME10/16/18/28.bf4`; картинки берутся из
//! `TextureCache` по именам `filename`/`backgroundImage` из XML. Команды
//! отрисовки раскладываются по физическому размеру окна и передаются в
//! `d3d9::Renderer::render_frame_with_ui`.
//!
//! Если `GameHUD.xml` не разбирается, нет шрифта или оригинальной текстуры,
//! [`HudAssets::load`] возвращает ошибку — `scene.rs` пишет warn и оставляет
//! старый геометрический HUD (`hud_vertices`).

use std::path::Path;

use ok_assets::bf4::Bf4File;
use ok_assets::font::FontAsset;
use ok_ui::{DrawCommand, DrawKind, UiDocument};

use crate::hud::HudValues;
use crate::tex_cache::TextureCache;

/// Встроенная разметка Java-эталона.
const GAME_HUD_XML: &str =
    include_str!("../../../vendor/OpenKeeper/assets/Interface/GameHUD.xml");
/// Шрифты HUD: (имя грани, кегль, файл BF4).
const INGAME_FONT_FILES: [(&str, u32, &str); 4] = [
    ("Ingame10", 10, "FONT_INGAME10.bf4"),
    ("Ingame16", 16, "FONT_INGAME16.bf4"),
    ("Ingame18", 18, "FONT_INGAME18.bf4"),
    ("Ingame28", 28, "FONT_INGAME28.bf4"),
];
/// Каталог установки DK2 со шрифтами.
const TEXT_DIR: &str = "Data/Text/Default";
/// Заливка здоровья сердца (`heartHint`), UV по проценту.
pub const TEX_HEART_HP: &str = "Textures/GUI/Windows/heart-hp.png";
/// Кольцо дня выплаты (`payDay`), UV по оставшейся доле.
pub const TEX_PAYDAY_RING: &str = "Textures/GUI/Windows/payday-Hp.png";
/// Текстуры, без которых оригинальный HUD не имеет смысла (fallback).
const REQUIRED_TEXTURES: [&str; 5] = [
    "Textures/GUI/Windows/Bar-00.png",
    "Textures/GUI/Windows/heart-bg.png",
    "Textures/GUI/Windows/heart-hp.png",
    "Textures/GUI/Windows/payday-BG.png",
    "Textures/GUI/Windows/Mana-Bg-00.png",
];

/// Собрать имена картинок из узлов экрана (атрибуты `filename`,
/// `backgroundImage`, `image`, `icon`) без повторов.
fn collect_image_names(node: &ok_ui::UiNode, out: &mut Vec<String>) {
    for key in ["filename", "backgroundImage", "image", "icon"] {
        if let Some(value) = node.attrs.get(key) {
            if value.starts_with("Textures/") && !out.iter().any(|name| name == value) {
                out.push(value.clone());
            }
        }
    }
    for child in &node.children {
        collect_image_names(child, out);
    }
}

/// Видимость подвижных частей HUD (порт правил `PlayerScreenController`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HudUiState {
    /// Порт `toggleObjective`: панель скрыта, пока её не открыли.
    pub objective_visible: bool,
    /// Порт `toggleStatistics`.
    pub statistics_visible: bool,
    /// Окно сообщений/подсказок уровня.
    pub message_box_visible: bool,
    /// Порт `onPaused`: затемнение и меню паузы.
    pub options_visible: bool,
    /// Порт `showBattleButton`: есть битвы существ игрока.
    pub battle_visible: bool,
    /// Порт `updateCallToArms`: наше знамя поднято.
    pub call_to_arms_visible: bool,
}

/// Загруженные ассеты оригинального HUD.
pub struct HudAssets {
    document: UiDocument,
    /// Шрифты в порядке `INGAME_FONT_FILES` (грани `Ingame10..28`).
    pub fonts: Vec<FontAsset>,
}

impl HudAssets {
    /// Разобрать `GameHUD.xml`, загрузить шрифты и проверить текстуры.
    ///
    /// `textures` — открытый `TextureCache` установки DK2. Любая ошибка
    /// (нет XML-экрана `hud`, BF4, обязательной текстуры) означает fallback
    /// на старый HUD.
    pub fn load(dk2_root: &Path, textures: Option<&TextureCache>) -> Result<Self, String> {
        let document =
            UiDocument::parse(GAME_HUD_XML).map_err(|error| format!("GameHUD.xml: {error}"))?;
        if document.screen("hud").is_none() {
            return Err("GameHUD.xml: нет экрана hud".to_string());
        }

        let textures = textures.ok_or("TextureCache недоступен")?;
        // Критичные текстуры декодируем сразу: без них HUD не нарисовать.
        for name in REQUIRED_TEXTURES {
            if textures.get(name).is_none() {
                return Err(format!("текстура HUD {name} не декодировалась"));
            }
        }
        // Остальные имена из XML проверяем и предупреждаем (ui_draw их
        // пропустит): так видно, каких ресурсов не хватает в установке.
        if let Some(screen) = document.screen("hud") {
            let mut names = Vec::new();
            collect_image_names(&screen.root, &mut names);
            for name in names.iter().filter(|name| !textures.has(name.as_str())) {
                log::warn!("HUD: в EngineTextures нет текстуры {name}");
            }
        }

        let mut fonts = Vec::with_capacity(INGAME_FONT_FILES.len());
        for (face, size, file) in INGAME_FONT_FILES {
            let path = dk2_root.join(TEXT_DIR).join(file);
            let data = std::fs::read(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let bf4 = Bf4File::parse(&data)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            // `file_name` задаёт `face` в .fnt (`Ingame18.png` -> `Ingame18`).
            fonts.push(FontAsset::build(&bf4, size, &format!("{face}.png")));
        }

        Ok(Self { document, fonts })
    }

    /// Собрать команды отрисовки экрана `hud` для физического viewport.
    ///
    /// Значения подставляются через `Screen::set_text`, видимость — через
    /// `Screen::set_visible` по правилам Java. Сердце и кольцо дня выплаты —
    /// `Image` с UV по проценту; монета `payDay` из XML остаётся под кольцом.
    pub fn commands(
        &mut self,
        width: f32,
        height: f32,
        values: &HudValues,
        state: &HudUiState,
    ) -> Vec<DrawCommand> {
        let Some(screen) = self.document.screen_mut("hud") else {
            return Vec::new();
        };

        screen.set_text("gold", &values.gold.to_string());
        screen.set_text("mana", &values.mana.to_string());
        screen.set_text("manaGet", &values.mana_gain.to_string());
        screen.set_text("manaLose", &values.mana_loose.to_string());

        screen.set_visible("objective", state.objective_visible);
        screen.set_visible("statistics", state.statistics_visible);
        screen.set_visible("messageBox", state.message_box_visible);
        screen.set_visible("optionsMenu", state.options_visible);
        screen.set_visible("battleButton", state.battle_visible);
        screen.set_visible("callToArms", state.call_to_arms_visible);

        // `heart-hp.png` рисуется фоном `heartHint`; UV-доля — здоровье 0..100.
        let health = values.heart_health_percent.clamp(0, 100) as f32 / 100.0;
        screen.set_image("heartHint", TEX_HEART_HP, [0.0, 0.0, 1.0, health]);

        let mut commands = screen.layout(width.max(1.0), height.max(1.0));

        // Кольцо дня выплаты: доля оставшегося времени по UV. Пока компонент
        // `PayDayClock` не перенесён в мир, `None` — кольцо не рисуется.
        if let Some(clock) = values.pay_day_clock {
            let fraction = clock.time_left_fraction();
            if fraction > 0.0 {
                if let Some(rect) = screen.rect("payDay") {
                    commands.push(DrawCommand {
                        rect,
                        kind: DrawKind::Image {
                            texture: TEX_PAYDAY_RING.to_string(),
                            uv: [0.0, 0.0, 1.0, fraction],
                            color: 0xFFFF_FFFF,
                        },
                    });
                }
            }
        }

        commands
    }
}
