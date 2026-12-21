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
    HudItemKind, HudTab, HudValues, TooltipTarget, TEX_MAP, TEX_MAP_QUERY,
    TEX_MENU, TEX_SELL, TEX_SELL_SELECTED,
    TEX_ZOOM, TEX_ZOOM_SELECTED,
};
use crate::hud_original_top::{strip_xml_top, OriginalTopHud};
use crate::minimap::LIVE_TEXTURE_NAME;
use crate::tex_cache::TextureCache;

/// Встроенная разметка Java-эталона.
const GAME_HUD_XML: &str =
    include_str!("../../../vendor/OpenKeeper/assets/Interface/GameHUD.xml");

/// DK2's 1024×768 view uses 51px tab frames and a 184px bottom strip.
const DK2_HUD_SCALE: f32 = 0.8;

fn hud_scale(width: f32, height: f32) -> f32 {
    DK2_HUD_SCALE * (width / 800.0).min(height / 600.0).clamp(0.1, 1.0)
}

fn scaled_rect(rect: [f32; 4], scale: f32) -> [f32; 4] {
    rect.map(|value| value * scale)
}

const HOVER_FRAME: &str = "Textures/GUI/Icons/frame.png";
const HOVER_HEART: &str = "Textures/GUI/Windows/heart-alarm.png";
const HOVER_OBJECTIVE: &str = "Textures/GUI/Tabs/Messages/mt-objective-01.png";
const HOVER_CREATURE: &str = "Textures/GUI/Icons/Hilight-Creature.png";
const HOVER_WORKER_VIEW: &str = "Textures/GUI/Tabs/t-cp-hilight.png";
const HOVER_PAGE_FORWARD: &str = "Textures/GUI/Pages/Page_Forward-Hilight.png";
const HOVER_PAGE_BACK: &str = "Textures/GUI/Pages/Page_Back-Hilight.png";
const HUD_DYNAMIC_HOVER_ASSETS: &[&str] = &[
    HOVER_FRAME, HOVER_CREATURE, HOVER_WORKER_VIEW, HOVER_PAGE_FORWARD, HOVER_PAGE_BACK,
    "Textures/GUI/Icons/selected-door.png", "Textures/GUI/Icons/selected-trap.png",
];

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HudPointer {
    pub(crate) position: Option<[f32; 2]>,
    pub(crate) pressed: bool,
}

impl HudPointer {
    fn unscaled(self, scale: f32) -> Self {
        Self {
            position: self.position.map(|[x, y]| [x / scale, y / scale]),
            ..self
        }
    }

    pub(crate) fn over(self, rect: [f32; 4]) -> bool {
        self.position.is_some_and(|point| rect_contains(rect, point))
    }

    pub(crate) fn button_frame(self, rect: [f32; 4]) -> u8 {
        if !self.over(rect) { 0 } else if self.pressed { 2 } else { 1 }
    }
}

