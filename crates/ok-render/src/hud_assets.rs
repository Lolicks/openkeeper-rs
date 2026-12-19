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

use crate::hud::{
    HudTab, HudValues, TooltipTarget, MAP_BUTTON_SIZE, TEX_MAP, TEX_MAP_QUERY,
    TEX_MAP_QUERY_SELECTED, TEX_MENU, TEX_MENU_SELECTED, TEX_PAY_DAY, TEX_SELL, TEX_SELL_SELECTED,
    TEX_ZOOM, TEX_ZOOM_SELECTED,
};
use crate::minimap::LIVE_TEXTURE_NAME;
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

/// То же по сырому XML: `ok-ui` не переносит в модель узлов `<effect>`
/// (`onHover`/`onClick`/`onCustom`), а Nifty рисует их картинки поверх узла.
/// Без этого набора кнопки миникарты (`mapbf-*`) считались бы отсутствующими.
fn collect_raw_texture_names(node: &ok_ui::xml::XmlNode, out: &mut Vec<String>) {
    for value in node.attrs.values() {
        if value.starts_with("Textures/") && !out.iter().any(|name| name == value) {
            out.push(value.clone());
        }
    }
    for child in &node.children {
        collect_raw_texture_names(child, out);
    }
}

/// Видимость подвижных частей HUD (порт правил `PlayerScreenController`).
#[derive(Debug, Clone, Default)]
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
    /// Кнопка HUD под курсором (`onHover`): показываем `selected-*` кадр.
    pub hovered: Option<HudAction>,
    /// Выбранный режим (`onCustom customKey="select"`).
    pub selected: Option<HudAction>,
    /// Живой растр миникарты уже залит в `TextureCache`.
    pub minimap_live: bool,
    /// Миникарта не в fit-режиме — кнопка `mapbf-03` в selected-кадре.
    pub minimap_zoomed: bool,
    /// Иконки активной вкладки (`populateRoomTab`/`populateSpellTab`/...).
    pub active_items: Option<Vec<crate::hud::HudTabItem>>,
    /// Иконка вкладки под курсором (кадр `selected-*`).
    pub hovered_item: Option<i16>,
    /// Прокрутка вкладки в шагах иконки (`CustomScroll` `#content` X):
    /// стрелки `#back`/`#forward` двигают её на одну колонку.
    pub tab_scroll: i32,
    /// Открыта консоль читов (`ConsoleState`, F11).
    pub console_visible: bool,
    /// Режим карточек существ (`WorkerAmountControl.State`, кадр
    /// `t-cp-<state>.png` у `workerEqual`).
    pub worker_view: crate::hud::WorkerView,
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
    /// Иконка вкладки (`select(type, id)`): комната, заклинание, существо,
    /// дверь или ловушка.
    Item(HudTab, i16, crate::hud::HudItemKind),
    /// `#back`/`#forward` прокрутки вкладки (`CustomScroll.back/forward`).
    TabScrollBack,
    TabScrollForward,
    /// Знамя Call to Arms поднято: левый клик снимает его
    /// (`cancelCallToArms()`), правый зумит (`zoomToCallToArms()`).
    CallToArms,
    /// Клик по золоту верхней панели: взять золото в руку (`grabGold()`).
    GrabGold,
    /// Вкладка боя (`battleButton`, `fight`): ПКМ зумит к следующей битве.
    Battle,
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
    /// Имена картинок XML, реально присутствующие в `TextureCache`.
    available: std::collections::HashSet<String>,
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
        let mut available = std::collections::HashSet::new();
        let mut names = Vec::new();
        if let Some(screen) = document.screen("hud") {
            collect_image_names(&screen.root, &mut names);
        }
        if let Ok(raw) = ok_ui::xml::parse_xml(GAME_HUD_XML) {
            collect_raw_texture_names(&raw, &mut names);
        }
        for name in names {
            if textures.has(name.as_str()) {
                available.insert(name);
            } else {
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

        Ok(Self {
            document,
            fonts,
            available,
        })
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
        // Общая панель `tooltip`: текст подсказки под курсором, если есть.
        if let Some(text) = &values.tooltip_text {
            screen.set_text("tooltip", text);
        }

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

        // Кольцо дня выплаты: доля оставшегося времени (`timeLeft/period`),
        // как `ResearchEffectControl` с `ProgressIndicator.frag` — виден
        // только сектор, а не UV-обрезка кольца по прямоугольнику. Как в
        // Java, кольцо лежит под монетой `payDay`, поэтому вставляем его
        // прямо перед командой монеты.
        if let Some(clock) = values.pay_day_clock {
            let fraction = clock.time_left_fraction();
            if fraction > 0.0 {
                if let Some(rect) = screen.rect("payDay") {
                    let ring = progress_sector_commands(
                        rect,
                        fraction,
                        TEX_PAYDAY_RING,
                        0xFFFF_FFFF,
                    );
                    let coin = commands.iter().position(|command| {
                        matches!(
                            &command.kind,
                            DrawKind::Image { texture, .. } if texture == TEX_PAY_DAY
                        )
                    });
                    match coin {
                        Some(index) => {
                            commands.splice(index..index, ring);
                        }
                        None => commands.extend(ring),
                    }
                }
            }
        }

        // Живой растр миникарты: `MinimapPanelState` рисует его вместо
        // `map.png`-подложки, но под рамкой и кнопками. Вставляем перед
        // командой `map.png` (она — рамка карты).
        if state.minimap_live {
            if let Some(rect) = screen.rect("minimapImage") {
                let minimap = DrawCommand {
                    rect,
                    kind: DrawKind::Image {
                        texture: LIVE_TEXTURE_NAME.to_string(),
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: 0xFFFF_FFFF,
                    },
                };
                let frame = commands.iter().position(|command| {
                    matches!(
                        &command.kind,
                        DrawKind::Image { texture, .. } if texture == TEX_MAP
                    )
                });
                match frame {
                    Some(index) => commands.insert(index, minimap),
                    None => commands.push(minimap),
                }
            }
        }

        // Иконки вкладки (`createIcon`: комната, заклинание, существо,
        // дверь, ловушка) в сетке `CustomTabGroupControl`. Клик по иконке
        // в Java вызывает `select(type, id)`.
        if let Some(items) = state.active_items.as_ref() {
            let content_id = match state.active_tab {
                HudTab::Creatures => "tab-creature-content",
                HudTab::Rooms => "tab-room-content",
                HudTab::Spells => "tab-spell-content",
                HudTab::Workshop => "tab-workshop-content",
            };
            if let Some(area) = screen.rect(content_id) {
                draw_tab_items(
                    &mut commands,
                    area,
                    items,
                    &self.available,
                    state.hovered_item,
                    state.tab_scroll,
                );
                // `setSpellRecharge`: полупрозрачный белый «пирог» поверх
                // иконки заклинания, сжимается по мере перезарядки
                // (`ResearchEffectControl.setResearch`).
                if state.active_tab == HudTab::Spells {
                    draw_spell_recharge(
                        &mut commands,
                        area,
                        items,
                        &values.spell_recharge,
                        state.tab_scroll,
                    );
                }
            }
        }
        // `workerEqual` вкладки существ (`WorkerEqualControl`): значок
        // режима карточек `t-cp-<state>.png` поверх `#equal`, цифры карточек
        // под ним (текст `#tab-*` контрола `creature`, стиль `text`).
        if state.active_tab == HudTab::Creatures {
            if let Some(rect) = screen.rect("tab-workers-equal") {
                let texture = format!(
                    "Textures/GUI/Tabs/t-cp-{}.png",
                    state.worker_view.name()
                );
                if self.available.contains(&texture) {
                    commands.push(DrawCommand {
                        rect,
                        kind: DrawKind::Image {
                            texture,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            color: 0xFFFF_FFFF,
                        },
                    });
                }
            }
            if let Some(items) = state.active_items.as_ref() {
                if let Some(area) = screen.rect("tab-creature-content") {
                    draw_tab_item_texts(
                        &mut commands,
                        area,
                        items,
                        state.worker_view,
                        state.tab_scroll,
                    );
                }
            }
            // Панель бесов (`workerAmount`, в Java строится в рантайме
            // первым ребёнком `tab-creature-container`, перед стрелками
            // прокрутки): 32px полоса `t-cp-imp.png`, 32px панель режима
            // `t-creature_panel-<state>.png` и подписи total/idle/busy/fight.
            if let Some(container) = screen.rect("tab-creature-container") {
                let panel = worker_panel_rect(container);
                let height = panel[3];
                for (offset, texture) in [
                    (0.0, "Textures/GUI/Tabs/t-cp-imp.png".to_string()),
                    (
                        32.0,
                        format!(
                            "Textures/GUI/Tabs/t-creature_panel-{}.png",
                            state.worker_view as u32
                        ),
                    ),
                ] {
                    if self.available.contains(&texture) {
                        commands.push(DrawCommand {
                            rect: [panel[0] + offset, panel[1], 32.0, height],
                            kind: DrawKind::Image {
                                texture,
                                uv: [0.0, 0.0, 1.0, 1.0],
                                color: 0xFFFF_FFFF,
                            },
                        });
                    }
                }
                // Подписи `#workerTotal/#workerIdle/#workerBusy/#workerFight`
                // в 64px колонке `imp-bg`, сверху вниз по 25%. Картинка шире
                // своей 32px панели, поэтому центрируется и выступает на
                // 16px в обе стороны (`childLayout="center"`).
                let worker = values.creatures.workers.as_ref();
                let counts = [
                    worker.map_or(0, |worker| worker.total),
                    worker.map_or(0, |worker| worker.idle),
                    worker.map_or(0, |worker| worker.busy),
                    worker.map_or(0, |worker| worker.fight),
                ];
                for (line, count) in counts.into_iter().enumerate() {
                    commands.push(DrawCommand {
                        rect: worker_label_rect(panel, line),
                        kind: DrawKind::Text {
                            text: count.to_string(),
                            font: "Ingame18".to_string(),
                            size: 18,
                            color: 0xFFFF_FFFF,
                            halign: ok_ui::HAlign::Center,
                            valign: ok_ui::VAlign::Center,
                        },
                    });
                }
            }
        }

        // Стрелки прокрутки вкладки (`tabScroll` `#forward`/`#back`):
        // `PagingButtons` рисует их всегда, неактивные затемнены до 100/255.
        if let Some(rect) = screen.rect("tab-scroll") {
            let can_scroll = state.active_items.as_ref().is_some_and(|items| {
                screen
                    .rect(match state.active_tab {
                        HudTab::Creatures => "tab-creature-content",
                        HudTab::Rooms => "tab-room-content",
                        HudTab::Spells => "tab-spell-content",
                        HudTab::Workshop => "tab-workshop-content",
                    })
                    .is_some_and(|area| tab_max_scroll(area, items.len()) > 0)
            });
            let color = if can_scroll { 0xFFFF_FFFF } else { 0xFF64_6464 };
            let half = rect[3] / 2.0;
            for (index, texture) in [
                "Textures/GUI/Pages/page_forward.png",
                "Textures/GUI/Pages/page_back.png",
            ]
            .into_iter()
            .enumerate()
            {
                if !self.available.contains(texture) {
                    continue;
                }
                commands.push(DrawCommand {
                    rect: [rect[0], rect[1] + index as f32 * half, rect[2], half],
                    kind: DrawKind::Image {
                        texture: texture.to_string(),
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color,
                    },
                });
            }
        }

        // Кнопки по углам карты (`mapbf-*`): hit-действия остаются в
        // `HudAssets::hit`, это только визуальные кадры (`onHover`/`select`
        // в XML — `selected-*`). В Nifty базовый кадр не рисуется вовсе: в
        // XML он висит на `onHover`/`onClick`, поэтому по умолчанию кнопка
        // прозрачна, при наведении/выборе — выделенный кадр.
        let available = &self.available;
        let minimap_rect = screen.rect("minimapImage");
        let query_rect = minimap_rect.map(|rect| {
            [rect[0], rect[1], MAP_BUTTON_SIZE, MAP_BUTTON_SIZE]
        });
        let sell_rect = screen.rect("tab-sell-content");
        let menu_rect = screen.rect("menuButton");
        let zoom_rect = screen.rect("zoomButton");
        let push_button = |commands: &mut Vec<DrawCommand>,
                               rect: [f32; 4],
                               action: HudAction,
                               base: &str,
                               selected: &str,
                               force_selected: bool| {
            let is_selected =
                force_selected || state.hovered == Some(action) || state.selected == Some(action);
            // Базовый кадр в XML показывается только по клику; без наведения
            // и выбора кнопки нет (Nifty не рисует `onHover`-эффекты заранее).
            if !is_selected {
                return;
            }
            let texture = if available.contains(selected) {
                selected
            } else if available.contains(base) {
                base
            } else {
                return;
            };
            commands.push(DrawCommand {
                rect,
                kind: DrawKind::Image {
                    texture: texture.to_string(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: 0xFFFF_FFFF,
                },
            });
        };
        if let Some(rect) = query_rect {
            push_button(&mut commands, rect, HudAction::Query, TEX_MAP_QUERY, TEX_MAP_QUERY_SELECTED, false);
        }
        if let Some(rect) = sell_rect {
            push_button(&mut commands, rect, HudAction::Sell, TEX_SELL, TEX_SELL_SELECTED, false);
        }
        if let Some(rect) = menu_rect {
            push_button(&mut commands, rect, HudAction::PauseMenu, TEX_MENU, TEX_MENU_SELECTED, false);
        }
        if let Some(rect) = zoom_rect {
            push_button(&mut commands, rect, HudAction::Zoom, TEX_ZOOM, TEX_ZOOM_SELECTED, state.minimap_zoomed);
        }

        commands
    }

    /// Прямоугольник живого растра миникарты (`minimapImage`) после
    /// последней раскладки `commands`.
    pub fn minimap_rect(&self) -> Option<[f32; 4]> {
        self.document.screen("hud")?.rect("minimapImage")
    }

    /// Прямоугольник иконок вкладки (`tab-<tab>-content`) после раскладки.
    pub fn tab_content_rect(&self, tab: HudTab) -> Option<[f32; 4]> {
        let content_id = match tab {
            HudTab::Creatures => "tab-creature-content",
            HudTab::Rooms => "tab-room-content",
            HudTab::Spells => "tab-spell-content",
            HudTab::Workshop => "tab-workshop-content",
        };
        self.document.screen("hud")?.rect(content_id)
    }

    /// Команды полноэкранной карты (`FullscreenMapView` + `FullscreenMapOverlay`):
    /// фон, растр 128x128 на прямоугольнике карты, точки существ и иконка
    /// комнаты под курсором.
    pub fn fullscreen_map_commands(
        &self,
        layout: &ok_game::fullscreen_map::MapLayout,
        map_width: i32,
        map_height: i32,
        hover_tile: Option<(f32, f32)>,
        room_icon: Option<&str>,
        dots: &[(f32, f32, u32)],
    ) -> Vec<DrawCommand> {
        let mut commands = Vec::new();
        // Фон `MapBack.PNG`: в порте тёмная заливка всего экрана.
        let backdrop = layout.backdrop;
        commands.push(DrawCommand {
            rect: [backdrop.x, backdrop.y, backdrop.w, backdrop.h],
            kind: DrawKind::Solid { color: 0xFF10_1010 },
        });
        // Растр карты: камень по краям уже в нём (`rebuildFitMode` с rock).
        commands.push(DrawCommand {
            rect: [layout.map.x, layout.map.y, layout.map.w, layout.map.h],
            kind: DrawKind::Image {
                texture: crate::minimap::LIVE_TEXTURE_NAME.to_string(),
                uv: [0.0, 0.0, 1.0, 1.0],
                color: 0xFFFF_FFFF,
            },
        });
        // Точки существ (`updateDots`): крошечные квады цвета владельца.
        for &(x, y, argb) in dots {
            commands.push(DrawCommand {
                rect: [x - 1.5, y - 1.5, 3.0, 3.0],
                kind: DrawKind::Solid { color: argb },
            });
        }
        // Иконка комнаты под курсором в её центре (`updateRoomIcon`).
        if let (Some((tx, ty)), Some(texture)) = (hover_tile, room_icon) {
            let (sx, sy) =
                layout.tile_to_screen(tx.floor() + 0.5, ty.floor() + 0.5, map_width, map_height);
            let size = 32.0 * layout.scale();
            commands.push(DrawCommand {
                rect: [sx - size / 2.0, sy - size / 2.0, size, size],
                kind: DrawKind::Image {
                    texture: texture.to_string(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: 0xFFFF_FFFF,
                },
            });
        }
        commands
    }

    /// Действие HUD под точкой экрана (после последней раскладки в
    /// [`HudAssets::commands`]); `None` — не HUD или fallback на старый HUD.
    pub fn hit(&self, x: f32, y: f32) -> Option<HudAction> {
        self.hit_with_items(x, y, None, HudTab::Creatures, 0)
    }

    /// Ярлык карточки существа под точкой (`#tab-<режим>` в
    /// `MyControls.xml`): по нему клик фильтрует существ (`zoomTo(idle)` и
    /// т.п.). `None` для `total` и вне карточек.
    pub fn card_state_at(
        &self,
        x: f32,
        y: f32,
        items: &[crate::hud::HudTabItem],
        view: crate::hud::WorkerView,
        scroll: i32,
    ) -> Option<crate::hud::CreatureUiState> {
        let screen = self.document.screen("hud")?;
        let area = screen.rect("tab-creature-content")?;
        let (_, labels) = CARD_SECTIONS.iter().find(|(mode, _)| *mode == view)?;
        let index = tab_item_index_at(area, items.len(), scroll, x, y)?;
        let rows = tab_rows(area, items.len());
        let height = tab_row_height(area, items.len());
        let step = height + TAB_ICON_MARGIN;
        let column = index / rows;
        let row = index % rows;
        let icon_x = area[0] + column as f32 * step - scroll.max(0) as f32 * step;
        let icon_y = area[1] + row as f32 * height;
        let padding = 6.0;
        let inner = (height - padding * 2.0).max(0.0);
        let line_h = inner / labels.len() as f32;
        if x < icon_x + padding || x > icon_x + height - padding {
            return None;
        }
        let line = ((y - icon_y - padding) / line_h.max(1.0)).floor() as usize;
        labels
            .get(line)
            .and_then(|label| crate::hud::CreatureUiState::from_label(label))
    }

    /// Секция панели режима бесов под точкой (вкладка существ): режим
    /// карточек `workersAmount(<state>)` из `MyControls.xml` (четыре панели
    /// `#total/#jobs/#combat/#moods` в `#t-creature_panel`).
    pub fn worker_view_at(&self, x: f32, y: f32) -> Option<crate::hud::WorkerView> {
        let screen = self.document.screen("hud")?;
        let panel = worker_panel_rect(screen.rect("tab-creature-container")?);
        let column = [panel[0] + 32.0, panel[1], 32.0, panel[3]];
        if x < column[0] || y < column[1] || x > column[0] + column[2] || y > column[1] + column[3]
        {
            return None;
        }
        // Четыре секции панели сверху вниз: total, jobs, combat, moods.
        let fraction = (y - column[1]) / column[3].max(1.0);
        Some(match (fraction * 4.0) as u32 {
            0 => crate::hud::WorkerView::Total,
            1 => crate::hud::WorkerView::Jobs,
            2 => crate::hud::WorkerView::Fights,
            _ => crate::hud::WorkerView::Moods,
        })
    }

    /// Подпись бесов под точкой (`#workerTotal/#workerIdle/#workerBusy/
    /// #workerFight`): `Some(None)` у total (фильтра нет), `Some(Some(state))`
    /// у idle/busy/fight (`zoomTo(idle)` и т.п.), `None` вне подписей.
    pub fn worker_state_at(&self, x: f32, y: f32) -> Option<Option<crate::hud::CreatureUiState>> {
        let screen = self.document.screen("hud")?;
        let panel = worker_panel_rect(screen.rect("tab-creature-container")?);
        let label = worker_label_rect(panel, 0);
        let inside = x >= label[0]
            && x <= label[0] + label[2]
            && y >= panel[1]
            && y <= panel[1] + panel[3];
        if !inside {
            return None;
        }
        let line = ((y - panel[1]) / (panel[3] / 4.0).max(1.0)) as usize;
        Some(match line {
            0 => None,
            1 => Some(crate::hud::CreatureUiState::Idle),
            2 => Some(crate::hud::CreatureUiState::Busy),
            _ => Some(crate::hud::CreatureUiState::Fight),
        })
    }

    /// Цель подсказки под точкой (`onHover` в `GameHUD.xml`): кнопки
    /// ресурсов верхней панели (у них нет `HudAction`, только эффекты) и
    /// элементы с действием.
    pub fn tooltip_target_at(&self, x: f32, y: f32) -> Option<TooltipTarget> {
        let screen = self.document.screen("hud")?;
        let contains = |id: &str| {
            screen.rect(id).is_some_and(|rect| {
                x >= rect[0]
                    && y >= rect[1]
                    && x <= rect[0] + rect[2]
                    && y <= rect[1] + rect[3]
            })
        };
        if contains("manaButton") {
            return Some(TooltipTarget::Mana);
        }
        if contains("heartHint") {
            return Some(TooltipTarget::Heart);
        }
        if contains("goldButton") {
            return Some(TooltipTarget::Gold);
        }
        if contains("payDayHint") {
            return Some(TooltipTarget::PayDay);
        }
        // Вкладка боя: у `fight`-контрола нет `HudAction`, но ПКМ по нему
        // зумит к следующей битве (`zoomToBattle`).
        if contains("battleButton") {
            return Some(TooltipTarget::Battle);
        }
        Some(match self.hit(x, y)? {
            HudAction::PauseMenu => TooltipTarget::PauseMenu,
            HudAction::Query => TooltipTarget::MapQuery,
            HudAction::Sell => TooltipTarget::Sell,
            HudAction::Zoom => TooltipTarget::Zoom,
            HudAction::TogglePanel => TooltipTarget::TogglePanel,
            HudAction::Objective => TooltipTarget::Objective,
            HudAction::Tab(HudTab::Creatures) => TooltipTarget::TabCreature,
            HudAction::Tab(HudTab::Rooms) => TooltipTarget::TabRoom,
            HudAction::Tab(HudTab::Spells) => TooltipTarget::TabSpell,
            HudAction::Tab(HudTab::Workshop) => TooltipTarget::TabWorkshop,
            HudAction::CallToArms => TooltipTarget::CallToArms,
            // У золота своя подсказка на `goldButton` (проверяется выше).
            HudAction::GrabGold => TooltipTarget::Gold,
            HudAction::Battle => TooltipTarget::Battle,
            // Иконки вкладок и прочее без `onHover`-подсказки в панели.
            HudAction::Item(..) | HudAction::TabScrollBack | HudAction::TabScrollForward => {
                return None
            }
        })
    }

    /// Как [`HudAssets::hit`], но с иконками активной вкладки: клик по иконке
    /// даёт [`HudAction::Item`].
    pub fn hit_with_items(
        &self,
        x: f32,
        y: f32,
        state_items: Option<&[crate::hud::HudTabItem]>,
        active_tab: HudTab,
        scroll: i32,
    ) -> Option<HudAction> {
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
        // Панель бесов (`workerAmount`) слева от прокрутки: её цифры делают
        // то же, что карточка беса (`pickUp`/`zoomTo` с состоянием).
        if active_tab == HudTab::Creatures {
            if let (Some(rect), Some(items)) = (screen.rect("tab-creature-scroll"), state_items) {
                let panel = [rect[0] - 35.0, rect[1], 32.0, 128.0];
                let inside = x >= panel[0]
                    && y >= panel[1]
                    && x <= panel[0] + panel[2]
                    && y <= panel[1] + panel[3];
                if inside {
                    if let Some(worker) = items.iter().find(|item| item.is_worker) {
                        return Some(HudAction::Item(active_tab, worker.id, worker.kind));
                    }
                }
            }
        }
        // Стрелки прокрутки вкладки (`#forward`/`#back` в `tabScroll`,
        // вертикальная полоса 32px слева от контента).
        if let Some(rect) = screen.rect("tab-scroll") {
            let arrow = |top: bool| {
                let half = rect[3] / 2.0;
                let y0 = if top { rect[1] } else { rect[1] + half };
                x >= rect[0] && x <= rect[0] + rect[2] && y >= y0 && y <= y0 + half
            };
            if arrow(true) {
                return Some(HudAction::TabScrollForward);
            }
            if arrow(false) {
                return Some(HudAction::TabScrollBack);
            }
        }
        // Иконки вкладки: прямоугольник контента и сетка потока.
        if let Some(items) = state_items {
            let content_id = match active_tab {
                HudTab::Creatures => "tab-creature-content",
                HudTab::Rooms => "tab-room-content",
                HudTab::Spells => "tab-spell-content",
                HudTab::Workshop => "tab-workshop-content",
            };
            if let Some(area) = screen.rect(content_id) {
                if let Some(index) = tab_item_index_at(area, items.len(), scroll, x, y) {
                    return Some(HudAction::Item(active_tab, items[index].id, items[index].kind));
                }
            }
        }
        let contains = |id: &str| {
            screen.rect(id).is_some_and(|rect| {
                x >= rect[0]
                    && y >= rect[1]
                    && x <= rect[0] + rect[2]
                    && y <= rect[1] + rect[3]
            })
        };
        // Индикатор поднятого знамени (`callToArms`).
        if contains("callToArms") {
            return Some(HudAction::CallToArms);
        }
        // Золото верхней панели (`goldButton`, onClick `grabGold()`).
        if contains("goldButton") {
            return Some(HudAction::GrabGold);
        }
        // Кнопки миникарты тоже могут перекрываться внутренними узлами.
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

/// Отступ иконки вкладки в `CustomScroll` (`ICON_MARGIN`).
const TAB_ICON_MARGIN: f32 = 4.0;

/// Сколько рядов займут иконки (`CustomScroll.refreshLayout`): если все
/// иконки в один ряд по полной высоте не влезают по ширине, рядов два
/// (`maxRows`), иначе один.
fn tab_rows(area: [f32; 4], count: usize) -> usize {
    if count == 0 {
        return 1;
    }
    // `oneRowWidth`: ширина иконки (квадрат высотой area[3]) плюс отступ.
    let one_row_width = count as f32 * (area[3] + TAB_ICON_MARGIN);
    if one_row_width > area[2] {
        2
    } else {
        1
    }
}

/// Высота иконки, растянутой на ряд: `content.getHeight() / rows.size()`.
fn tab_row_height(area: [f32; 4], count: usize) -> f32 {
    area[3] / tab_rows(area, count) as f32
}

/// Сколько колонок можно прокрутить (`scroll(0)`: предел по переполнению
/// самого широкого ряда).
pub fn tab_max_scroll(area: [f32; 4], count: usize) -> i32 {
    if count == 0 {
        return 0;
    }
    let rows = tab_rows(area, count);
    // Ширина ряда = число иконок в самом широком ряду * шаг.
    let widest = rows_icon_counts(count, rows)
        .into_iter()
        .max()
        .unwrap_or(0);
    let step = tab_row_height(area, count) + TAB_ICON_MARGIN;
    let overflow = (widest as f32 * step - area[2]).max(0.0);
    (overflow / step).ceil() as i32
}

/// Число иконок в каждом ряду при заполнении по кругу (`getCurrentRow`:
/// 1, 2, 1, 2, ...). Ёмкость ряда не ограничивает: лишние иконки и есть
/// переполнение, которое прокручивается.
fn rows_icon_counts(count: usize, rows: usize) -> Vec<usize> {
    let mut counts = vec![0usize; rows];
    for index in 0..count {
        // Индекс иконки i лежит в ряду i % rows, колонка i / rows.
        counts[index % rows] += 1;
    }
    counts
}

/// Индекс иконки под точкой: ряды заполняются по кругу (`CustomScroll`
/// `getCurrentRow`), контент сдвинут прокруткой на `scroll` колонок.
fn tab_item_index_at(
    area: [f32; 4],
    count: usize,
    scroll: i32,
    x: f32,
    y: f32,
) -> Option<usize> {
    if x < area[0] || y < area[1] || x > area[0] + area[2] || y > area[1] + area[3] {
        return None;
    }
    let rows = tab_rows(area, count);
    let row_height = tab_row_height(area, count);
    let step = row_height + TAB_ICON_MARGIN;
    let row = (((y - area[1]) / row_height) as usize).min(rows - 1);
    let column = (((x - area[0]) / step) as usize) + scroll.max(0) as usize;
    // Иконка i в ряду row имеет колонку i / rows.
    let index = column * rows + row;
    (index < count).then_some(index)
}

/// Полоса `workerAmount` (128px высотой) в начале `tab-creature-container`:
/// x контейнера, y прокрутки, 32px ширины (картинка выступает за панель).
fn worker_panel_rect(container: [f32; 4]) -> [f32; 4] {
    [container[0], container[1], 32.0, 128.0]
}

/// Подпись бесов `line` (0..4) в 64px колонке после панели режима:
/// ширина 64px от `panel[0] + 64`, высота панели на четверть.
fn worker_label_rect(panel: [f32; 4], line: usize) -> [f32; 4] {
    let quarter = panel[3] / 4.0;
    [panel[0] + 64.0, panel[1] + quarter * line as f32, 64.0, quarter]
}

/// Сектор `ProgressIndicator.frag` из прямоугольника `rect` (обычно
/// квадрат иконки): `sweep < progress` от «12 часов» по часовой стрелке,
/// где `sweep = (-atan(x, -y) + PI) / (2 PI)`.
///
/// `DrawCommand` умеет только текстурированные прямоугольники, поэтому
/// сектор нарезается горизонтальными полосами высоты 2 px; в каждой полосе
/// непрерывный участок сектора становится одним прямоугольником со своими
/// UV, так что текстура остаётся на своём месте.
fn progress_sector_commands(
    rect: [f32; 4],
    progress: f32,
    texture: &str,
    color: u32,
) -> Vec<DrawCommand> {
    let progress = progress.clamp(0.0, 1.0);
    let mut commands = Vec::new();
    if progress <= 0.0 {
        return commands;
    }
    let centre = [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5];
    let radius = rect[2].min(rect[3]) * 0.5;
    let covered = |dx: f32, dy: f32| {
        dx.atan2(-dy).rem_euclid(std::f32::consts::TAU)
            < progress * std::f32::consts::TAU
    };
    let band = 2.0;
    let sample = 2.0;
    let mut row_y = centre[1] - radius;
    while row_y < centre[1] + radius {
        let dy = (row_y + band * 0.5 - centre[1]).min(radius);
        let half = (radius * radius - dy * dy).max(0.0).sqrt();
        let mut segment: Option<(f32, f32)> = None;
        let flush = |span: (f32, f32), commands: &mut Vec<DrawCommand>| {
            let u0 = ((span.0 - rect[0]) / rect[2].max(1.0)).clamp(0.0, 1.0);
            let u1 = ((span.1 - rect[0]) / rect[2].max(1.0)).clamp(0.0, 1.0);
            let v0 = ((row_y - rect[1]) / rect[3].max(1.0)).clamp(0.0, 1.0);
            let v1 = ((row_y + band - rect[1]) / rect[3].max(1.0)).clamp(0.0, 1.0);
            commands.push(DrawCommand {
                rect: [span.0, row_y, span.1 - span.0, band],
                kind: DrawKind::Image {
                    texture: texture.to_string(),
                    uv: [u0, v0, u1, v1],
                    color,
                },
            });
        };
        let mut sx = centre[0] - half;
        while sx <= centre[0] + half {
            let inside = covered(sx - centre[0], dy);
            match (&mut segment, inside) {
                (None, true) => segment = Some((sx, sx + sample)),
                (Some((_, end)), true) => *end = sx + sample,
                (Some(span), false) => {
                    flush((span.0, span.1.min(centre[0] + half)), &mut commands);
                    segment = None;
                }
                (None, false) => {}
            }
            sx += sample;
        }
        if let Some((start, end)) = segment {
            flush((start, end.min(centre[0] + half)), &mut commands);
        }
        row_y += band;
    }
    commands
}

/// Иконки вкладки: `GuiIconControl` (64px картинка `room_<id>.png`).
/// Путь к заглушке иконки неизученной комнаты и к самой иконке.
fn draw_tab_items(
    commands: &mut Vec<DrawCommand>,
    area: [f32; 4],
    items: &[crate::hud::HudTabItem],
    available: &std::collections::HashSet<String>,
    hovered: Option<i16>,
    scroll: i32,
) {
    let rows = tab_rows(area, items.len());
    let height = tab_row_height(area, items.len());
    let step = height + TAB_ICON_MARGIN;
    for (index, item) in items.iter().enumerate() {
        let row = index % rows;
        let column = index / rows;
        let x = area[0] + column as f32 * step - scroll.max(0) as f32 * step;
        if x + height <= area[0] || x >= area[0] + area[2] {
            continue;
        }
        let y = area[1] + row as f32 * height;
        let texture = item.icon.as_deref().unwrap_or(r"gui
ooms	ba");
        let texture = texture.replace('\\', "/");
        if !available.contains(&texture) {
            continue;
        }
        commands.push(DrawCommand {
            rect: [x, y, height, height],
            kind: DrawKind::Image {
                texture,
                uv: [0.0, 0.0, 1.0, 1.0],
                color: 0xFFFF_FFFF,
            },
        });
        // Иконка недоступного (неизученного) типа затемняется и без клика:
        // `createIcon` с `enabled=false` (`GUI_I_TAB_ELEMENT_DISABLED`).
        if !item.enabled {
            commands.push(DrawCommand {
                rect: [x, y, height, height],
                kind: DrawKind::Solid { color: 0x8000_0000 },
            });
        }
        // Нехватает золота/маны: `onCustom colorBar #000000AA
        // customKey="unaffordable"` (`updateRoomAffordability` и
        // `updateSpellAffordability`).
        if item.enabled && !item.affordable {
            commands.push(DrawCommand {
                rect: [x, y, height, height],
                kind: DrawKind::Solid { color: 0xAA00_0000 },
            });
        }
        // Наведение/выбор: выделенный кадр `selected-<type>.png` поверх.
        if hovered == Some(item.id) {
            let selected = format!("Textures/GUI/Icons/selected-{}.png", match item.kind {
                crate::hud::HudItemKind::Room => "room",
                crate::hud::HudItemKind::Spell => "spell",
                crate::hud::HudItemKind::Creature => "creature",
                crate::hud::HudItemKind::Door => "door",
                crate::hud::HudItemKind::Trap => "trap",
            });
            if available.contains(&selected) {
                commands.push(DrawCommand {
                    rect: [x, y, height, height],
                    kind: DrawKind::Image {
                        texture: selected,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: 0xFFFF_FFFF,
                    },
                });
            }
        }
    }
}

/// Области подписей карточки (`#tab-total`, `#tab-jobs`, `#tab-fights`,
/// `#tab-moods` в `MyControls.xml`): панель во всю карточку с отступом 6px,
/// строки поровну. Для вкладки режима — список (id подписи, доля).
const CARD_SECTIONS: [(crate::hud::WorkerView, &[&str]); 4] = [
    (crate::hud::WorkerView::Total, &["total"]),
    (crate::hud::WorkerView::Jobs, &["idle", "work", "fight", "busy"]),
    (crate::hud::WorkerView::Fights, &["fight", "defence", "busy"]),
    (crate::hud::WorkerView::Moods, &["happy", "unhappy", "angry"]),
];

/// Цифры карточек существ: у каждой иконки вкладки подпись `#tab-<режим>`
/// (одна строка для TOTAL, по строке на ярлык для остальных режимов),
/// центр по ширине иконки, шрифт `Ingame18` стиля `text`.
fn draw_tab_item_texts(
    commands: &mut Vec<DrawCommand>,
    area: [f32; 4],
    items: &[crate::hud::HudTabItem],
    view: crate::hud::WorkerView,
    scroll: i32,
) {
    let Some((_, labels)) = CARD_SECTIONS.iter().find(|(mode, _)| *mode == view) else {
        return;
    };
    let rows = tab_rows(area, items.len());
    let height = tab_row_height(area, items.len());
    let step = height + TAB_ICON_MARGIN;
    let padding = 6.0;
    let inner_h = (height - padding * 2.0).max(0.0);
    let line_h = inner_h / labels.len() as f32;
    for (index, item) in items.iter().enumerate() {
        let row = index % rows;
        let column = index / rows;
        let x = area[0] + column as f32 * step - scroll.max(0) as f32 * step;
        if x + height <= area[0] || x >= area[0] + area[2] {
            continue;
        }
        let y = area[1] + row as f32 * height;
        for (line, label) in labels.iter().enumerate() {
            let text = item
                .card_counts
                .as_ref()
                .and_then(|counts| counts.get(*label))
                .copied()
                .unwrap_or(0);
            commands.push(DrawCommand {
                rect: [
                    x + padding,
                    y + padding + line as f32 * line_h,
                    (height - padding * 2.0).max(0.0),
                    line_h,
                ],
                kind: DrawKind::Text {
                    text: text.to_string(),
                    font: "Ingame18".to_string(),
                    size: 18,
                    color: 0xFFFF_FFFF,
                    halign: ok_ui::HAlign::Center,
                    valign: ok_ui::VAlign::Center,
                },
            });
        }
    }
}

/// Пирог перезарядки заклинания поверх иконки: сектор сверху по часовой
/// стрелке на долю `left` (1 — только что сотворено, 0 — заряжено).
/// `DrawCommand` умеет только прямоугольники (`ok_ui::DrawKind`), поэтому
/// сектор приближается горизонтальными полосами: в каждой строке
/// высоты 2px рисуется отрезок от левого до правого края круга.
fn draw_spell_recharge(
    commands: &mut Vec<DrawCommand>,
    area: [f32; 4],
    items: &[crate::hud::HudTabItem],
    recharge: &[(i16, f32)],
    scroll: i32,
) {
    if recharge.is_empty() {
        return;
    }
    let rows = tab_rows(area, items.len());
    let height = tab_row_height(area, items.len());
    let step = height + TAB_ICON_MARGIN;
    let radius = height * 0.5;
    let band = 2.0;
    for (index, item) in items.iter().enumerate() {
        let Some((_, left)) = recharge.iter().find(|(id, _)| *id == item.id) else {
            continue;
        };
        let left = left.clamp(0.0, 1.0);
        if left <= 0.0 {
            continue;
        }
        let row = index % rows;
        let column = index / rows;
        let x = area[0] + column as f32 * step - scroll.max(0) as f32 * step;
        let y = area[1] + row as f32 * height;
        if x + height <= area[0] || x >= area[0] + area[2] {
            continue;
        }
        let centre = [x + radius, y + radius];
        // Сектор от верхнего направления по часовой стрелке.
        let covered = |dx: f32, dy: f32| -> bool {
            // Угол от «12 часов» по часовой стрелке, доля полного круга.
            let angle = dx.atan2(-dy) / std::f32::consts::TAU;
            let angle = angle.rem_euclid(1.0);
            angle <= left
        };
        let mut row_y = y;
        while row_y < y + height {
            let dy = row_y + band * 0.5 - centre[1];
            let half = (radius * radius - dy * dy).max(0.0).sqrt();
            let mut segment: Option<(f32, f32)> = None;
            // Горизонтальные сэмплы строки: собираем непрерывные отрезки
            // сектора внутри круга.
            let sample = 2.0;
            let mut sx = centre[0] - half;
            while sx <= centre[0] + half {
                let inside = covered(sx - centre[0], dy);
                match (&mut segment, inside) {
                    (None, true) => segment = Some((sx, sx + sample)),
                    (Some((_, end)), true) => *end = sx + sample,
                    (Some(span), false) => {
                        commands.push(DrawCommand {
                            rect: [
                                span.0,
                                row_y,
                                (span.1 - span.0).min(centre[0] + half - span.0),
                                band,
                            ],
                            kind: DrawKind::Solid { color: 0x80FF_FFFF },
                        });
                        segment = None;
                    }
                    (None, false) => {}
                }
                sx += sample;
            }
            if let Some((start, end)) = segment {
                commands.push(DrawCommand {
                    rect: [start, row_y, end - start, band],
                    kind: DrawKind::Solid { color: 0x80FF_FFFF },
                });
            }
            row_y += band;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::PayDayClock;
    use ok_ui::UiDocument;

    fn assets() -> HudAssets {
        let document = UiDocument::parse(GAME_HUD_XML).expect("GameHUD.xml");
        let mut available = std::collections::HashSet::new();
        let mut names = Vec::new();
        if let Some(screen) = document.screen("hud") {
            collect_image_names(&screen.root, &mut names);
        }
        collect_raw_texture_names(&ok_ui::xml::parse_xml(GAME_HUD_XML).expect("сырой XML"), &mut names);
        available.extend(names);
        HudAssets {
            document,
            fonts: Vec::new(),
            available,
        }
    }

    fn image_texture(commands: &[DrawCommand], texture: &str) -> bool {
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

    /// Кольцо дня выплаты: сектор на долю `timeLeft/period` лежит под
    /// монетой; при доле 0.25 заполнена верхняя правая четверть.
    #[test]
    fn payday_ring_is_a_sector_under_the_coin() {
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
        let coin = commands
            .iter()
            .position(|command| {
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == TEX_PAY_DAY)
            })
            .expect("coin");
        let ring: Vec<_> = commands[..coin]
            .iter()
            .filter(|command| {
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == TEX_PAYDAY_RING)
            })
            .collect();
        assert!(!ring.is_empty(), "ring is drawn under the coin");
        let rect = assets
            .document
            .screen("hud")
            .expect("hud")
            .rect("payDay")
            .expect("payDay");
        let (origin, size) = ([rect[0], rect[1]], rect[2]);
        // Доля 0.25: сектор от «12 часов» по часовой стрелке, поэтому все
        // куски выше центра, и у каждого правый край правее центра.
        for command in &ring {
            assert!(
                command.rect[1] < origin[1] + size * 0.5,
                "нижняя половина вне сектора: {:?}",
                command.rect
            );
            assert!(
                command.rect[0] + command.rect[2] > origin[0] + size * 0.5,
                "строка должна доходить до правой половины: {:?}",
                command.rect
            );
        }
        // UV куска совпадают с его местом в иконке (текстура не съезжает).
        if let DrawKind::Image { uv, .. } = &ring[0].kind {
            let expected = (ring[0].rect[0] - origin[0]) / size;
            assert!((uv[0] - expected).abs() < 0.001);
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

    /// `CustomScroll`: иконки идут по кругу (ряд 1, ряд 2, ряд 1, ...),
    /// а прокрутка сдвигает контент на колонку; hit следует за ней.
    #[test]
    fn tab_icons_fill_rows_round_robin_and_scroll() {
        let area = [100.0, 100.0, 200.0, 128.0];
        // Одна колонка: две иконки по 132 px не влезают в 200 -> два ряда.
        assert_eq!(tab_rows(area, 2), 2);
        // Первая иконка в первом ряду, вторая во втором.
        assert_eq!(tab_item_index_at(area, 2, 0, 110.0, 110.0), Some(0));
        assert_eq!(tab_item_index_at(area, 2, 0, 110.0, 180.0), Some(1));
        // С прокруткой на колонку первый ряд показывает третью иконку.
        assert_eq!(tab_item_index_at(area, 3, 1, 110.0, 110.0), Some(2));
        // Предел прокрутки: 3 иконки, 2 ряда, ряд шириной 2 * 68 = 136 < 200?
        // Нет: ширина ряда 2 * 68 = 136, area 200 -> переполнения нет.
        assert_eq!(tab_max_scroll(area, 3), 0);
        // Узкая область: 4 иконки, 2 ряда по 2, ширина ряда 2 * 68 = 136
        // больше 100 (область 100 шириной) -> прокрутка на 1 колонку.
        let narrow = [100.0, 100.0, 100.0, 128.0];
        assert_eq!(tab_max_scroll(narrow, 4), 1);
    }

    /// Живой растр вставляется перед рамкой `map.png` (под кнопками).
    #[test]
    fn live_minimap_draws_under_map_frame() {
        let mut assets = assets();
        let state = HudUiState {
            minimap_live: true,
            ..HudUiState::default()
        };
        let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &state);
        let live = commands
            .iter()
            .position(|command| {
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == LIVE_TEXTURE_NAME)
            })
            .expect("live minimap command");
        let frame = commands
            .iter()
            .position(|command| {
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == TEX_MAP)
            })
            .expect("map frame command");
        assert!(live < frame, "live {live} must be under frame {frame}");
        let rect = commands[live].rect;
        assert_eq!(rect[2], 180.0);
        assert_eq!(rect[3], 180.0);
    }

    /// Как в Nifty: без наведения кнопок нет, hover/select даёт `selected-*`.
    #[test]
    fn minimap_buttons_use_selected_frames() {
        let mut assets = assets();
        let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &HudUiState::default());
        for base in [TEX_MAP_QUERY, TEX_SELL, TEX_MENU, TEX_ZOOM] {
            assert!(!image_texture(&commands, base), "base frame {base} без наведения");
        }

        let hovered = HudUiState {
            hovered: Some(HudAction::Zoom),
            ..HudUiState::default()
        };
        let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &hovered);
        assert!(image_texture(&commands, TEX_ZOOM_SELECTED));
        assert!(!image_texture(&commands, TEX_ZOOM));

        let zoomed = HudUiState {
            minimap_zoomed: true,
            ..HudUiState::default()
        };
        let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &zoomed);
        assert!(image_texture(&commands, TEX_ZOOM_SELECTED));
    }
}

