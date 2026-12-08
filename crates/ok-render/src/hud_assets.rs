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

use crate::hud::{HudTab, HudValues, TEX_PAY_DAY};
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
    for key in ["filename", "backgroundImage", "image", "active", "icon"] {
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
    /// Активная вкладка `CustomTabGroupControl` (`onTabChange`).
    pub active_tab: HudTab,
}

/// Действие HUD, которое вернул `Screen::hit` (строки `interact`/id из
/// `GameHUD.xml`). Пока чисто визуальное состояние, игровые панели — TODO.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudAction {
    Tab(HudTab),
    /// `menuButton`, `mapbf-02.png`; `pauseMenu()`.
    PauseMenu,
    /// `mapbf-00.png`; `playButtonSound(GUI_BUTTON_INFO)`.
    Query,
    /// `mapbf-01.png`; `select(sell,0)`.
    Sell,
    /// `mapbf-03.png`; `resizeMap()`.
    Zoom,
    /// `toggleButton`; `togglePanel()`.
    TogglePanel,
    /// `mt-objective`; `toggleObjective()`.
    Objective,
}

impl HudAction {
    /// Разбирает строку `Screen::hit` (`onClick` или id узла).
    pub fn from_hit(hit: &str) -> Option<Self> {
        let hit = hit.trim();
        for tab in HudTab::ALL {
            if hit == tab.id() {
                return Some(Self::Tab(tab));
            }
        }
        match hit {
            "pauseMenu()" => Some(Self::PauseMenu),
            "playButtonSound(GUI_BUTTON_INFO)" => Some(Self::Query),
            "select(sell,0)" => Some(Self::Sell),
            "resizeMap()" => Some(Self::Zoom),
            "togglePanel()" => Some(Self::TogglePanel),
            "toggleObjective()" => Some(Self::Objective),
            _ => None,
        }
    }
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
    /// `Image` с UV по проценту; монета `payDay` из XML рисуется поверх кольца.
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

        // Активная вкладка: как вложенный `#selector` в `buttonImage`, поверх
        // базовой `t-creatures`/`t-rooms`/... рисуется `selected-*`.
        if let Some(rect) = screen.rect(state.active_tab.id()) {
            commands.push(DrawCommand {
                rect,
                kind: DrawKind::Image {
                    texture: state.active_tab.active_image().to_string(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: 0xFFFF_FFFF,
                },
            });
        }

        // Кольцо дня выплаты: доля оставшегося времени (`timeLeft/period`)
        // по UV. Как в Java, кольцо лежит под монетой `payDay`, поэтому
        // вставляем его прямо перед командой монеты, а не поверх HUD.
        if let Some(clock) = values.pay_day_clock {
            let fraction = clock.time_left_fraction();
            if fraction > 0.0 {
                if let Some(rect) = screen.rect("payDay") {
                    let ring = DrawCommand {
                        rect,
                        kind: DrawKind::Image {
                            texture: TEX_PAYDAY_RING.to_string(),
                            uv: [0.0, 0.0, 1.0, fraction],
                            color: 0xFFFF_FFFF,
                        },
                    };
                    let coin = commands.iter().position(|command| {
                        matches!(
                            &command.kind,
                            DrawKind::Image { texture, .. } if texture == TEX_PAY_DAY
                        )
                    });
                    match coin {
                        Some(index) => commands.insert(index, ring),
                        None => commands.push(ring),
                    }
                }
            }
        }

        commands
    }