fn rect_contains([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> bool {
    w > 0.0 && h > 0.0 && px >= x && px < x + w && py >= y && py < y + h
}

pub(crate) fn hud_image(rect: [f32; 4], texture: impl Into<String>) -> DrawCommand {
    DrawCommand {
        rect,
        kind: DrawKind::Image {
            texture: texture.into(),
            uv: [0.0, 0.0, 1.0, 1.0],
            color: 0xFFFF_FFFF,
        },
    }
}

fn push_hover_image(
    commands: &mut Vec<DrawCommand>, available: &std::collections::HashSet<String>,
    pointer: HudPointer, rect: [f32; 4], texture: &str,
) {
    if available.contains(texture) && pointer.over(rect) {
        commands.push(hud_image(rect, texture));
    }
}

fn hud_document() -> Result<UiDocument, ok_ui::UiError> {
    // Keep the vendored Java reference intact. Its 220px strip is 10 logical
    // pixels shorter than the captured DK2 strip at reference scale.
    let xml = GAME_HUD_XML
        .replace(r#"id="bottomPanel" height="220px""#, r#"id="bottomPanel" height="230px""#)
        .replace(r#"paddingLeft="280px""#, r#"paddingLeft="278px""#)
        .replace(r#"height="100%" width="128px" valign="center" backgroundImage="Textures/GUI/Windows/Bar-02.png""#,
                 r#"height="100%" width="240px" valign="center" backgroundImage="Textures/GUI/Windows/Bar-02.png""#)
        .replace(r#"filename="Textures/GUI/Tabs/Messages/mt-objective-00.png" width="32px""#,
                 r#"id="objectivesButton" filename="Textures/GUI/Tabs/Messages/mt-objective-00.png" width="40px""#)
        .replace(r#"filename="Textures/GUI/Icons/i-mise.png" height="64px" width="64px""#,
                 r#"filename="Textures/GUI/Icons/i-mise.png" height="64px" width="48px""#)
        // Nifty expands the fight control; the Rust layout needs its
        // actual sized image and interactive rectangle.
        .replace(r#"<control name="fight" id="battleButton" visible="false" />"#,
                 r#"<image id="battleButton" width="64px" height="64px" visible="false" filename="Textures/GUI/Icons/a-fight-00.png" />"#)
        .replace(r#"<panel x="0" y="0" width="64px" height="64px" visibleToMouse="true">"#,
                 r#"<panel id="mapQueryButton" x="0" y="0" width="64px" height="64px" visibleToMouse="true">"#)
        .replace(r#"<panel height="100%" width="230px" valign="top" childLayout="center""#,
                 r#"<panel id="minimapColumn" height="100%" width="230px" valign="top" childLayout="center""#)
        .replace(r#"padding="0px,6px,6px,6px""#, r#"padding="0px,0px,0px,10px""#)
        .replace(r#"<panel valign="center" backgroundImage="Textures/GUI/Map/map.png""#,
                 r#"<panel id="minimapFrame" width="224px" height="220px" align="left" valign="top" backgroundImage="Textures/GUI/Map/map.png""#);
    // Resolve the authored Objective panel's one composite iconText control;
    // the generic XML path understands its icon but not this control's label.
    let xml = xml.replace(
        r#"<control name="iconText" icon="Textures/GUI/Options/i-accept.png"
                             text="${menu.11}" click="toggleObjective()" />"#,
        r#"<panel id="objectivesClose" width="300px" height="64px" childLayout="horizontal">
                <image id="objectivesCloseIcon" width="64px" height="64px" marginRight="29px"
                    filename="Textures/GUI/Options/i-accept.png" />
                <text id="objectivesCloseText" text="${menu.11}" style="textNormal"
                    textHAlign="left" textVAlign="center" />
                <interact onClick="toggleObjective()" />
            </panel>"#,
    );
    // Nifty measures wrapped labels. Give the same authored text blocks a
    // bounded wrap area in the port's layout rather than spilling over controls.
    let xml = xml.replace(r#"id="mainObjective" style="text""#,
        r#"id="mainObjective" height="23%" style="text" font="speechText/Ingame18""#);
    let xml = (1..=3).fold(xml, |xml, index| xml.replace(
        &format!(r#"id="subObjective{index}" style="text""#),
        &format!(r#"id="subObjective{index}" height="16%" style="text" font="speechText/Ingame18""#),
    ));
    UiDocument::parse(&xml)
}
/// GameHUD.xml has one nonzero resize slice: the 112×110 graphic at
/// the origin of the map atlas. Normalize against the actual texture,
/// not the size of that slice (which would display the atlas padding).
fn install_minimap_frame(screen: &mut ok_ui::Screen, width: u32, height: u32) {
    if width > 0 && height > 0 {
        screen.set_image("minimapFrame", TEX_MAP, [
            0.0, 0.0, 112.min(width) as f32 / width as f32,
            110.min(height) as f32 / height as f32,
        ]);
    }
}

/// Шрифты HUD: (имя грани, кегль, файл BF4).
const INGAME_FONT_FILES: [(&str, u32, &str); 4] = [
    ("Ingame10", 10, "FONT_INGAME10.bf4"),
    ("Ingame16", 16, "FONT_INGAME16.bf4"),
    ("Ingame18", 18, "FONT_INGAME18.bf4"),
    ("Ingame28", 28, "FONT_INGAME28.bf4"),
];
/// Каталог установки DK2 со шрифтами.
const TEXT_DIR: &str = "Data/Text/Default";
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
    /// Physical pointer sampled once for the current HUD layout.
    pub(crate) pointer: HudPointer,
    /// Выбранный режим (`onCustom customKey="select"`).
    pub selected: Option<HudAction>,
    /// Живой растр миникарты уже залит в `TextureCache`.
    pub minimap_live: bool,
    /// Camera heading puts the upright compass marker on the map rim.
    pub minimap_yaw: f32,
    /// Collapse the lower body without moving the map or the controls row.
    pub bottom_collapsed: bool,
    /// Иконки активной вкладки (`populateRoomTab`/`populateSpellTab`/...).
    pub active_items: Option<Vec<crate::hud::HudTabItem>>,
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
impl HudUiState {
    pub(crate) fn toggle_objective(&mut self) {
        self.objective_visible = !self.objective_visible;
    }
}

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

/// Exact script target from Java's HudButtonFlasher.buttonKey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum HudFlashTarget {
    Card(HudItemKind, i16),
    CreatureTab,
    Sell,
    Zoom,
    TogglePanel,
    Gold,
    Mana,
}

impl HudFlashTarget {
    pub(crate) fn from_trigger(button_type: u32, target_id: u16) -> Option<Self> {
        let kind = match button_type {
            0 => return match target_id {
                255 => Some(Self::Sell),
                253 => Some(Self::Zoom),
                248 => Some(Self::CreatureTab),
                247 => Some(Self::TogglePanel),
                243 => Some(Self::Gold),
                242 => Some(Self::Mana),
                _ => None,
            },
            1 => HudItemKind::Room,
            3 => HudItemKind::Door,
            4 => HudItemKind::Trap,
            5 => HudItemKind::Spell,
            _ => return None,
        };
        Some(Self::Card(kind, i16::try_from(target_id).ok()?))
    }

    /// Closely follows PlayerScreenController's explicit stop() calls.
    pub(crate) fn acknowledged_by_primary(action: HudAction, active_tab: HudTab) -> Option<Self> {
        match action {
            HudAction::Item(_, id, kind) if kind != HudItemKind::Creature => {
                Some(Self::Card(kind, id))
            }
            HudAction::Tab(HudTab::Creatures) if active_tab != HudTab::Creatures => {
                Some(Self::CreatureTab)
            }
            HudAction::Sell => Some(Self::Sell),
            HudAction::Zoom => Some(Self::Zoom),
            HudAction::TogglePanel => Some(Self::TogglePanel),
            HudAction::GrabGold => Some(Self::Gold),
            _ => None,
        }
    }
}

const FLASH_HILIGHT: &str = "Textures/GUI/Icons/hilight.png";
const FLASH_HILIGHT_GOLD: &str = "Textures/GUI/Icons/Hilight-2.png";

// Keep the cache specific to this immutable HUD document, not Screen: other
// screens can freely edit their XML text, images and nodes between frames.
const XML_VISIBILITY_IDS: [&str; 7] = [
    "objective", "statistics", "messageBox", "optionsMenu",
    "battleButton", "callToArms", "bottomBackgroundPanel",
];

#[derive(Clone, Copy, PartialEq)]
struct XmlLayoutKey {
    viewport: [f32; 2],
    visible: [bool; 7],
}

impl XmlLayoutKey {
    fn new(viewport: [f32; 2], state: &HudUiState) -> Self {
        Self { viewport, visible: [
            state.objective_visible, state.statistics_visible, state.message_box_visible,
            state.options_visible, state.battle_visible, state.call_to_arms_visible,
            !state.bottom_collapsed,
        ] }
    }
}

/// Загруженные ассеты оригинального HUD.
pub struct HudAssets {
    document: UiDocument,
    xml_layout: Option<(XmlLayoutKey, Vec<DrawCommand>)>,
    scale: f32,
    top: OriginalTopHud,
    bottom_collapsed: bool,
    /// Шрифты в порядке `INGAME_FONT_FILES` (грани `Ingame10..28`).
    pub fonts: Vec<FontAsset>,
    /// Имена картинок XML, реально присутствующие в `TextureCache`.
    available: std::collections::HashSet<String>,
}

pub(crate) struct PossessionHud<'a> {
    pub(crate) creature: &'a ok_assets::kwd::creatures::Creature,
    pub(crate) focus: &'a str,
    pub(crate) reveal_filter: bool,
    pub(crate) health_fraction: f32,
    pub(crate) minimap_live: bool,
}

fn possession_ability_image(id: u8) -> Option<&'static str> {
    Some(match id {
        1 => "throw-mode", 2 => "sniper-mode", 3 => "bat-mode",
        5 => "hypnotise-mode", 6 => "sneak-mode", 7 => "pray-mode",
        _ => return None,
    })
}

fn possession_image(id: &str, texture: String, square: u32) -> ok_ui::model::UiNode {
    ok_ui::model::UiNode {
        id: Some(id.into()),
        tag: "image".into(),
        attrs: [
            ("filename".into(), texture),
            ("width".into(), format!("{square}px")),
            ("height".into(), format!("{square}px")),
            ("valign".into(), "center".into()),
        ].into(),
        ..Default::default()
    }
}

fn possession_panel<'a>(node: &'a mut ok_ui::model::UiNode, id: &str) -> Option<&'a mut ok_ui::model::UiNode> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    node.children.iter_mut().find_map(|child| possession_panel(child, id))
}

fn possession_resource(resource: &ok_assets::kwd::art::ArtResource) -> String {
    format!("Textures/{}.png", resource.name.replace('\\', "/"))
}

impl HudAssets {
    /// Разобрать `GameHUD.xml`, загрузить шрифты и проверить текстуры.
    ///
    /// `textures` — открытый `TextureCache` установки DK2. Любая ошибка
    /// (нет XML-экрана `hud`, BF4, обязательной текстуры) означает fallback
    /// на старый HUD.
    pub fn load(dk2_root: &Path, textures: Option<&TextureCache>) -> Result<Self, String> {
        let mut document =
            hud_document().map_err(|error| format!("GameHUD.xml: {error}"))?;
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
        if let Some((width, height, _)) = textures.get(TEX_MAP) {
            if let Some(screen) = document.screen_mut("hud") {
                install_minimap_frame(screen, width, height);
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
        // Upgraded spell icons are created dynamically by Nifty's guiIcon.
        names.extend(HUD_DYNAMIC_HOVER_ASSETS.iter().copied().chain([FLASH_HILIGHT_GOLD])
            .map(str::to_owned));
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
            xml_layout: None,
            scale: DK2_HUD_SCALE,
            top: OriginalTopHud::new(1024.0, 1.0),
            bottom_collapsed: false,
            fonts,
            available,
        })
    }

    /// GameLevel's briefing resources: slot 2 is the main objective,
    /// followed by the three numbered sub-objectives (some may be empty).
    pub(crate) fn set_objective_texts(&mut self, objectives: &[String], texts: &ok_game::hover_tooltip::MainTexts) {
        let Some(screen) = self.document.screen_mut("hud") else { return };
        for (index, id) in ["mainObjective", "subObjective1", "subObjective2", "subObjective3"].into_iter().enumerate() {
            screen.set_text(id, objectives.get(index).map_or("", String::as_str));
        }
        for (id, key, fallback) in [
            ("mainObjectivesTitle", 1408, "Main objective"),
            ("subObjectivesTitle", 1409, "Sub-objectives"),
            ("objectivesCloseText", 11, "Close"),
        ] {
            screen.set_text(id, texts.get(key).unwrap_or(fallback));
        }
        self.xml_layout = None;
    }

    /// Original possession layout switches to a dedicated screen rather
    /// than receiving clicks through the dungeon HUD. The Java screen only
    /// populates the actual melee icon; creature-spell icons are not wired.
    pub(crate) fn possession_commands(
        &mut self,
        width: f32,
        height: f32,
        values: &HudValues,
        view: PossessionHud<'_>,
    ) -> Vec<DrawCommand> {
        let Some(screen) = self.document.screen_mut("possession") else { return Vec::new() };
        let creature = view.creature;
        let scale = hud_scale(width, height);
        let (w, h) = (width / scale, height / scale);
        for (id, value) in [("mana", values.mana), ("manaGet", values.mana_gain), ("manaLose", values.mana_loose)] {
            screen.set_text(id, &value.to_string());
        }
        if let Some(panel) = possession_panel(&mut screen.root, "creature-icon") {
            if let Some(icon) = &creature.icon1_resource {
                panel.children = vec![possession_image("possessed-portrait", possession_resource(icon), 64)];
            } else {
                panel.children.clear();
            }
        }
        if let Some(panel) = possession_panel(&mut screen.root, "creature-attacks") {
            panel.children = creature.first_person_melee_resource.as_ref().map(|icon| {
                possession_image("creature-melee", possession_resource(icon), 64)
            }).into_iter().collect();
        }
        if let Some(panel) = possession_panel(&mut screen.root, "creature-abilities") {
            panel.children = [creature.first_person_special_ability1, creature.first_person_special_ability2]
                .into_iter().enumerate().filter_map(|(i, ability)| {
                    let texture = possession_ability_image(ability)?;
                    Some(possession_image(
                        &format!("creature-ability_{}", i + 1),
                        format!("Textures/GUI/Icons/1st-person/{texture}.png"),
                        64,
                    ))
                }).collect();
        }
        let mut commands = Vec::new();
        let tint = match creature.first_person_gamma_effect {
            1 => 0x33_CC_00_00, 2 => 0x33_E6_00_E6,
            3 => 0x1A_00_00_FF, 4 => 0x1A_FF_00_00,
            _ => 0,
        };
        if view.reveal_filter && tint != 0 {
            commands.push(DrawCommand { rect: [0.0, 0.0, w, h], kind: DrawKind::Solid { color: tint } });
        }
        let filter = creature.first_person_filter_resource.as_ref().map(possession_resource)
            .or_else(|| Some(match creature.creature_id {
                12 => "Textures/GUI/Filters/F-FireFly.png",
                13 => "Textures/GUI/Filters/F-Knight.png",
                22 => "Textures/GUI/Filters/F-Black_Knight.png",
                25 => "Textures/GUI/Filters/F-Guard.png",
                _ => return None,
            }.to_string()));
        if let Some(filter) = filter.filter(|_| view.reveal_filter) {
            commands.push(hud_image([0.0, 0.0, w, h], filter));
        }
        let mut layout = screen.layout(w, h);
        let health = screen.rect("creature-health");
        if let Some(rect) = health {
            if let Some(bar) = layout.iter_mut().find(|cmd| cmd.rect == rect && matches!(&cmd.kind, DrawKind::Image { texture, .. } if texture.eq_ignore_ascii_case("Textures/GUI/Map/m-hp.png"))) {
                bar.rect[2] *= view.health_fraction.clamp(0.0, 1.0);
            }
        }
        if view.minimap_live {
            if let Some(rect) = screen.rect("minimapImage") {
                let frame = layout.iter().position(|cmd| matches!(&cmd.kind, DrawKind::Image { texture, .. } if texture.eq_ignore_ascii_case("Textures/GUI/Map/map-2.png"))).unwrap_or(layout.len());
                layout.insert(frame, hud_image(rect, LIVE_TEXTURE_NAME));
            }
        }
        commands.extend(layout);
        if let Some(rect) = screen.rect(view.focus) {
            commands.push(hud_image(rect, if view.focus == "creature-group" {
                "Textures/GUI/Icons/selected_group.png"
            } else {
                "Textures/GUI/Icons/selected-creature.png"
            }));
        }
        for command in &mut commands {
            command.rect = scaled_rect(command.rect, scale);
        }
        commands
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
        self.scale = hud_scale(width, height);
        self.bottom_collapsed = state.bottom_collapsed;
        let scale = self.scale;
        self.top = OriginalTopHud::new(width, scale / DK2_HUD_SCALE);
        let Some(screen) = self.document.screen_mut("hud") else {
            return Vec::new();
        };

        // Only these flags and the logical viewport affect the base XML
        // layout. On a hit Screen still holds the matching rects/hit map;
        // hover, tabs, counters, recharge, etc. are rebuilt below as usual.
        let key = XmlLayoutKey::new([width.max(1.0) / scale, height.max(1.0) / scale], state);
        if self.xml_layout.as_ref().is_none_or(|(old, _)| *old != key) {
            for (id, visible) in XML_VISIBILITY_IDS.into_iter().zip(key.visible) {
                screen.set_visible(id, visible);
            }
            let mut base = screen.layout(key.viewport[0], key.viewport[1]);
            strip_xml_top(&mut base, crate::hud::TOP_PANEL_HEIGHT);
            self.xml_layout = Some((key, base));
        }
        let mut commands = self.xml_layout.as_ref().expect("initialized above").1.clone();

        let pointer = if state.options_visible || state.console_visible {
            HudPointer::default()
        } else {
            state.pointer
        };
        let hud_pointer = pointer.unscaled(scale);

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

        // CustomTabStyle.xml: only inactive tabs have the hover frame.
        for tab in HudTab::ALL.into_iter().filter(|&tab| tab != state.active_tab) {
            if let Some(rect) = screen.rect(tab.id()) {
                push_hover_image(&mut commands, &self.available, hud_pointer, rect, HOVER_FRAME);
            }
        }

        // Живой растр миникарты: `MinimapPanelState` рисует его вместо
        // `map.png`-подложки, но под рамкой и кнопками. Вставляем перед
        // командой `map.png` (она — рамка карты).
        if state.minimap_live {
            if let Some(rect) = minimap_image_rect(screen) {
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
                let (nx, ny) = crate::minimap::north_indicator_position(state.minimap_yaw);
                let size = rect[2].min(rect[3]) * 8.0 / 128.0;
                let marker = DrawCommand {
                    rect: [rect[0] + nx * rect[2] - size / 2.0,
                           rect[1] + (1.0 - ny) * rect[3] - size / 2.0, size, size],
                    kind: DrawKind::Image {
                        texture: "Textures/GUI/Map/north.png".into(),
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: 0xFFFF_FFFF,
                    },
                };
                let index = frame.unwrap_or(commands.len());
                commands.splice(index..index, [minimap, marker]);
            }
        }

        if !state.bottom_collapsed {
            let w = width.max(1.0) / scale;
            let h = height.max(1.0) / scale;
            commands.push(DrawCommand {
                rect: [w - 142.0, h - 152.0, 132.0, 132.0],
                kind: DrawKind::Image {
                    texture: "Textures/GUI/Spells/reaper_talisman-00.png".into(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: 0xFFFF_FFFF,
                },
            });
        }
        // Иконки вкладки (`createIcon`: комната, заклинание, существо,
        // дверь, ловушка) в сетке `CustomTabGroupControl`. Клик по иконке
        // в Java вызывает `select(type, id)`.
        if let Some(items) = state.active_items.as_ref() {
            let items = tab_grid_items(state.active_tab, items);
            if let Some(area) = tab_grid_rect(screen, state.active_tab) {
                draw_tab_items(
                    &mut commands,
                    area,
                    state.active_tab,
                    items,
                    &self.available,
                    CardDrawState { selected: state.selected, pointer: hud_pointer, scroll: state.tab_scroll },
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
            if let Some(rect) = worker_equal_rect(screen) {
                let texture = format!(
                    "Textures/GUI/Tabs/t-cp-{}.png",
                    state.worker_view.name()
                );
                commands.push(DrawCommand {
                    rect,
                    kind: DrawKind::Image {
                        texture,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: 0xFFFF_FFFF,
                    },
                });
            }
            if let Some(items) = state.active_items.as_ref() {
                let items = tab_grid_items(HudTab::Creatures, items);
                if let Some(area) = tab_grid_rect(screen, HudTab::Creatures) {
                    draw_tab_item_texts(
                        &mut commands,
                        area,
                        items,
                        state.worker_view,
                        state.tab_scroll,
                        &self.available,
                        hud_pointer,
                    );
                }
            }
            // The Java HUD inserts its imp panel at runtime, below the tab buttons.
            if let Some(panel) = worker_panel_rect(screen) {
                for (offset, width, texture) in [
                    (0.0, 32.0, "Textures/GUI/Tabs/t-cp-imp.png".to_string()),
                    (32.0, 64.0, "Textures/GUI/Creatures/Evil/imp-bg.png".to_string()),
                    (96.0, 32.0, format!("Textures/GUI/Tabs/t-creature_panel-{}.png",
                        state.worker_view as u32)),
                ] {
                    commands.push(DrawCommand {
                        rect: [panel[0] + offset, panel[1], width, panel[3]],
                        kind: DrawKind::Image {
                            texture,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            color: 0xFFFF_FFFF,
                        },
                    });
                }
                let worker = values.creatures.workers.as_ref();
                let counts = [
                    worker.map_or(0, |worker| worker.total),
                    worker.map_or(0, |worker| worker.idle),
                    worker.map_or(0, |worker| worker.busy),
                    worker.map_or(0, |worker| worker.fight),
                ];
                for (line, count) in counts.into_iter().enumerate() {
                    let rect = worker_label_rect(panel, line);
                    commands.push(DrawCommand {
                        rect,
                        kind: DrawKind::Text {
                            text: count.to_string(),
                            font: "Ingame18".to_string(),
                            size: 18,
                            color: 0xFFFF_FFFF,
                            halign: ok_ui::HAlign::Center,
                            valign: ok_ui::VAlign::Center,
                        },
                    });
                    if worker.is_some() {
                        push_hover_image(&mut commands, &self.available, hud_pointer, rect, HOVER_CREATURE);
                    }
                }
                for line in 0..4 {
                    push_hover_image(&mut commands, &self.available, hud_pointer,
                        worker_view_section_rect(panel, line), HOVER_WORKER_VIEW);
                }
            }
        }

        // Стрелки прокрутки вкладки (`tabScroll` `#forward`/`#back`):
        // `PagingButtons` рисует их всегда, неактивные затемнены до 100/255.
        if let Some(rect) = tab_scroll_rect(screen, state.active_tab) {
            let can_scroll = state.active_items.as_ref().is_some_and(|items| {
                let items = tab_grid_items(state.active_tab, items);
                tab_grid_rect(screen, state.active_tab)
                    .is_some_and(|area| max_scroll_for(state.active_tab, area, items.len()) > 0)
            });
            let color = if can_scroll { 0xFFFF_FFFF } else { 0xFF64_6464 };
            let half = rect[3] / 2.0;
            for (index, (texture, hover)) in [
                ("Textures/GUI/Pages/page_forward.png", HOVER_PAGE_FORWARD),
                ("Textures/GUI/Pages/page_back.png", HOVER_PAGE_BACK),
            ].into_iter().enumerate() {
                let rect = [rect[0], rect[1] + index as f32 * half, rect[2], half];
                let mut command = hud_image(rect, texture);
                if let DrawKind::Image { color: tint, .. } = &mut command.kind {
                    *tint = color;
                }
                commands.push(command);
                if can_scroll {
                    push_hover_image(&mut commands, &self.available, hud_pointer, rect, hover);
                }
            }
        }

        // The minimap's normal corner art is in map.png. GameHUD.xml
        // specifies independent hover, pressed and persistent tool frames.
        for (id, hover, active, selected) in [
            ("mapQueryButton", TEX_MAP_QUERY, None, None),
            ("tab-sell-content", TEX_SELL, None,
                (state.selected == Some(HudAction::Sell)).then_some(TEX_SELL_SELECTED)),
            ("menuButton", TEX_MENU, None, None),
            ("zoomButton", TEX_ZOOM_SELECTED, Some(TEX_ZOOM), None),
        ] {
            let Some(rect) = screen.rect(id) else { continue };
            let frame = match hud_pointer.button_frame(rect) {
                2 => active.or(Some(hover)),
                1 => Some(hover),
                _ => None,
            }.filter(|texture| self.available.contains(*texture));
            if let Some(texture) = frame {
                commands.push(hud_image(rect, texture));
            }
            if let Some(texture) = selected.filter(|texture| self.available.contains(*texture)) {
                commands.push(hud_image(rect, texture));
            }
        }
        for (id, hover) in [
            ("objectivesButton", HOVER_OBJECTIVE),
            ("objectivesCloseIcon", HOVER_FRAME),
            ("battleButton", HOVER_FRAME),
            ("callToArms", HOVER_FRAME),
        ] {
            if let Some(rect) = screen.rect(id) {
                push_hover_image(&mut commands, &self.available, hud_pointer, rect, hover);
            }
        }

        for command in &mut commands {
            command.rect = scaled_rect(command.rect, scale);
            if let DrawKind::Text { size, .. } = &mut command.kind {
                *size = (*size as f32 * scale).round().max(1.0) as u32;
            }
        }
        self.top.append(&mut commands, values, &self.fonts);
        push_hover_image(&mut commands, &self.available, pointer, self.top.heart(), HOVER_HEART);
        commands
    }

    /// Resolve after the current HUD layout. Missing, inactive or scrolled
    /// away controls don't flash another control in their place.
    pub(crate) fn flash_command(
        &self,
        state: &HudUiState,
        target: HudFlashTarget,
    ) -> Option<DrawCommand> {
        let screen = self.document.screen("hud")?;
        let physical = |id| screen.rect(id).map(|rect| scaled_rect(rect, self.scale));
        let (rect, texture) = match target {
            HudFlashTarget::Card(kind, id) => {
                let tab = match kind {
                    HudItemKind::Room => HudTab::Rooms,
                    HudItemKind::Spell => HudTab::Spells,
                    HudItemKind::Door | HudItemKind::Trap => HudTab::Workshop,
                    HudItemKind::Creature => return None,
                };
                if tab != state.active_tab || state.bottom_collapsed {
                    return None;
                }
                let items = tab_grid_items(tab, state.active_items.as_deref()?);
                let (index, item) = items.iter().enumerate()
                    .find(|(_, item)| item.id == id && item.kind == kind)?;
                card_texture(item)?;
                let area = tab_grid_rect(screen, tab)?;
                let rect = tab_item_rect(area, tab, items.len(), state.tab_scroll, index)?;
                let texture = if kind == HudItemKind::Spell && item.upgraded {
                    FLASH_HILIGHT_GOLD
                } else {
                    FLASH_HILIGHT
                };
                (scaled_rect(rect, self.scale), texture)
            }
            HudFlashTarget::CreatureTab => (physical(HudTab::Creatures.id())?, FLASH_HILIGHT),
            HudFlashTarget::Sell => (physical("tab-sell-content")?, TEX_SELL),
            HudFlashTarget::Zoom => (physical("zoomButton")?, TEX_ZOOM_SELECTED),
            HudFlashTarget::TogglePanel => (physical("toggleButton")?, FLASH_HILIGHT),
            HudFlashTarget::Gold => (self.top.gold(), FLASH_HILIGHT),
            HudFlashTarget::Mana => (self.top.mana(), FLASH_HILIGHT),
        };
        (rect[2] > 0.0 && rect[3] > 0.0 && self.available.contains(texture)).then(|| DrawCommand {
            rect,
            kind: DrawKind::Image {
                texture: texture.to_string(),
                uv: [0.0, 0.0, 1.0, 1.0],
                color: 0xFFFF_FFFF,
            },
        })
    }

    pub(crate) fn system_message_rects(&self, count: usize) -> Vec<[f32; 4]> {
        let Some(screen) = self.document.screen("hud") else { return Vec::new() };
        let Some([ox, y, ow, height]) = screen.rect("objectivesButton") else {
            return Vec::new();
        };
        // The generic XML layout over-reserves width for the control group;
        // anchor the first notification to the actual objective button instead.
        let x = HudTab::ALL.into_iter().filter_map(|tab| screen.rect(tab.id()))
            .map(|rect| rect[0] + rect[2] + 4.0).fold(ox + ow + 4.0, f32::max);
        let Some(bottom) = screen.rect("bottomPanel") else { return Vec::new() };
        let right = bottom[0] + bottom[2] - 240.0;
        message_cells(x, y, right, height, count, self.scale)
    }

    /// The HUD body consumes pointer input, including space between cards.
    pub fn cursor_over_hud(&self, x: f32, y: f32) -> bool {
        let Some(screen) = self.document.screen("hud") else { return false };
        let point_in = |rect: [f32; 4]| {
            let [left, top, width, height] = scaled_rect(rect, self.scale);
            x >= left && x < left + width && y >= top && y < top + height
        };
        self.top.blocks_world_at(x, y) || self.hit(x, y).is_some()
            || (screen.is_visible("objective") == Some(true)
                && screen.rect("objective").is_some_and(point_in))
            || screen.rect("minimapColumn").is_some_and(point_in)
            || screen.rect("bottomPanel").is_some_and(|mut rect| {
                if self.bottom_collapsed { rect[3] = 64.0; }
                point_in(rect)
            })
    }

    /// Прямоугольник живого растра миникарты (`minimapImage`) после
    /// последней раскладки `commands`.
    pub fn minimap_rect(&self) -> Option<[f32; 4]> {
        minimap_image_rect(self.document.screen("hud")?).map(|r| scaled_rect(r, self.scale))
    }

    /// Прямоугольник иконок вкладки (`tab-<tab>-content`) после раскладки.
    pub fn tab_content_rect(&self, tab: HudTab) -> Option<[f32; 4]> {
        tab_grid_rect(self.document.screen("hud")?, tab)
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
        let (x, y) = (x / self.scale, y / self.scale);
        let screen = self.document.screen("hud")?;
        let area = tab_grid_rect(screen, HudTab::Creatures)?;
        let items = tab_grid_items(HudTab::Creatures, items);
        let (_, labels) = CARD_SECTIONS.iter().find(|(mode, _)| *mode == view)?;
        let index = portrait_index_at(area, items.len(), scroll, x, y)?;
        let rect = portrait_rect(area, items.len(), scroll, index)?;
        labels.iter().enumerate().find(|(line, _)| {
            rect_contains(creature_label_rect(rect, labels.len(), *line), [x, y])
        }).and_then(|(_, label)| crate::hud::CreatureUiState::from_label(label))
    }

    /// Секция панели режима бесов под точкой (вкладка существ): режим
    /// карточек `workersAmount(<state>)` из `MyControls.xml` (четыре панели
    /// `#total/#jobs/#combat/#moods` в `#t-creature_panel`).
    pub fn worker_view_at(&self, x: f32, y: f32) -> Option<crate::hud::WorkerView> {
        let (x, y) = (x / self.scale, y / self.scale);
        let screen = self.document.screen("hud")?;
        let panel = worker_panel_rect(screen)?;
        let line = (0..4).find(|&line| {
            rect_contains(worker_view_section_rect(panel, line), [x, y])
        })?;
        Some([
            crate::hud::WorkerView::Total, crate::hud::WorkerView::Jobs,
            crate::hud::WorkerView::Fights, crate::hud::WorkerView::Moods,
        ][line])
    }

    /// Подпись бесов под точкой (`#workerTotal/#workerIdle/#workerBusy/
    /// #workerFight`): `Some(None)` у total (фильтра нет), `Some(Some(state))`
    /// у idle/busy/fight (`zoomTo(idle)` и т.п.), `None` вне подписей.
    pub fn worker_state_at(&self, x: f32, y: f32) -> Option<Option<crate::hud::CreatureUiState>> {
        let (x, y) = (x / self.scale, y / self.scale);
        let screen = self.document.screen("hud")?;
        let panel = worker_panel_rect(screen)?;
        let line = (0..4).find(|&line| rect_contains(worker_label_rect(panel, line), [x, y]))?;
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
        let (x, y) = (x / self.scale, y / self.scale);
        let screen = self.document.screen("hud")?;
        let contains = |id: &str| {
            screen.rect(id).is_some_and(|rect| {
                x >= rect[0]
                    && y >= rect[1]
                    && x <= rect[0] + rect[2]
                    && y <= rect[1] + rect[3]
            })
        };
        if let Some(target) = self.top.target_at(x * self.scale, y * self.scale) {
            return Some(target);
        }
        // Вкладка боя: у `fight`-контрола нет `HudAction`, но ПКМ по нему
        // зумит к следующей битве (`zoomToBattle`).
        if contains("battleButton") {
            return Some(TooltipTarget::Battle);
        }
        Some(match self.hit(x * self.scale, y * self.scale)? {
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
        if self.top.gold_click_at(x, y) {
            return Some(HudAction::GrabGold);
        }
        if self.top.blocks_world_at(x, y) {
            return None;
        }
        let (x, y) = (x / self.scale, y / self.scale);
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
        if active_tab == HudTab::Creatures && self.worker_state_at(x * self.scale, y * self.scale).is_some() {
            if let Some(worker) = state_items.and_then(|items| items.iter().find(|item| item.is_worker)) {
                return Some(HudAction::Item(active_tab, worker.id, worker.kind));
            }
        }
        // Hit testing uses the same body coordinates as the icon renderer.
        if let Some(rect) = tab_scroll_rect(screen, active_tab) {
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
            let items = tab_grid_items(active_tab, items);
            if let Some(area) = tab_grid_rect(screen, active_tab) {
                let index = if active_tab == HudTab::Creatures {
                    portrait_index_at(area, items.len(), scroll, x, y)
                } else {
                    tab_item_index_at(area, items.len(), scroll, x, y)
                };
                if let Some(item) = index.and_then(|index| items.get(index)).filter(|item| item.enabled) {
                    return Some(HudAction::Item(active_tab, item.id, item.kind));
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
        // Кнопки миникарты тоже могут перекрываться внутренними узлами.
        if contains("mapQueryButton") {
            return Some(HudAction::Query);
        }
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

fn minimap_image_rect(screen: &ok_ui::Screen) -> Option<[f32; 4]> {
    let [fx, fy, fw, fh] = screen.rect("minimapFrame")?;
    let [_, _, w, h] = screen.rect("minimapImage")?;
    let side = w.min(h).min(fw).min(fh);
    (side > 0.0).then_some([
        fx + (fw - side) * 0.5,
        fy + (fh - side) * 0.5,
        side,
        side,
    ])
}

fn message_cells(x: f32, y: f32, right: f32, height: f32, count: usize, scale: f32) -> Vec<[f32; 4]> {
    (0..count)
        .map(|index| [x + index as f32 * 44.0, y, 42.0, height])
        .take_while(|rect| rect[0] + rect[2] <= right)
        .map(|rect| scaled_rect(rect, scale))
        .collect()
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
    let offset_x = x - area[0];
    let visible_column = (offset_x / step) as usize;
    if offset_x - visible_column as f32 * step >= row_height {
        return None;
    }
    let column = visible_column + scroll.max(0) as usize;
    // Иконка i в ряду row имеет колонку i / rows.
    let index = column * rows + row;
    (index < count).then_some(index)
}

// XML describes a 64px button for each customTab; Nifty puts each
// tab's contents in a separate body. Anchor that body to the HUD background,
// not to the children laid out inside the Rust tab-button rectangles.
fn tab_body_rect(screen: &ok_ui::Screen) -> Option<[f32; 4]> {
    let group = screen.rect("tabs-hud")?;
    let background = screen.rect("bottomBackgroundPanel")?;
    let button = screen.rect(HudTab::Creatures.id())?;
    let x = group[0].max(background[0]) + 6.0;
    let y = (button[1] + button[3]).max(background[1]) + 4.0;
    let right = (group[0] + group[2]).min(background[0] + background[2]) - 6.0;
    let bottom = (group[1] + group[3]).min(background[1] + background[3]) - 4.0;
    (right > x && bottom > y).then_some([x, y, right - x, bottom - y])
}

fn tab_scroll_rect(screen: &ok_ui::Screen, tab: HudTab) -> Option<[f32; 4]> {
    let [x,y,w,h] = tab_body_rect(screen)?;
    let prefix = if tab == HudTab::Creatures { 132.0 } else { 0.0 };
    (w > prefix + 32.0).then_some([x + prefix, y, 32.0, h.min(128.0)])
}

fn tab_grid_rect(screen: &ok_ui::Screen, tab: HudTab) -> Option<[f32; 4]> {
    let [x,y,w,h] = tab_body_rect(screen)?;
    let prefix = if tab == HudTab::Creatures { 204.0 } else { 36.0 };
    (w > prefix).then_some([x + prefix, y, w - prefix, h.min(128.0)])
}

fn worker_equal_rect(screen: &ok_ui::Screen) -> Option<[f32; 4]> {
    let [x, y, w, h] = tab_body_rect(screen)?;
    (w >= 200.0).then_some([x + 168.0, y, 32.0, h.min(128.0)])
}

// CreaturePortraitScrollControl keeps one horizontal strip of 64×128 portraits
// (3px left margin). Other tabs continue to use FlowLayoutControl's square grid.
const PORTRAIT_MARGIN: f32 = 3.0;

fn portrait_width(area: [f32; 4]) -> f32 {
    (area[3] * 0.5).min(64.0)
}

fn portrait_slots(area: [f32; 4]) -> usize {
    (area[2] / (portrait_width(area) + PORTRAIT_MARGIN)) as usize
}

pub fn max_scroll_for(tab: HudTab, area: [f32; 4], count: usize) -> i32 {
    if tab == HudTab::Creatures {
        count.saturating_sub(portrait_slots(area).max(1)) as i32
    } else {
        tab_max_scroll(area, count)
    }
}

fn portrait_rect(area: [f32; 4], count: usize, scroll: i32, index: usize) -> Option<[f32; 4]> {
    let first = scroll.clamp(0, max_scroll_for(HudTab::Creatures, area, count)) as usize;
    let slot = index.checked_sub(first)?;
    if index >= count || slot >= portrait_slots(area) {
        return None;
    }
    let width = portrait_width(area);
    Some([area[0] + PORTRAIT_MARGIN + slot as f32 * (width + PORTRAIT_MARGIN), area[1], width, area[3]])
}

fn portrait_index_at(area: [f32; 4], count: usize, scroll: i32, x: f32, y: f32) -> Option<usize> {
    let relative_x = x - area[0];
    if relative_x < 0.0 || relative_x >= area[2] || y < area[1] || y >= area[1] + area[3] {
        return None;
    }
    let step = portrait_width(area) + PORTRAIT_MARGIN;
    let slot = (relative_x / step) as usize;
    if slot >= portrait_slots(area) || relative_x - slot as f32 * step < PORTRAIT_MARGIN {
        return None;
    }
    let first = scroll.clamp(0, max_scroll_for(HudTab::Creatures, area, count)) as usize;
    let index = first + slot;
    (index < count).then_some(index)
}

/// The imp entry stays in the HUD model for pickup/zoom, not in the normal grid.
pub(crate) fn tab_grid_items(tab: HudTab, items: &[crate::hud::HudTabItem]) -> &[crate::hud::HudTabItem] {
    if tab == HudTab::Creatures && items.first().is_some_and(|item| item.is_worker) {
        &items[1..]
    } else {
        items
    }
}

fn worker_panel_rect(screen: &ok_ui::Screen) -> Option<[f32; 4]> {
    let [x,y,w,h] = tab_body_rect(screen)?;
    (w >= 128.0).then_some([x, y, 128.0, h.min(128.0)])
}

fn worker_label_rect(panel: [f32; 4], line: usize) -> [f32; 4] {
    let quarter = panel[3] / 4.0;
    [panel[0] + 32.0, panel[1] + quarter * line as f32, 64.0, quarter]
}

fn worker_view_section_rect(panel: [f32; 4], line: usize) -> [f32; 4] {
    let quarter = panel[3] / 4.0;
    [panel[0] + 96.0, panel[1] + quarter * line as f32, 32.0, quarter]
}

fn creature_label_rect(rect: [f32; 4], count: usize, line: usize) -> [f32; 4] {
    let [x, y, w, h] = rect;
    let padding = 6.0;
    let height = (h - 2.0 * padding).max(0.0) / count as f32;
    [x + padding, y + padding + height * line as f32, (w - 2.0 * padding).max(0.0), height]
}

fn tab_item_rect(
    area: [f32; 4],
    tab: HudTab,
    count: usize,
    scroll: i32,
    index: usize,
) -> Option<[f32; 4]> {
    if tab == HudTab::Creatures {
        return portrait_rect(area, count, scroll, index);
    }
    let rows = tab_rows(area, count);
    let height = tab_row_height(area, count);
    let step = height + TAB_ICON_MARGIN;
    let row = index % rows;
    let column = index / rows;
    let x = area[0] + column as f32 * step - scroll.max(0) as f32 * step;
    (x + height > area[0] && x < area[0] + area[2])
        .then_some([x, area[1] + row as f32 * height, height, height])
}

fn card_texture(item: &crate::hud::HudTabItem) -> Option<&str> {
    item.icon.as_deref().filter(|name| !name.is_empty()).or(match item.kind {
        HudItemKind::Room => Some("gui/rooms/tba"),
        HudItemKind::Creature => Some("Logo"),
        _ => None,
    })
}

#[derive(Clone, Copy, Default)]
struct CardDrawState {
    selected: Option<HudAction>,
    pointer: HudPointer,
    scroll: i32,
}

/// Путь к заглушке иконки неизученной комнаты и к самой иконке.
fn draw_tab_items(
    commands: &mut Vec<DrawCommand>,
    area: [f32; 4],
    tab: HudTab,
    items: &[crate::hud::HudTabItem],
    available: &std::collections::HashSet<String>,
    state: CardDrawState,
) {
    for (index, item) in items.iter().enumerate() {
        let Some(rect) = tab_item_rect(area, tab, items.len(), state.scroll, index) else { continue };
        // Dynamic artwork comes from KWD, not from GameHUD.xml.
        let Some(texture) = card_texture(item) else { continue };
        let texture = texture.replace('\\', "/");
        commands.push(DrawCommand {
            rect,
            kind: DrawKind::Image {
                texture,
                uv: [0.0, 0.0, 1.0, 1.0],
                color: 0xFFFF_FFFF,
            },
        });
        if let Some(color) = item.card_shade() {
            commands.push(DrawCommand { rect, kind: DrawKind::Solid { color } });
        }
        draw_item_research(commands, rect, item);
        // Nifty: the separately selected tool stays selected while the
        // pointer hovers another card. Disabled icons aren't mouse targets.
        if item.enabled && state.selected == Some(HudAction::Item(tab, item.id, item.kind)) {
            let frame = format!("Textures/GUI/Icons/selected-{}.png", item.kind.prefix());
            if available.contains(&frame) {
                commands.push(hud_image(rect, frame));
            }
        }
        if item.enabled && item.kind != HudItemKind::Creature && state.pointer.over(area) {
            let texture = if item.kind == HudItemKind::Spell && item.upgraded {
                FLASH_HILIGHT_GOLD
            } else {
                FLASH_HILIGHT
            };
            push_hover_image(commands, available, state.pointer, rect, texture);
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
    available: &std::collections::HashSet<String>,
    pointer: HudPointer,
) {
    let Some((_, labels)) = CARD_SECTIONS.iter().find(|(mode, _)| *mode == view) else {
        return;
    };
    for (index, item) in items.iter().enumerate() {
        let Some(card) = portrait_rect(area, items.len(), scroll, index) else { continue };
        for (line, label) in labels.iter().enumerate() {
            let text = item
                .card_counts
                .as_ref()
                .and_then(|counts| counts.get(*label))
                .copied()
                .unwrap_or(0);
            let rect = creature_label_rect(card, labels.len(), line);
            commands.push(DrawCommand {
                rect,
                kind: DrawKind::Text {
                    text: text.to_string(),
                    font: "Ingame18".to_string(),
                    size: 18,
                    color: 0xFFFF_FFFF,
                    halign: ok_ui::HAlign::Center,
                    valign: ok_ui::VAlign::Center,
                },
            });
            if item.enabled {
                push_hover_image(commands, available, pointer, rect, HOVER_CREATURE);
            }
        }
    }
}

/// Java setResearchEffect/createSpellIcon/updateEntityResearch: research is a
/// coloured sector before discovery, or a masked frame when upgrading a spell.
fn draw_item_research(
    commands: &mut Vec<DrawCommand>, rect: [f32; 4], item: &crate::hud::HudTabItem,
) {
    use crate::hud::HudItemKind;
    let (Some(progress), Some(goal)) = (item.research, item.research_goal) else { return };
    if progress <= 0 || item.kind == HudItemKind::Creature || item.upgraded { return; }
    let (texture, color) = if !item.discovered {
        (None, 0x9991_1B4F)
    } else if item.kind == HudItemKind::Spell {
        (Some("GUI/Icons/Gold_Frame".to_string()), 0xFFFF_FFFF)
    } else {
        return;
    };
    // A positive progress / zero target gives a full indicator, as in Java.
    let fraction = if goal == 0 { 1.0 } else { (progress as f32 / goal as f32).clamp(0.0, 1.0) };
    if fraction > 0.0 {
        commands.push(DrawCommand { rect, kind: DrawKind::ProgressSector { fraction, texture, color } });
    }
}

fn draw_spell_recharge(
    commands: &mut Vec<DrawCommand>,
    area: [f32; 4],
    items: &[crate::hud::HudTabItem],
    recharge: &[(i16, f32)],
    scroll: i32,
) {
    if recharge.is_empty() { return; }
    let rows = tab_rows(area, items.len());
    let height = tab_row_height(area, items.len());
    let step = height + TAB_ICON_MARGIN;
    for (index, item) in items.iter().enumerate() {
        // A revoked/undiscovered book has no recharge control in createSpellIcon.
        if item.kind != crate::hud::HudItemKind::Spell || !item.discovered { continue; }
        let Some((_, left)) = recharge.iter().find(|(id, _)| *id == item.id) else { continue; };
        let fraction = left.clamp(0.0, 1.0);
        if fraction <= 0.0 { continue; }
        let x = area[0] + (index / rows) as f32 * step - scroll.max(0) as f32 * step;
        if x + height <= area[0] || x >= area[0] + area[2] { continue; }
        let y = area[1] + (index % rows) as f32 * height;
        commands.push(DrawCommand {
            rect: [x, y, height, height],
            kind: DrawKind::ProgressSector { fraction, texture: None, color: 0xB3FF_FFFF },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::{PayDayClock, TEX_PAY_DAY, TEX_PAY_DAY_RING};

    fn assets() -> HudAssets {
        let document = hud_document().expect("GameHUD.xml");
        let mut available = std::collections::HashSet::new();
        let mut names = Vec::new();
        if let Some(screen) = document.screen("hud") {
            collect_image_names(&screen.root, &mut names);
        }
        collect_raw_texture_names(&ok_ui::xml::parse_xml(GAME_HUD_XML).expect("сырой XML"), &mut names);
        names.extend(HUD_DYNAMIC_HOVER_ASSETS.iter().copied().chain([FLASH_HILIGHT_GOLD])
            .map(str::to_owned));
        available.extend(names);
        HudAssets {
            document,
            xml_layout: None,
            scale: DK2_HUD_SCALE,
            top: OriginalTopHud::new(1024.0, 1.0),
            bottom_collapsed: false,
            fonts: Vec::new(),
            available,
        }
    }

    #[test]
    fn cached_xml_preserves_dynamic_commands_geometry_and_hits() {
        let (mut cached, mut fresh) = (assets(), assets());
        let mut state = HudUiState::default();
        let mut values = HudValues::default();
        // Alternate warm frames and invalidations. Compare the *entire*
        // command stream, plus physical input for three different controls.
        for i in 0..24 {
            if (2..9).contains(&i) {
                match i {
                    2 => state.objective_visible = true,
                    3 => state.statistics_visible = true,
                    4 => state.message_box_visible = true,
                    5 => state.options_visible = true,
                    6 => state.battle_visible = true,
                    7 => state.call_to_arms_visible = true,
                    8 => state.bottom_collapsed = true,
                    _ => unreachable!(),
                }
            }
            if i == 13 { state = HudUiState::default(); }
            state.active_tab = [HudTab::Rooms, HudTab::Creatures, HudTab::Spells][i % 3];
            state.minimap_live = i % 2 == 0;
            state.minimap_yaw = i as f32 * 0.07;
            state.pointer.position = Some([20.0 + i as f32, 550.0]);
            values.gold = 1160 + i as i32;
            values.tooltip_text = Some(format!("frame {i}"));
            let (w, h) = if i >= 12 { (1366., 705.) } else { (1024., 768.) };
            fresh.xml_layout = None;
            let got = cached.commands(w, h, &values, &state);
            assert_eq!(got, fresh.commands(w, h, &values, &state), "frame {i}");
            let old = cached.xml_layout.as_ref().unwrap().1.as_ptr();
            assert_eq!(got, cached.commands(w, h, &values, &state));
            assert_eq!(old, cached.xml_layout.as_ref().unwrap().1.as_ptr());
            for (x,y) in [(15., h - 12.), (180., h - 30.), (w / 2., h / 2.)] {
                assert_eq!(cached.hit(x, y), fresh.hit(x, y));
            }
            assert_eq!(cached.minimap_rect(), fresh.minimap_rect());
            assert_eq!(cached.tab_content_rect(state.active_tab), fresh.tab_content_rect(state.active_tab));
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

    #[test]
    fn room_flash_follows_the_exact_drawn_and_clickable_card() {
        use crate::hud::HudTabItem;
        let target = HudFlashTarget::Card(HudItemKind::Room, 2);
        for (width, height) in [(1024.0, 768.0), (1366.0, 704.0)] {
            let mut assets = assets();
            let mut state = HudUiState {
                active_tab: HudTab::Rooms,
                active_items: Some(vec![
                    HudTabItem { icon: Some("other room".into()), ..HudTabItem::new(4, HudItemKind::Room) },
                    HudTabItem { icon: Some("lair".into()), ..HudTabItem::new(2, HudItemKind::Room) },
                ]),
                ..HudUiState::default()
            };
            let commands = assets.commands(width, height, &HudValues::default(), &state);
            let [x, y, w, h] = commands.iter().find(|command| {
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == "lair")
            }).unwrap().rect;
            let flash = assets.flash_command(&state, target).expect("visible room flashes");
            assert_eq!(flash.rect, [x, y, w, h]);
            assert!(image_texture(&[flash], FLASH_HILIGHT));
            assert_ne!(assets.document.screen("hud").unwrap().rect(HudTab::Rooms.id())
                .map(|rect| scaled_rect(rect, assets.scale)), Some([x, y, w, h]));
            let action = assets.hit_with_items(x + w / 2.0, y + h / 2.0, state.active_items.as_deref(),
                state.active_tab, state.tab_scroll).expect("card hit");
            assert_eq!(HudFlashTarget::acknowledged_by_primary(action, state.active_tab), Some(target));

            // A missing button never falls back to flashing the tab. An
            // offscreen card starts flashing if it becomes visible again.
            assert!(assets.flash_command(&state, HudFlashTarget::Card(HudItemKind::Room, 99)).is_none());
            state.tab_scroll = 20;
            assert!(assets.flash_command(&state, target).is_none());
            state.tab_scroll = 0;
            state.active_tab = HudTab::Spells;
            assert!(assets.flash_command(&state, target).is_none());
            state.active_tab = HudTab::Rooms;
            assert!(assets.flash_command(&state, target).is_some());
            state.bottom_collapsed = true;
            assert!(assets.flash_command(&state, target).is_none());
        }
    }

    #[test]
    fn flash_distinguishes_workshop_types_and_uses_original_misc_art() {
        use crate::hud::HudTabItem;
        let mut assets = assets();
        let mut state = HudUiState {
            active_tab: HudTab::Workshop,
            active_items: Some(vec![
                HudTabItem { icon: Some("door".into()), ..HudTabItem::new(1, HudItemKind::Door) },
                HudTabItem { icon: Some("trap".into()), ..HudTabItem::new(1, HudItemKind::Trap) },
            ]),
            ..HudUiState::default()
        };
        assets.commands(1024.0, 768.0, &HudValues::default(), &state);
        let door = assets.flash_command(&state, HudFlashTarget::Card(HudItemKind::Door, 1)).unwrap();
        let trap = assets.flash_command(&state, HudFlashTarget::Card(HudItemKind::Trap, 1)).unwrap();
        assert_ne!(door.rect, trap.rect);
        for (target, expected_art) in [
            (HudFlashTarget::Zoom, TEX_ZOOM_SELECTED),
            (HudFlashTarget::Sell, TEX_SELL),
            (HudFlashTarget::TogglePanel, FLASH_HILIGHT),
            (HudFlashTarget::CreatureTab, FLASH_HILIGHT),
            (HudFlashTarget::Gold, FLASH_HILIGHT),
            (HudFlashTarget::Mana, FLASH_HILIGHT),
        ] {
            assert!(image_texture(&[assets.flash_command(&state, target).unwrap()], expected_art));
        }
        assert_eq!(assets.flash_command(&state, HudFlashTarget::Gold).unwrap().rect, assets.top.gold());
        assert_eq!(assets.flash_command(&state, HudFlashTarget::Mana).unwrap().rect, assets.top.mana());
        assert_eq!(HudFlashTarget::acknowledged_by_primary(HudAction::Tab(HudTab::Rooms), HudTab::Spells), None);
        assert_eq!(HudFlashTarget::acknowledged_by_primary(HudAction::Tab(HudTab::Creatures), HudTab::Rooms),
            Some(HudFlashTarget::CreatureTab));

        assets.available.insert(FLASH_HILIGHT_GOLD.to_string());
        state.active_tab = HudTab::Spells;
        state.active_items = Some(vec![HudTabItem {
            icon: Some("upgrade".into()), upgraded: true, ..HudTabItem::new(9, HudItemKind::Spell)
        }]);
        let flash = assets.flash_command(&state, HudFlashTarget::Card(HudItemKind::Spell, 9)).unwrap();
        assert!(image_texture(&[flash], FLASH_HILIGHT_GOLD));
    }

    /// Активная вкладка меняет текстуру (`selected-*`), а `hit` возвращает
    /// id вкладки при высоте кнопки 64 px.
    #[test]
    fn live_research_distinguishes_discovery_upgrade_and_revocation() {
        use crate::hud::{HudItemKind, HudTabItem};
        let rect = [10.0, 20.0, 64.0, 64.0];
        let mut cmd = Vec::new();
        for kind in [HudItemKind::Room, HudItemKind::Door, HudItemKind::Trap, HudItemKind::Spell] {
            let mut item = HudTabItem { id: 7, kind, discovered: false, enabled: false,
                research: Some(25), research_goal: Some(100), ..Default::default() };
            draw_item_research(&mut cmd, rect, &item);
            assert_eq!(cmd.pop(), Some(DrawCommand { rect, kind: DrawKind::ProgressSector {
                fraction: 0.25, color: 0x9991_1B4F, texture: None,
            }}));
            if kind == HudItemKind::Spell {
                // Book is gone, but a last-cast timestamp can legitimately remain.
                draw_spell_recharge(&mut cmd, rect, std::slice::from_ref(&item), &[(7, 0.5)], 0);
                assert!(cmd.is_empty());
            }
            item.discovered = true;
            item.enabled = true;
            draw_item_research(&mut cmd, rect, &item);
            if kind == HudItemKind::Spell {
                assert!(matches!(cmd.pop().unwrap().kind, DrawKind::ProgressSector {
                    texture: Some(name), fraction, .. } if name == "GUI/Icons/Gold_Frame" && fraction == 0.25));
                draw_spell_recharge(&mut cmd, rect, std::slice::from_ref(&item), &[(7, 0.5)], 0);
                assert!(matches!(cmd.pop().unwrap().kind, DrawKind::ProgressSector {
                    texture: None, fraction, color: 0xB3FF_FFFF } if fraction == 0.5));
                item.upgraded = true;
                draw_item_research(&mut cmd, rect, &item);
            }
            assert!(cmd.is_empty());
        }
    }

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
            assets.hit((rect[0] + 32.0) * assets.scale, (rect[1] + 32.0) * assets.scale),
            Some(HudAction::Tab(HudTab::Rooms))
        );
    }

    #[test]
    fn dynamic_room_and_creature_icons_draw_and_can_be_clicked_without_xml_assets() {
        use crate::hud::{HudItemKind, HudTabItem};

        for (tab, kind, id, src, expected) in [
            (HudTab::Rooms, HudItemKind::Room, 2, r"gui\rooms\lair", "gui/rooms/lair"),
            (HudTab::Creatures, HudItemKind::Creature, 7, r"gui\portraits\goblin", "gui/portraits/goblin"),
        ] {
            let mut assets = assets();
            assert!(!assets.available.contains(expected), "the XML does not declare this icon");
            let items = vec![HudTabItem {
                id,
                kind,
                icon: Some(src.into()),
                enabled: true,
                affordable: true,
                discovered: true,
                ..HudTabItem::default()
            }];
            let state = HudUiState {
                active_tab: tab,
                active_items: Some(items.clone()),
                ..HudUiState::default()
            };
            let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &state);
            let icon = commands.iter().find(|command|
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == expected)
            ).expect("the UI renderer must get the dynamic texture name");
            let [x, y, width, height] = icon.rect;
            assert!(width > 0.0 && height > 0.0);
            assert_eq!(
                assets.hit_with_items(x + width / 2.0, y + height / 2.0, Some(&items), tab, 0),
                Some(HudAction::Item(tab, id, kind)),
            );
        }
    }

    #[test]
    fn imp_panel_uses_live_counts_clickable_labels_and_separate_portrait_below_tabs() {
        use crate::hud::{CreatureUiState, HudCreatures, HudItemKind, HudTabItem, WorkerAmount, WorkerView};

        for (width, height) in [(1024.0, 768.0), (1366.0, 704.0)] {
            let mut assets = assets();
            let worker_icon = "gui/portraits/imp";
            let items = vec![
                HudTabItem {
                    id: 20, kind: HudItemKind::Creature, is_worker: true,
                    icon: Some(worker_icon.into()), ..HudTabItem::default()
                },
                HudTabItem {
                    id: 7, kind: HudItemKind::Creature, icon: Some("gui/portraits/goblin".into()),
                    discovered: true, enabled: true, affordable: true, ..HudTabItem::default()
                },
            ];
            let state = HudUiState { active_items: Some(items.clone()), ..HudUiState::default() };
            let values = HudValues {
                creatures: HudCreatures {
                    workers: Some(WorkerAmount {
                        creature_id: 20, total: 4, idle: 1, busy: 3, fight: 0,
                        ..WorkerAmount::default()
                    }),
                    ..HudCreatures::default()
                },
                ..HudValues::default()
            };
            let commands = assets.commands(width, height, &values, &state);
            assert!(image_texture(&commands, "Textures/GUI/Tabs/t-cp-imp.png"));
            assert!(image_texture(&commands, "Textures/GUI/Creatures/Evil/imp-bg.png"));
            assert!(image_texture(&commands, "gui/portraits/goblin"));
            assert!(!image_texture(&commands, worker_icon), "imps only use the separate panel");
            let screen = assets.document.screen("hud").unwrap();
            let panel = worker_panel_rect(screen).expect("worker panel");
            let tab = screen.rect(HudTab::Creatures.id()).unwrap();
            let cards = tab_grid_rect(screen, HudTab::Creatures).unwrap();
            assert!(panel[1] >= tab[1] + tab[3]);
            assert!(panel[0] + panel[2] <= cards[0]);
            for (line, (count, filter)) in [
                ("4", None), ("1", Some(CreatureUiState::Idle)),
                ("3", Some(CreatureUiState::Busy)), ("0", Some(CreatureUiState::Fight)),
            ].into_iter().enumerate() {
                let rect = scaled_rect(worker_label_rect(panel, line), assets.scale);
                let x = rect[0] + rect[2] / 2.0;
                let y = rect[1] + rect[3] / 2.0;
                assert!(commands.iter().any(|cmd| cmd.rect == rect
                    && matches!(&cmd.kind, DrawKind::Text { text, .. } if text == count)));
                assert_eq!(assets.worker_state_at(x, y), Some(filter));
                assert_eq!(assets.hit_with_items(x, y, Some(&items), HudTab::Creatures, 0),
                    Some(HudAction::Item(HudTab::Creatures, 20, HudItemKind::Creature)));
            }
            assert_eq!(assets.worker_view_at((panel[0] + 112.0) * assets.scale, (panel[1] + 0.4 * panel[3]) * assets.scale),
                Some(WorkerView::Jobs));
        }
    }

    #[test]
    fn portraits_show_only_whole_slots_scroll_one_at_a_time_and_share_hit_geometry() {
        use crate::hud::{HudItemKind, HudTabItem, WorkerView};
        let area = [30.0, 100.0, 167.0, 128.0];
        let items: Vec<_> = (1..=4).map(|id| HudTabItem {
            id, kind: HudItemKind::Creature, icon: Some(format!("portrait{id}")),
            ..HudTabItem::default()
        }).collect();
        assert_eq!(max_scroll_for(HudTab::Creatures, area, items.len()), 2);
        let mut commands = Vec::new();
        draw_tab_items(&mut commands, area, HudTab::Creatures, &items, &Default::default(), CardDrawState { scroll: 1, ..CardDrawState::default() });
        draw_tab_item_texts(&mut commands, area, &items, WorkerView::Total, 1, &Default::default(), HudPointer::default());
        for (index, x) in [(1, 33.0), (2, 100.0)] {
            let rect = portrait_rect(area, items.len(), 1, index).unwrap();
            assert_eq!(rect, [x, 100.0, 64.0, 128.0]);
            assert!(commands.iter().any(|c| c.rect == rect && matches!(&c.kind,
                DrawKind::Image { texture, .. } if texture == &format!("portrait{}", index + 1))));
            assert!(commands.iter().any(|c| c.rect == [x + 6.0, 106.0, 52.0, 116.0]
                && matches!(&c.kind, DrawKind::Text { .. })));
            assert_eq!(portrait_index_at(area, items.len(), 1, x + 32.0, 200.0), Some(index));
        }
        assert_eq!(portrait_index_at(area, 4, 1, 98.0, 160.0), None); // 3px margin
        assert_eq!(portrait_index_at(area, 4, 1, 170.0, 160.0), None); // clipped partial slot
        assert!(!image_texture(&commands, "portrait1"));
        assert!(!image_texture(&commands, "portrait4"));
        assert_eq!(portrait_index_at(area, 4, 50, 65.0, 160.0), Some(2)); // clamps after resize/removal
    }

    #[test]
    fn worker_equal_mode_and_arrows_render_in_body_without_static_xml_texture_list() {
        use crate::hud::WorkerView;
        let mut assets = assets();
        assets.available.clear();
        for view in [WorkerView::Total, WorkerView::Jobs, WorkerView::Fights, WorkerView::Moods] {
            let state = HudUiState { worker_view: view, ..HudUiState::default() };
            let commands = assets.commands(1366.0, 704.0, &HudValues::default(), &state);
            let screen = assets.document.screen("hud").unwrap();
            let equal = worker_equal_rect(screen).unwrap();
            let scroll = tab_scroll_rect(screen, HudTab::Creatures).unwrap();
            let grid = tab_grid_rect(screen, HudTab::Creatures).unwrap();
            let tex = format!("Textures/GUI/Tabs/t-cp-{}.png", view.name());
            assert!(commands.iter().any(|c| c.rect == scaled_rect(equal, assets.scale) && matches!(&c.kind,
                DrawKind::Image { texture, .. } if texture == &tex)));
            assert!(image_texture(&commands, "Textures/GUI/Pages/page_forward.png"));
            assert_eq!(scroll[1], equal[1]);
            assert!(scroll[0] + scroll[2] <= equal[0] && equal[0] + equal[2] <= grid[0]);
        }
    }

    #[test]
    fn unknown_room_icon_uses_the_original_tba_resource_name() {
        use crate::hud::HudTabItem;

        let mut commands = Vec::new();
        draw_tab_items(
            &mut commands, [0.0, 0.0, 128.0, 128.0], HudTab::Rooms, &[HudTabItem::default()],
            &std::collections::HashSet::new(), CardDrawState::default(),
        );
        assert!(image_texture(&commands, "gui/rooms/tba"));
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
                matches!(&command.kind, DrawKind::Image { texture, .. } if texture == TEX_PAY_DAY_RING)
            })
            .collect();
        assert!(!ring.is_empty(), "ring is drawn under the coin");
        let rect = commands[coin].rect;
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
            assets.hit((menu[0] + 32.0) * assets.scale, (menu[1] + 8.0) * assets.scale),
            Some(HudAction::PauseMenu)
        );
        let zoom = screen.rect("zoomButton").expect("zoom");
        assert_eq!(
            assets.hit((zoom[0] + 32.0) * assets.scale, (zoom[1] + 8.0) * assets.scale),
            Some(HudAction::Zoom)
        );
        let sell = screen.rect("tab-sell-content").expect("sell");
        assert_eq!(
            assets.hit((sell[0] + 32.0) * assets.scale, (sell[1] + 32.0) * assets.scale),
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
        assert_eq!(rect[2], 180.0 * assets.scale);
        assert_eq!(rect[3], 180.0 * assets.scale);
    }

    #[test]
    fn original_minimap_crop_fills_the_frame_and_matches_corner_hits() {
        let mut assets = assets();
        for (w, h, bottom) in [(1024.0, 768.0, 760.0), (1366.0, 705.0, 697.0)] {
            let screen = assets.document.screen_mut("hud").unwrap();
            install_minimap_frame(screen, 128, 128);
            let commands = assets.commands(w, h, &HudValues::default(), &HudUiState::default());
            let frame = commands.iter().find(|c|
                matches!(&c.kind, DrawKind::Image { texture, .. } if texture == TEX_MAP)).unwrap();
            let DrawKind::Image { uv, .. } = &frame.kind else { unreachable!() };
            assert_eq!(*uv, [0.0, 0.0, 112.0 / 128.0, 110.0 / 128.0]);
            assert!((frame.rect[0] - 8.0).abs() < 0.01);
            assert!((frame.rect[0] + frame.rect[2] - 187.2).abs() < 0.01);
            assert!((frame.rect[1] + frame.rect[3] - bottom).abs() < 0.01);
            assert_eq!(assets.hit(frame.rect[0] + frame.rect[2] - 12.0, frame.rect[1] + 12.0),
                Some(HudAction::Sell));
            assert_eq!(assets.hit(frame.rect[0] + frame.rect[2] - 12.0, bottom - 12.0),
                Some(HudAction::Zoom));
        }
    }

    #[test]
    fn dk2_bottom_strip_and_message_buttons_match_reference_anchors_after_resize() {
        let mut assets = assets();
        for (width, height) in [(1024.0, 768.0), (1366.0, 705.0), (640.0, 480.0)] {
            let state = HudUiState { minimap_live: true, ..HudUiState::default() };
            let commands = assets.commands(width, height, &HudValues::default(), &state);
            let screen = assets.document.screen("hud").unwrap();
            let physical = |id| scaled_rect(screen.rect(id).unwrap(), assets.scale);
            let [map_x, map_y, map_w, map_h] = assets.minimap_rect().unwrap();
            let rooms = physical(HudTab::Rooms.id());
            let spells = physical(HudTab::Spells.id());
            let creatures = physical(HudTab::Creatures.id());
            let objective = physical("objectivesButton");
            let visible = assets.system_message_rects(100);
            let first = visible[0];
            let last = visible.last().unwrap();
            assert!(map_x + map_w <= creatures[0]);
            assert!(map_y >= creatures[1] && map_y + map_h <= height);
            assert!(first[0] >= objective[0] + objective[2] - 0.01);
            assert!(first[0] > spells[0] + spells[2]);
            assert!(last[0] + last[2] <= width - 240.0 * assets.scale + 0.01);
            assert_eq!(assets.hit(rooms[0] + rooms[2] / 2.0, rooms[1] + rooms[3] / 2.0),
                Some(HudAction::Tab(HudTab::Rooms)));
            assert_eq!(assets.hit(first[0] + first[2] / 2.0, first[1] + first[3] / 2.0), None);
            assert!(image_texture(&commands, "Textures/GUI/Map/north.png"));
            assert!(image_texture(&commands, "Textures/GUI/Spells/reaper_talisman-00.png"));
            if width == 1024.0 {
                for (actual, expected) in [
                    (creatures[0], 187.2), (creatures[1], 584.0), (creatures[2], 51.2),
                    (objective[0], 444.8), (first[0], 480.0), (first[1], 584.0),
                ] {
                    assert!((actual - expected).abs() < 0.6, "{actual} vs {expected}");
                }
            }
        }
    }

    #[test]
    fn collapsing_card_panel_keeps_map_and_messages_without_capturing_world_below() {
        let mut assets = assets();
        let state = HudUiState { minimap_live: true, ..HudUiState::default() };
        assets.commands(1024.0, 768.0, &HudValues::default(), &state);
        let map = assets.minimap_rect();
        let message = assets.system_message_rects(1);
        let state = HudUiState { bottom_collapsed: true, ..state };
        let commands = assets.commands(1024.0, 768.0, &HudValues::default(), &state);
        assert_eq!(assets.minimap_rect(), map);
        assert_eq!(assets.system_message_rects(1), message);
        assert!(!assets.cursor_over_hud(500.0, 700.0));
        assert!(!image_texture(&commands, "Textures/GUI/Tabs/t-cp-imp.png"));
    }

    fn pointer_at([x, y, w, h]: [f32; 4]) -> HudPointer {
        HudPointer { position: Some([x + w / 2.0, y + h / 2.0]), pressed: false }
    }

    fn texture_rect(commands: &[DrawCommand], name: &str) -> [f32; 4] {
        commands.iter().find(|command| {
            matches!(&command.kind, DrawKind::Image { texture, .. } if texture == name)
        }).expect(name).rect
    }

    #[test]
    fn minimap_buttons_use_the_xml_hover_and_click_frames_only_at_the_pointer() {
        let mut assets = assets();
        let mut state = HudUiState::default();
        let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &state);
        for base in [TEX_MAP_QUERY, TEX_SELL, TEX_MENU, TEX_ZOOM] {
            assert!(!image_texture(&commands, base), "corner artwork is in the map border");
        }
        for (id, hovered) in [
            ("mapQueryButton", TEX_MAP_QUERY), ("tab-sell-content", TEX_SELL),
            ("menuButton", TEX_MENU), ("zoomButton", TEX_ZOOM_SELECTED),
        ] {
            let rect = scaled_rect(assets.document.screen("hud").unwrap().rect(id).unwrap(), assets.scale);
            state.pointer = pointer_at(rect);
            let commands = assets.commands(1280.0, 720.0, &HudValues::default(), &state);
            assert_eq!(texture_rect(&commands, hovered), rect);
        }
        state.pointer.pressed = true;
        let pressed = assets.commands(1280.0, 720.0, &HudValues::default(), &state);
        assert!(image_texture(&pressed, TEX_ZOOM));
        assert!(!image_texture(&pressed, TEX_ZOOM_SELECTED));
        state.pointer = HudPointer::default();
        state.selected = Some(HudAction::Sell);
        let selected = assets.commands(1280.0, 720.0, &HudValues::default(), &state);
        assert!(image_texture(&selected, TEX_SELL_SELECTED));
        assert!(!image_texture(&selected, TEX_ZOOM_SELECTED));
    }

    #[test]
    fn hover_uses_the_card_kind_and_id_separately_from_selection() {
        use crate::hud::HudTabItem;
        let area = [30.0, 100.0, 210.0, 64.0];
        let items = [
            HudTabItem { icon: Some("door".into()), ..HudTabItem::new(1, HudItemKind::Door) },
            HudTabItem { icon: Some("trap".into()), ..HudTabItem::new(1, HudItemKind::Trap) },
            HudTabItem { icon: Some("disabled".into()), enabled: false, ..HudTabItem::new(2, HudItemKind::Trap) },
        ];
        let available = [FLASH_HILIGHT, "Textures/GUI/Icons/selected-door.png"].into_iter()
            .map(str::to_owned).collect();
        let mut commands = Vec::new();
        let mut state = CardDrawState {
            selected: Some(HudAction::Item(HudTab::Workshop, 1, HudItemKind::Door)),
            pointer: pointer_at(tab_item_rect(area, HudTab::Workshop, 3, 0, 1).unwrap()),
            ..CardDrawState::default()
        };
        draw_tab_items(&mut commands, area, HudTab::Workshop, &items, &available, state);
        assert_eq!(texture_rect(&commands, FLASH_HILIGHT), texture_rect(&commands, "trap"));
        assert_eq!(texture_rect(&commands, "Textures/GUI/Icons/selected-door.png"),
                   texture_rect(&commands, "door"));
        state.pointer = pointer_at(tab_item_rect(area, HudTab::Workshop, 3, 0, 2).unwrap());
        commands.clear();
        draw_tab_items(&mut commands, area, HudTab::Workshop, &items, &available, state);
        assert!(!image_texture(&commands, FLASH_HILIGHT));
        assert!(!commands.iter().any(|c| c.rect == texture_rect(&commands, "disabled")
            && matches!(c.kind, DrawKind::Solid { .. })));
    }

    #[test]
    fn workshop_hud_cards_dim_only_without_workshop_and_still_take_clicks() {
        use ok_game::keeper_cards_snapshot::{KeeperCardsSnapshot, ResearchCardFacts};
        use crate::hud::hud_items_from_snapshot;
        let mut cards = KeeperCardsSnapshot {
            doors: vec![ResearchCardFacts { id: 1, discovered: true, affordable: false, ..Default::default() }],
            traps: vec![ResearchCardFacts { id: 2, discovered: false, affordable: false, ..Default::default() }],
            ..Default::default()
        };
        let mut kwd = ok_assets::kwd::KwdFile::default();
        kwd.doors = Some([(1, ok_assets::kwd::catalog2::Door {
            door_id: 1,
            gui_icon: Some(ok_assets::kwd::art::ArtResource {
                name: "known_door".into(), flags: 0, type_raw: 0, r#type: None,
                sometimes_one: 0, start_af: None, end_af: None, unknown_n: None,
                data: ok_assets::kwd::art::ArtResourceData::None,
            }),
            ..Default::default()
        })].into());
        let mut assets = assets();
        for has_workshop in [true, false, true] {
            cards.has_workshop = has_workshop;
            let state = HudUiState {
                active_tab: HudTab::Workshop,
                active_items: Some(hud_items_from_snapshot(&kwd, &cards, HudTab::Workshop)),
                ..Default::default()
            };
            let commands = assets.commands(1024.0, 768.0, &HudValues::default(), &state);
            let tinted = |rect| commands.iter().any(|c| c.rect == rect && matches!(c.kind,
                DrawKind::Solid { color: 0x8000_0000 | 0xAA00_0000 }));
            let door = texture_rect(&commands, "known_door");
            let unknown = texture_rect(&commands, "gui/traps/w-tba");
            assert_eq!(tinted(door), !has_workshop);
            assert!(!tinted(unknown), "disabled card uses authored TBA art");
            let click = |[x, y, w, h]: [f32; 4]| assets.hit_with_items(x + w / 2.0, y + h / 2.0,
                state.active_items.as_deref(), HudTab::Workshop, 0);
            assert_eq!(click(door), Some(HudAction::Item(HudTab::Workshop, 1, HudItemKind::Door)));
            assert_eq!(click(unknown), None);
        }
    }

    #[test]
    fn creature_rows_modes_and_paging_hover_use_their_own_control_rectangles() {
        use crate::hud::{CreatureUiState, HudCreatures, HudTabItem, WorkerAmount, WorkerView};
        let mut assets = assets();
        let values = HudValues {
            creatures: HudCreatures { workers: Some(WorkerAmount::default()), ..Default::default() },
            ..Default::default()
        };
        let mut state = HudUiState {
            worker_view: WorkerView::Jobs,
            active_items: Some(vec![HudTabItem::new(1, HudItemKind::Creature)]),
            ..Default::default()
        };
        assets.commands(1024.0, 768.0, &values, &state);
        let screen = assets.document.screen("hud").unwrap();
        let imp_panel = worker_panel_rect(screen).unwrap();
        let area = tab_grid_rect(screen, HudTab::Creatures).unwrap();
        let [x, y, w, h] = tab_scroll_rect(screen, HudTab::Creatures).unwrap();
        let scale = assets.scale;
        let card = portrait_rect(area, 1, 0, 0).unwrap();
        for (rect, art) in [
            (worker_label_rect(imp_panel, 2), HOVER_CREATURE),
            (worker_view_section_rect(imp_panel, 2), HOVER_WORKER_VIEW),
            (creature_label_rect(card, 4, 0), HOVER_CREATURE),
        ] {
            let rect = scaled_rect(rect, scale);
            state.pointer = pointer_at(rect);
            let commands = assets.commands(1024.0, 768.0, &values, &state);
            assert_eq!(texture_rect(&commands, art), rect);
        }
        let [px, py] = state.pointer.position.unwrap();
        assert_eq!(assets.card_state_at(px, py, state.active_items.as_deref().unwrap(),
                                       WorkerView::Jobs, 0), Some(CreatureUiState::Idle));
        let forward = scaled_rect([x, y, w, h / 2.0], scale);
        state.pointer = pointer_at(forward);
        let disabled = assets.commands(1024.0, 768.0, &values, &state);
        assert!(!image_texture(&disabled, HOVER_PAGE_FORWARD));
        state.active_items = Some((1..80).map(|id| HudTabItem::new(id, HudItemKind::Creature)).collect());
        let enabled = assets.commands(1024.0, 768.0, &values, &state);
        assert_eq!(texture_rect(&enabled, HOVER_PAGE_FORWARD), forward);
        let back = scaled_rect([x, y + h / 2.0, w, h / 2.0], scale);
        state.pointer = pointer_at(back);
        let enabled = assets.commands(1024.0, 768.0, &values, &state);
        assert_eq!(texture_rect(&enabled, HOVER_PAGE_BACK), back);
    }

    #[test]
    fn objectives_overlay_keeps_hud_ready_and_consumes_clicks_only_when_open() {
        use ok_game::hover_tooltip::MainTexts;
        let mut assets = assets();
        let mut state = HudUiState::default();
        let values = HudValues::default();
        let headings = MainTexts::new([(1408, "Primary".into()), (1409, "Secondary".into()),
            (11, "Close objective".into())].into());
        assets.set_objective_texts(&["Main task".into(), "".into(),
            "Find the portal".into(), "".into()], &headings);
        for (width, height) in [(1024.0, 768.0), (1366.0, 705.0)] {
            assert!(!state.options_visible);
            let closed = assets.commands(width, height, &values, &state);
            let text = |c: &DrawCommand, label| matches!(&c.kind, DrawKind::Text { text, .. } if text == label);
            assert!(!closed.iter().any(|c| text(c, "Main task")));
            let icon = scaled_rect(assets.document.screen("hud").unwrap().rect("objectivesButton").unwrap(), assets.scale);
            let center = |[x, y, w, h]: [f32; 4]| [x + w / 2.0, y + h / 2.0];
            let [x, y] = center(icon);
            assert_eq!(assets.hit(x, y), Some(HudAction::Objective));
            state.toggle_objective();
            assert!(!state.options_visible, "goals do not open pause");
            let opened = assets.commands(width, height, &values, &state);
            for label in ["Primary", "Main task", "Secondary", "Find the portal", "Close objective"] {
                let r = opened.iter().find(|c| text(c, label)).unwrap_or_else(|| panic!("missing {label}")).rect;
                assert!(r[2] > 0.0 && r[3] > 0.0, "{label}: {r:?}");
            }
            let screen = assets.document.screen("hud").unwrap();
            let [px, py] = center(scaled_rect(screen.rect("objective").unwrap(), assets.scale));
            assert!(assets.cursor_over_hud(px, py), "world clicks must not reach under the overlay");
            let [cx, cy] = center(scaled_rect(screen.rect("objectivesClose").unwrap(), assets.scale));
            assert_eq!(assets.hit(cx, cy), Some(HudAction::Objective));
            assert_eq!(assets.hit(x, y), Some(HudAction::Objective), "HUD toggle is still reachable");
            state.toggle_objective();
            assets.commands(width, height, &values, &state);
            assert!(!assets.cursor_over_hud(px, py), "closing restores world input");
        }
    }

    #[test]
    fn heart_objective_inactive_tabs_battle_and_banner_use_java_overlay_art() {
        let mut assets = assets();
        let mut state = HudUiState { battle_visible: true, call_to_arms_visible: true, ..Default::default() };
        assets.commands(1366.0, 704.0, &HudValues::default(), &state);
        for (id, art) in [
            ("objectivesButton", HOVER_OBJECTIVE), ("tab-room", HOVER_FRAME),
            ("battleButton", HOVER_FRAME), ("callToArms", HOVER_FRAME),
        ] {
            let rect = scaled_rect(assets.document.screen("hud").unwrap().rect(id).expect(id), assets.scale);
            state.pointer = pointer_at(rect);
            let commands = assets.commands(1366.0, 704.0, &HudValues::default(), &state);
            assert_eq!(texture_rect(&commands, art), rect, "{id}");
        }
        let heart = assets.top.heart();
        state.pointer = pointer_at(heart);
        let commands = assets.commands(1366.0, 704.0, &HudValues::default(), &state);
        assert_eq!(texture_rect(&commands, HOVER_HEART), heart);
        state.options_visible = true;
        let commands = assets.commands(1366.0, 704.0, &HudValues::default(), &state);
        assert!(!image_texture(&commands, HOVER_HEART));
    }
}


#[cfg(test)]
#[test]
fn possession_hud_uses_portrait_ability_and_focus_from_java_screen() {
    let mut assets = HudAssets {
        document: hud_document().unwrap(),
        xml_layout: None,
        scale: DK2_HUD_SCALE,
        top: OriginalTopHud::new(1024.0, 1.0),
        bottom_collapsed: false,
        fonts: Vec::new(),
        available: Default::default(),
    };
    let creature = ok_assets::kwd::creatures::Creature {
        creature_id: 12,
        first_person_special_ability1: 3,
        ..Default::default()
    };
    let draw = assets.possession_commands(
        1024.0, 768.0, &HudValues::default(),
        PossessionHud {
            creature: &creature,
            focus: "creature-ability_1",
            reveal_filter: true,
            health_fraction: 0.5,
            minimap_live: true,
        },
    );
    let has_texture = |name: &str| draw.iter().any(|cmd| {
        matches!(&cmd.kind, DrawKind::Image { texture, .. } if texture == name)
    });
    assert!(has_texture("Textures/GUI/Filters/F-FireFly.png"));
    assert!(has_texture("Textures/GUI/Icons/1st-person/bat-mode.png"));
    assert!(has_texture("Textures/GUI/Icons/selected-creature.png"));
    assert!(has_texture(LIVE_TEXTURE_NAME));
    assert!(!has_texture(TEX_MAP));
}