    /// Действие HUD под точкой экрана (после последней раскладки в
    /// [`HudAssets::commands`]); `None` — не HUD или fallback на старый HUD.
    pub fn hit(&self, x: f32, y: f32) -> Option<HudAction> {
        let screen = self.document.screen("hud")?;
        if let Some(hit) = screen.hit(x, y) {
            if let Some(action) = HudAction::from_hit(&hit) {
                return Some(action);
            }
        }
        // Вкладки могут перекрываться внутренними панелями (viewport/content),
        // у которых нет действия. Проверяем прямоугольники самих вкладок.
        for tab in HudTab::ALL {
            if let Some(rect) = screen.rect(tab.id()) {
                let contains = x >= rect[0]
                    && y >= rect[1]
                    && x <= rect[0] + rect[2]
                    && y <= rect[1] + rect[3];
                if contains {
                    return Some(HudAction::Tab(tab));
                }
            }
        }
        // Кнопки миникарты тоже могут перекрываться внутренними узлами.
        let contains = |id: &str| {
            screen.rect(id).is_some_and(|rect| {
                x >= rect[0]
                    && y >= rect[1]
                    && x <= rect[0] + rect[2]
                    && y <= rect[1] + rect[3]
            })
        };
        if contains("menuButton") {
            return Some(HudAction::PauseMenu);
        }
        if contains("zoomButton") {
            return Some(HudAction::Zoom);
        }
        if contains("toggleButton") {
            return Some(HudAction::TogglePanel);
        }
        // В XML клик `mapbf-01`/продажи висит на дочерней панели `sell_0`
        // без размеров (`height` 0), поэтому берём прямоугольник её
        // родителя `tab-sell-content`.
        let sell = screen.rect("tab-sell-content")?;
        let contains = x >= sell[0]
            && y >= sell[1]
            && x <= sell[0] + sell[2]
            && y <= sell[1] + sell[3];
        contains.then_some(HudAction::Sell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::PayDayClock;
    use ok_ui::UiDocument;

    fn assets() -> HudAssets {
        HudAssets {
            document: UiDocument::parse(GAME_HUD_XML).expect("GameHUD.xml"),
            fonts: Vec::new(),
        }
    }

    fn image_texture<'a>(commands: &'a [DrawCommand], texture: &str) -> bool {
        commands.iter().any(|command| {
            matches!(
                &command.kind,
                DrawKind::Image { texture: name, .. } if name == texture
            )
        })
    }

    /// Активная вкладка меняет текстуру (`selected-*`), а `hit` возвращает
    /// id вкладки при высоте кнопки 64 px.
    #[test]
    fn active_tab_icon_and_tab_hit() {
        let mut assets = assets();
        let state = HudUiState {
            active_tab: HudTab::Rooms,
            ..HudUiState::default()
        };
        let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &state);
        assert!(image_texture(&commands, HudTab::Rooms.button_image()));
        assert!(image_texture(&commands, HudTab::Rooms.active_image()));
        assert!(!image_texture(&commands, HudTab::Creatures.active_image()));

        let rect = assets
            .document
            .screen("hud")
            .expect("hud")
            .rect("tab-room")
            .expect("tab-room rect");
        assert_eq!(rect[3], 64.0);
        assert_eq!(
            assets.hit(rect[0] + 32.0, rect[1] + 32.0),
            Some(HudAction::Tab(HudTab::Rooms))
        );
    }

    /// Кольцо дня выплаты: UV по `timeLeft/period`, и оно лежит под монетой.
    #[test]
    fn payday_ring_fraction_is_below_coin() {
        let mut assets = assets();
        let values = HudValues {
            pay_day_clock: Some(PayDayClock {
                time_left: 1,
                period: 4,
                cost: 0,
            }),
            ..HudValues::default()
        };
        let commands = assets.commands(1280.0, 720.0, &values, &HudUiState::default());
        let ring = commands
            .iter()
            .position(|command| {
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == TEX_PAYDAY_RING)
            })
            .expect("ring");
        let coin = commands
            .iter()
            .position(|command| {
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == TEX_PAY_DAY)
            })
            .expect("coin");
        assert!(ring < coin, "ring {ring} must be under coin {coin}");
        match &commands[ring].kind {
            DrawKind::Image { uv, .. } => assert_eq!(*uv, [0.0, 0.0, 1.0, 0.25]),
            _ => unreachable!(),
        }
    }

    /// `mapbf-01..03` и кнопка паузы дают действия HUD; продажа берётся по
    /// прямоугольнику `tab-sell-content` (клик в XML — на дочерней панели).
    #[test]
    fn minimap_corner_hit_ids() {
        let mut assets = assets();
        let _ = assets.commands(1280.0, 720.0, &HudValues::default(), &HudUiState::default());
        let screen = assets.document.screen("hud").expect("hud");

        let menu = screen.rect("menuButton").expect("menu");
        assert_eq!(
            assets.hit(menu[0] + 32.0, menu[1] + 8.0),
            Some(HudAction::PauseMenu)
        );
        let zoom = screen.rect("zoomButton").expect("zoom");
        assert_eq!(
            assets.hit(zoom[0] + 32.0, zoom[1] + 8.0),
            Some(HudAction::Zoom)
        );
        let sell = screen.rect("tab-sell-content").expect("sell");
        assert_eq!(
            assets.hit(sell[0] + 32.0, sell[1] + 32.0),
            Some(HudAction::Sell)
        );
        // `mapbf-00` (`playButtonSound`) — действие запроса миникарты.
        assert_eq!(
            HudAction::from_hit("playButtonSound(GUI_BUTTON_INFO)"),
            Some(HudAction::Query)
        );
    }
}
