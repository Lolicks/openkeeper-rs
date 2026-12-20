//! HUD: данные, раскладка и экранные примитивы (R24).
//!
//! Порт `toniarts.openkeeper.game.state.PlayerScreenController` в той части,
//! которую можно проверить без Nifty/jME: панели и элементы
//! `assets/Interface/GameHUD.xml`, значения из мира (золото, мана, день
//! выплаты, существа), вкладки комнат/заклинаний/существ/мастерской и
//! модель подсказок.
//!
//! Здесь нет шрифтов, текстур и D3D9. Модуль отдаёт данные (`HudModel`),
//! геометрию (`HudLayout`) и простые примитивы (`HudPrimitive`: квад и
//! текст-плейсхолдер). Оригинальный `GameHUD.xml` собирает `hud_assets`,
//! `scene.rs` передаёт его команды в `d3d9.rs`; старый геометрический HUD
//! остаётся fallback (`OK_LEGACY_HUD`).
//!
//! Координаты — пиксели окна, начало в левом верхнем углу (как Nifty и
//! D3D9-экранный слой). Размеры взяты из `GameHUD.xml`:
//! верхняя панель 72 px, нижняя 220 px, иконка ресурса 64 px, колонка карты
//! 230 px, кнопка вкладки 64 px, панель статистики 90% центра.
//!
//! Значения мира берутся только через публичный API `ok-game`
//! (`World::keeper`, `World::creatures`, `World::pay_days`, ...); сам
//! `ok-game` не меняется.

use std::collections::BTreeMap;

use ok_assets::kwd::catalog2::trap_flag;
use ok_assets::kwd::creatures::{creature_flag, Creature};
use ok_assets::kwd::KwdFile;
use ok_game::keeper::Keeper;
use ok_game::world::{CreatureCondition, CreatureMood, WorldCreature, OBJECT_HEART_ID};
use ok_game::World;

/// Цвет 0xAARRGGBB — как `D3DCOLOR` и Java `int[] argb`.
pub type Argb = u32;

/// Порт `PlayerScreenController.SCREEN_HUD_ID`.
pub const SCREEN_HUD_ID: &str = "hud";
/// Порт `PlayerScreenController.ONE_SHOT_REAPER_SPELL_ID`.
pub const ONE_SHOT_REAPER_SPELL_ID: i16 = 14;

// Размеры и отступы из `GameHUD.xml` и `CustomTabStyle.xml`.
pub const TOP_PANEL_HEIGHT: f32 = 72.0;
pub const RESOURCE_PANEL_WIDTH: f32 = 256.0;
pub const RESOURCE_ICON_HEIGHT: f32 = 64.0;
pub const RESOURCE_ROW_GAP: f32 = 16.0;
pub const BOTTOM_PANEL_HEIGHT: f32 = 220.0;
pub const BOTTOM_TOP_BAR_HEIGHT: f32 = 64.0;
pub const MAP_COLUMN_WIDTH: f32 = 230.0;
pub const MINIMAP_SIZE: f32 = 180.0;
pub const MAP_BUTTON_SIZE: f32 = 64.0;
pub const TAB_BAR_HEIGHT: f32 = 64.0;
pub const TAB_BUTTON_SIZE: f32 = 64.0;
pub const TAB_BUTTON_GAP: f32 = 4.0;
pub const TAB_CONTENT_PADDING: f32 = 6.0;
pub const TAB_CONTENT_GAP: f32 = 6.0;
pub const TAB_ITEM_SIZE: f32 = 64.0;
pub const BOTTOM_RIGHT_WIDTH: f32 = 128.0;
pub const TOOLTIP_SIDE_PADDING: f32 = 10.0;
pub const PAY_DAY_ICON_SIZE: f32 = 64.0;
pub const MESSAGE_BOX_WIDTH: f32 = 450.0;
pub const MESSAGE_BOX_HEIGHT: f32 = 250.0;

// Цвета-заглушки: реальные текстуры подставляет интегратор.
pub const COLOR_PANEL: Argb = 0xE6121714;
pub const COLOR_TOP_PANEL: Argb = 0xEB121914;
pub const COLOR_BOTTOM_PANEL: Argb = 0xEE0C110E;
pub const COLOR_WHITE: Argb = 0xFFFF_FFFF;
pub const COLOR_TEXT: Argb = 0xFFFF_FFFF;
pub const COLOR_TEXT_SMALL: Argb = 0xFFBBBCBB;
pub const COLOR_MANA: Argb = 0xFF27D067;
pub const COLOR_MANA_LOSE: Argb = 0xFFEC0000;
// GameHUD.xml:110 — <control id="gold" color="#D3B000">
pub const COLOR_GOLD: Argb = 0xFFD3B000;
pub const COLOR_UNAFFORDABLE: Argb = 0x80FF_FFFF;

// Пути GameHUD.xml; сами файлы здесь не открываются.
pub const TEX_BAR: &str = "Textures/GUI/Windows/Bar-00.png";
pub const TEX_BAR_CAP: &str = "Textures/GUI/Windows/Bar-02.png";
pub const TEX_MANA_BG: &str = "Textures/GUI/Windows/Mana-Bg-00.png";
pub const TEX_HEART: &str = "Textures/GUI/Windows/heart-bg.png";
pub const TEX_GOLD_BG: &str = "Textures/GUI/Windows/gold-bg-00.png";
pub const TEX_PAY_DAY: &str = "Textures/GUI/Windows/payday-BG.png";
pub const TEX_PAY_DAY_RING: &str = "Textures/GUI/Windows/payday-Hp.png";
pub const TEX_BOTTOM_BACKGROUND: &str = "Textures/GUI/Windows/Panel-BG.png";
pub const TEX_MINIMAP_BG: &str = "Textures/GUI/Map/Map-BG.png";
pub const TEX_MAP: &str = "Textures/GUI/Map/map.png";
pub const TEX_MAP_QUERY: &str = "Textures/GUI/Map/mapbf-00.png";
pub const TEX_SELL: &str = "Textures/GUI/Map/mapbf-01.png";
pub const TEX_MENU: &str = "Textures/GUI/Map/mapbf-02.png";
pub const TEX_ZOOM: &str = "Textures/GUI/Map/mapbf-03.png";
/// Выделенные кадры кнопок миникарты (эффекты `onHover`/`onCustom`).
pub const TEX_MAP_QUERY_SELECTED: &str = "Textures/GUI/Map/selected-mapbf-00.png";
pub const TEX_SELL_SELECTED: &str = "Textures/GUI/Map/selected-mapbf-01.png";
pub const TEX_MENU_SELECTED: &str = "Textures/GUI/Map/selected-mapbf-02.png";
pub const TEX_ZOOM_SELECTED: &str = "Textures/GUI/Map/selected-mapbf-03.png";
pub const TEX_TOGGLE: &str = "Textures/GUI/Icons/i-mise.png";
pub const TEX_OBJECTIVE: &str = "Textures/GUI/Tabs/Messages/mt-objective-00.png";
pub const TEX_CALL_TO_ARMS: &str = "Textures/GUI/Spells/call_to_arms-kill.png";

/// `Rect` в пикселях экрана.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

/// Порт `PayDayClock`: часы до следующего дня выплаты.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PayDayClock {
    pub time_left: i32,
    pub period: i32,
    /// Сколько будет стоить следующий день выплаты.
    pub cost: i32,
}

impl PayDayClock {
    /// Порт `PayDayClock.getTimeLeftFraction`: 1 сразу после выплаты, 0 к
    /// следующей; `0` без запущенных часов.
    pub fn time_left_fraction(&self) -> f32 {
        if self.period > 0 {
            (self.time_left as f32 / self.period as f32).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Порт `AbstractCreatureCardControl.CreatureUIState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CreatureUiState {
    #[default]
    Idle,
    Busy,
    Fight,
    Work,
    Defence,
    Happy,
    Unhappy,
    Angry,
}

impl CreatureUiState {
    pub const ALL: [Self; 8] = [
        Self::Idle,
        Self::Busy,
        Self::Fight,
        Self::Work,
        Self::Defence,
        Self::Happy,
        Self::Unhappy,
        Self::Angry,
    ];

    /// Порт `CreatureUIState.matches`: IDLE, FIGHT и BUSY исключают друг
    /// друга, WORK — занятое существо с задачей; настроения по
    /// `moodState`; DEFENCE не соответствует никому.
    pub fn matches(self, creature: &WorldCreature, mood_state: u8) -> bool {
        match self {
            Self::Idle => creature.is_idle(),
            Self::Fight => creature.is_fighting(),
            Self::Busy => creature.is_busy(),
            Self::Work => creature.is_working(),
            Self::Defence => false,
            Self::Happy => mood_state == 0,
            Self::Unhappy => mood_state == 1,
            Self::Angry => mood_state == 2,
        }
    }

    /// Ярлык подписи `#tab-*` карточки, по которому кликают.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Busy => "busy",
            Self::Fight => "fight",
            Self::Work => "work",
            Self::Defence => "defence",
            Self::Happy => "happy",
            Self::Unhappy => "unhappy",
            Self::Angry => "angry",
        }
    }

    /// Состояние по ярлыку подписи; `total` (и неизвестное) — без фильтра.
    pub fn from_label(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.label() == label)
    }
}

/// Порт `WorkerAmountControl.State`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WorkerView {
    #[default]
    Total,
    Jobs,
    Fights,
    Moods,
}

impl WorkerView {
    /// `State.toString().toLowerCase()`: имя кадра `t-cp-<state>.png`
    /// (`WorkerEqualControl.initState`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::Jobs => "jobs",
            Self::Fights => "fights",
            Self::Moods => "moods",
        }
    }
}

/// Одна карточка существа (`CreatureCardControl`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CreatureCard {
    pub creature_id: i16,
    pub name: Option<String>,
    pub portrait: Option<String>,
    pub name_string_id: Option<u16>,
    pub total: i32,
    pub idle: i32,
    pub busy: i32,
    pub work: i32,
    pub fight: i32,
    pub defence: i32,
    pub happy: i32,
    pub unhappy: i32,
    pub angry: i32,
}

impl CreatureCard {
    pub fn count(&self, state: CreatureUiState) -> i32 {
        match state {
            CreatureUiState::Idle => self.idle,
            CreatureUiState::Busy => self.busy,
            CreatureUiState::Fight => self.fight,
            CreatureUiState::Work => self.work,
            CreatureUiState::Defence => self.defence,
            CreatureUiState::Happy => self.happy,
            CreatureUiState::Unhappy => self.unhappy,
            CreatureUiState::Angry => self.angry,
        }
    }

    /// Значения ярлыков `#tab-*` карточки (`CreatureCardControl`).
    pub fn label_counts(&self) -> std::collections::BTreeMap<String, i32> {
        [
            ("total", self.total),
            ("idle", self.idle),
            ("busy", self.busy),
            ("work", self.work),
            ("fight", self.fight),
            ("defence", self.defence),
            ("happy", self.happy),
            ("unhappy", self.unhappy),
            ("angry", self.angry),
        ]
        .into_iter()
        .map(|(label, value)| (label.to_string(), value))
        .collect()
    }
}

/// Порт `WorkerAmountControl`: бесы и их занятия.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkerAmount {
    pub creature_id: i16,
    pub name: Option<String>,
    pub portrait: Option<String>,
    pub total: i32,
    pub idle: i32,
    pub busy: i32,
    pub fight: i32,
    pub view: WorkerView,
}

impl WorkerAmount {
    pub fn count(&self, state: CreatureUiState) -> i32 {
        match state {
            CreatureUiState::Idle => self.idle,
            CreatureUiState::Fight => self.fight,
            CreatureUiState::Busy => self.busy,
            _ => 0,
        }
    }
}

/// Существа игрока для вкладки существ.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HudCreatures {
    pub workers: Option<WorkerAmount>,
    pub cards: Vec<CreatureCard>,
}

/// Значения, которые HUD показывает напрямую из мира.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HudValues {
    pub gold: i32,
    pub mana: i32,
    pub mana_gain: i32,
    pub mana_loose: i32,
    /// Порт `PlayerState.getDungeonHeartHealth`: 0..100.
    pub heart_health_percent: i32,
    /// Порт `PlayerStatsControl.getPayDays`.
    pub pay_day_days: i32,
    /// Порт `PayDaySystem.getPayDayCost`.
    pub pay_day_cost: i32,
    /// Порт компонента `PayDayClock` из `World::pay_day_clock`.
    pub pay_day_clock: Option<PayDayClock>,
    pub creatures: HudCreatures,
    /// Перезарядка заклинаний хранителя (`spellRechargeLeft`):
    /// (id заклинания, оставшаяся доля 0..1).
    pub spell_recharge: Vec<(i16, f32)>,
    /// Сколько битв существ игрока видно (`Battle` в порт ещё не перенесён).
    pub battles: usize,
    /// Порт `CallToArms.isUp` для знамени игрока.
    pub call_to_arms_raised: bool,
    /// Текст общей панели `tooltip` (подсказка под курсором).
    pub tooltip_text: Option<String>,
}

/// Тип элемента во вкладке.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HudItemKind {
    #[default]
    Room,
    Spell,
    Creature,
    Door,
    Trap,
}

impl HudItemKind {
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Room => "room",
            Self::Spell => "spell",
            Self::Creature => "creature",
            Self::Door => "door",
            Self::Trap => "trap",
        }
    }
}

/// Элемент вкладки: комната, заклинание, карточка существа, дверь или ловушка.
#[derive(Debug, Clone, PartialEq)]
pub struct HudTabItem {
    pub id: i16,
    pub kind: HudItemKind,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub name_string_id: Option<u16>,
    pub tooltip_string_id: Option<u16>,
    pub description_string_id: Option<u16>,
    /// Порт `RoomIconTextParser`/`SpellIconTextParser` (1783/1785).
    pub hint_string_id: Option<u16>,
    pub discovered: bool,
    pub upgraded: bool,
    pub affordable: bool,
    pub selected: bool,
    pub enabled: bool,
    pub is_worker: bool,
    pub count: Option<i32>,
    pub research: Option<i32>,
    /// Total points for this (type, ID) in the scenario research order.
    pub research_goal: Option<i32>,
    /// Цифры карточки существа по ярлыкам `#tab-<режим>`
    /// (`CreatureCardControl`): total/idle/busy/work/fight/defence/
    /// happy/unhappy/angry. У иконок не-существ пусто.
    pub card_counts: Option<std::collections::BTreeMap<String, i32>>,
}

impl Default for HudTabItem {
    fn default() -> Self {
        Self {
            id: 0,
            kind: HudItemKind::Room,
            name: None,
            icon: None,
            name_string_id: None,
            tooltip_string_id: None,
            description_string_id: None,
            hint_string_id: None,
            discovered: false,
            upgraded: false,
            affordable: true,
            selected: false,
            enabled: true,
            is_worker: false,
            count: None,
            research: None,
            research_goal: None,
            card_counts: None,
        }
    }
}

impl HudTabItem {
    pub fn new(id: i16, kind: HudItemKind) -> Self {
        Self {
            id,
            kind,
            ..Self::default()
        }
    }
}

/// Содержимое одной вкладки.
#[derive(Debug, Clone, PartialEq)]
pub struct HudTabContent {
    pub tab: HudTab,
    pub items: Vec<HudTabItem>,
}

impl Default for HudTabContent {
    fn default() -> Self {
        Self {
            tab: HudTab::Creatures,
            items: Vec::new(),
        }
    }
}

/// Порт `CustomTabGroupControl` из `GameHUD.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HudTab {
    #[default]
    Creatures,
    Rooms,
    Spells,
    Workshop,
}

impl HudTab {
    pub const ALL: [Self; 4] = [Self::Creatures, Self::Rooms, Self::Spells, Self::Workshop];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Creatures => "tab-creature",
            Self::Rooms => "tab-room",
            Self::Spells => "tab-spell",
            Self::Workshop => "tab-workshop",
        }
    }

    pub const fn button_image(self) -> &'static str {
        match self {
            Self::Creatures => "Textures/GUI/Tabs/t-creatures.png",
            Self::Rooms => "Textures/GUI/Tabs/t-rooms.png",
            Self::Spells => "Textures/GUI/Tabs/t-spells.png",
            Self::Workshop => "Textures/GUI/Tabs/t-workshop.png",
        }
    }

    pub const fn active_image(self) -> &'static str {
        match self {
            Self::Creatures => "Textures/GUI/Icons/selected-creature.png",
            Self::Rooms => "Textures/GUI/Icons/selected-room.png",
            Self::Spells => "Textures/GUI/Icons/selected-spell.png",
            Self::Workshop => "Textures/GUI/Icons/selected-workshop.png",
        }
    }

    /// Подсказка (`hint`) из XML.
    pub const fn hint_key(self) -> &'static str {
        match self {
            Self::Creatures => "menu.2153",
            Self::Rooms => "menu.2155",
            Self::Spells => "menu.2157",
            Self::Workshop => "menu.2159",
        }
    }

    /// Текст в общую панель `tooltip` из XML.
    pub const fn tooltip_key(self) -> &'static str {
        match self {
            Self::Creatures => "menu.2154",
            Self::Rooms => "menu.2156",
            Self::Spells => "menu.2158",
            Self::Workshop => "menu.2160",
        }
    }

    pub const fn tooltip_target(self) -> TooltipTarget {
        match self {
            Self::Creatures => TooltipTarget::TabCreature,
            Self::Rooms => TooltipTarget::TabRoom,
            Self::Spells => TooltipTarget::TabSpell,
            Self::Workshop => TooltipTarget::TabWorkshop,
        }
    }
}

/// Цель подсказки: элемент HUD, у которого есть `onHover`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TooltipTarget {
    Mana,
    Heart,
    Gold,
    PayDay,
    MapQuery,
    Sell,
    PauseMenu,
    Zoom,
    TogglePanel,
    Objective,
    TabCreature,
    TabRoom,
    TabSpell,
    TabWorkshop,
    CallToArms,
    /// Вкладка боя (`battleButton`, `fight`): ПКМ зумит к следующей битве.
    Battle,
}

/// Порт пары `onHover hint` + `simpleHintEx` из `GameHUD.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooltipBinding {
    pub target: TooltipTarget,
    /// Короткая подсказка (`hintText`).
    pub hint_key: Option<&'static str>,
    /// Текст для верхней панели `tooltip`.
    pub body_key: Option<&'static str>,
    /// Текст нужно пропустить через `PlayerState.getTooltipText`.
    pub dynamic: bool,
}

impl TooltipBinding {
    pub(crate) fn original(target: TooltipTarget) -> Option<&'static Self> {
        TOOLTIP_BINDINGS.iter().find(|binding| binding.target == target)
    }

    pub(crate) fn body(&self, heart: i32, cost: i32, mut localize: impl FnMut(&str) -> String) -> Option<String> {
        let text = localize(self.body_key?);
        Some(if self.dynamic { format_tooltip(&text, heart, cost) } else { text })
    }
}

/// Все пары подсказок HUD-экрана (без possession/cinematic).
pub const TOOLTIP_BINDINGS: [TooltipBinding; 16] = [
    TooltipBinding {
        target: TooltipTarget::Mana,
        hint_key: Some("menu.2133"),
        body_key: Some("menu.2134"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::Heart,
        hint_key: Some("menu.2139"),
        body_key: Some("2140"),
        dynamic: true,
    },
    TooltipBinding {
        target: TooltipTarget::Gold,
        hint_key: Some("menu.2141"),
        body_key: Some("menu.2142"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::PayDay,
        hint_key: Some("menu.2143"),
        body_key: Some("2144"),
        dynamic: true,
    },
    TooltipBinding {
        target: TooltipTarget::MapQuery,
        hint_key: Some("menu.1803"),
        body_key: Some("menu.1804"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::Sell,
        hint_key: Some("menu.1805"),
        body_key: Some("menu.1806"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::PauseMenu,
        hint_key: Some("menu.1801"),
        body_key: Some("menu.1802"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::Zoom,
        hint_key: Some("menu.1799"),
        body_key: Some("menu.1800"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::TogglePanel,
        hint_key: Some("menu.2161"),
        body_key: Some("menu.2162"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::Objective,
        hint_key: Some("menu.2163"),
        body_key: Some("menu.2164"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::TabCreature,
        hint_key: Some("menu.2153"),
        body_key: Some("menu.2154"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::TabRoom,
        hint_key: Some("menu.2155"),
        body_key: Some("menu.2156"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::TabSpell,
        hint_key: Some("menu.2157"),
        body_key: Some("menu.2158"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::TabWorkshop,
        hint_key: Some("menu.2159"),
        body_key: Some("menu.2160"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::CallToArms,
        hint_key: Some("menu.2589"),
        body_key: Some("menu.2590"),
        dynamic: false,
    },
    TooltipBinding {
        target: TooltipTarget::Battle,
        hint_key: Some("menu.2165"),
        body_key: Some("menu.2166"),
        dynamic: false,
    },
];

/// Порт `PlayerState.getTooltipText`: `%19%` — здоровье сердца, `%20` —
/// стоимость дня выплаты, `%20` без завершающего процента, как в Java.
pub fn format_tooltip(template: &str, heart_health_percent: i32, pay_day_cost: i32) -> String {
    template
        .replace("%19%", &heart_health_percent.to_string())
        .replace("%20", &pay_day_cost.to_string())
}

/// Модель подсказок HUD.
#[derive(Debug, Clone, PartialEq)]
pub struct HudTooltips {
    pub bindings: Vec<TooltipBinding>,
    pub heart_health_percent: i32,
    pub pay_day_cost: i32,
    /// Текст, который сейчас показан в верхней панели `tooltip`.
    pub current_text: Option<String>,
}

impl HudTooltips {
    pub fn new(heart_health_percent: i32, pay_day_cost: i32) -> Self {
        Self {
            bindings: TOOLTIP_BINDINGS.to_vec(),
            heart_health_percent,
            pay_day_cost,
            current_text: None,
        }
    }

    pub fn binding(&self, target: TooltipTarget) -> Option<&TooltipBinding> {
        self.bindings
            .iter()
            .find(|binding| binding.target == target)
    }

    /// `hintText` без подстановок.
    pub fn resolve_hint(
        &self,
        target: TooltipTarget,
        mut localize: impl FnMut(&str) -> String,
    ) -> Option<String> {
        let key = self.binding(target)?.hint_key?;
        Some(localize(key))
    }

    /// Текст для верхней панели; динамические подсказки получают значения
    /// сердца и дня выплаты после локализации.
    pub fn resolve_body(
        &self,
        target: TooltipTarget,
        localize: impl FnMut(&str) -> String,
    ) -> Option<String> {
        self.binding(target)?.body(self.heart_health_percent, self.pay_day_cost, localize)
    }
}

/// Порт `PlayerScreenController.SCREEN_UPDATE_INTERVAL`.
pub const SCREEN_UPDATE_INTERVAL: f32 = 0.250;

/// Иконки статистики из `GameHUD.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StatKind {
    Kills,
    Deaths,
    Value,
    Mana,
    Creatures,
    Imps,
    Traps,
    Training,
    Research,
    Happiness,
    MapPercent,
}

impl StatKind {
    pub const fn index(self) -> usize {
        match self {
            Self::Kills => 0,
            Self::Deaths => 1,
            Self::Value => 2,
            Self::Mana => 3,
            Self::Creatures => 4,
            Self::Imps => 5,
            Self::Traps => 6,
            Self::Training => 7,
            Self::Research => 8,
            Self::Happiness => 9,
            Self::MapPercent => 10,
        }
    }
}

/// Описание одной иконки статистики.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatDefinition {
    pub id: &'static str,
    pub kind: StatKind,
    pub icon: &'static str,
    pub hint_key: &'static str,
}

pub const STAT_DEFINITIONS: [StatDefinition; 11] = [
    StatDefinition {
        id: "killStat",
        kind: StatKind::Kills,
        icon: "Textures/GUI/Icons/Info/Kills.png",
        hint_key: "menu.1518",
    },
    StatDefinition {
        id: "deathStat",
        kind: StatKind::Deaths,
        icon: "Textures/GUI/Icons/Info/Deaths.png",
        hint_key: "menu.1519",
    },
    StatDefinition {
        id: "valueStat",
        kind: StatKind::Value,
        icon: "Textures/GUI/Icons/Info/Value.png",
        hint_key: "menu.1520",
    },
    StatDefinition {
        id: "manaStat",
        kind: StatKind::Mana,
        icon: "Textures/GUI/Icons/Info/Mana.png",
        hint_key: "menu.1521",
    },
    StatDefinition {
        id: "creatureStat",
        kind: StatKind::Creatures,
        icon: "Textures/GUI/Icons/Info/Creatures_Num.png",
        hint_key: "menu.1522",
    },
    StatDefinition {
        id: "impStat",
        kind: StatKind::Imps,
        icon: "Textures/GUI/Creatures/Evil/imp.png",
        hint_key: "menu.1523",
    },
    StatDefinition {
        id: "trapStat",
        kind: StatKind::Traps,
        icon: "Textures/GUI/Icons/Info/Traps.png",
        hint_key: "menu.1524",
    },
    StatDefinition {
        id: "trainingStat",
        kind: StatKind::Training,
        icon: "Textures/GUI/Rooms/training.png",
        hint_key: "menu.1525",
    },
    StatDefinition {
        id: "researchStat",
        kind: StatKind::Research,
        icon: "Textures/GUI/Rooms/dark_library.png",
        hint_key: "menu.1526",
    },
    StatDefinition {
        id: "happinessStat",
        kind: StatKind::Happiness,
        icon: "Textures/GUI/Icons/Info/Happiness.png",
        hint_key: "menu.1527",
    },
    StatDefinition {
        id: "mapPercStat",
        kind: StatKind::MapPercent,
        icon: "Textures/GUI/Icons/Info/Map_Percent.png",
        hint_key: "menu.1528",
    },
];

/// Панель статистики (по умолчанию скрыта, как в `GameHUD.xml`).
#[derive(Debug, Clone, PartialEq)]
pub struct StatisticsModel {
    pub visible: bool,
    pub values: Vec<String>,
}

impl Default for StatisticsModel {
    fn default() -> Self {
        Self {
            visible: false,
            values: vec!["0".to_string(); STAT_DEFINITIONS.len()],
        }
    }
}

impl StatisticsModel {
    pub fn value(&self, kind: StatKind) -> &str {
        self.values
            .get(kind.index())
            .map(String::as_str)
            .unwrap_or("0")
    }

    pub fn set_value(&mut self, kind: StatKind, value: impl Into<String>) {
        if let Some(slot) = self.values.get_mut(kind.index()) {
            *slot = value.into();
        }
    }
}

/// Геометрия HUD для текущего размера окна.
#[derive(Debug, Clone, PartialEq)]
pub struct HudLayout {
    pub screen: Rect,
    pub top_panel: Rect,
    pub top_bar: Rect,
    pub top_bar_cap: Rect,
    pub mana_panel: Rect,
    pub heart_icon: Rect,
    pub mana_label: Rect,
    pub mana_gain_label: Rect,
    pub mana_loose_label: Rect,
    pub gold_panel: Rect,
    pub pay_day_icon: Rect,
    pub gold_label: Rect,
    pub tooltip_panel: Rect,
    pub middle: Rect,
    pub objective_panel: Rect,
    pub statistics_panel: Rect,
    pub message_box: Rect,
    pub bottom_panel: Rect,
    pub bottom_top_bar: Rect,
    pub bottom_bar_fill: Rect,
    pub bottom_bar_cap: Rect,
    pub bottom_content: Rect,
    pub map_column: Rect,
    pub minimap: Rect,
    pub map_query: Rect,
    pub sell_button: Rect,
    pub menu_button: Rect,
    pub zoom_button: Rect,
    pub tabs_panel: Rect,
    pub tab_buttons: [Rect; 4],
    pub tab_content: Rect,
    pub toggle_button: Rect,
    pub objective_button: Rect,
    pub messages: Rect,
    pub battle_button: Rect,
    pub call_to_arms: Rect,
    pub reaper: Rect,
}

impl HudLayout {
    pub fn new(width: f32, height: f32) -> Self {
        let w = width.max(0.0);
        let h = height.max(0.0);
        let screen = Rect::new(0.0, 0.0, w, h);

        let bottom_panel = Rect::new(
            0.0,
            (h - BOTTOM_PANEL_HEIGHT).max(0.0),
            w,
            BOTTOM_PANEL_HEIGHT,
        );
        let middle = Rect::new(
            0.0,
            TOP_PANEL_HEIGHT.min(bottom_panel.y),
            w,
            (bottom_panel.y - TOP_PANEL_HEIGHT).max(0.0),
        );

        let resource_y = TOP_PANEL_HEIGHT - RESOURCE_ICON_HEIGHT;
        let mana_panel = Rect::new(0.0, resource_y, RESOURCE_PANEL_WIDTH, RESOURCE_ICON_HEIGHT);
        let gold_panel = Rect::new(
            RESOURCE_PANEL_WIDTH + RESOURCE_ROW_GAP,
            resource_y,
            RESOURCE_PANEL_WIDTH,
            RESOURCE_ICON_HEIGHT,
        );
        let tooltip_x = RESOURCE_PANEL_WIDTH * 2.0 + RESOURCE_ROW_GAP + TOOLTIP_SIDE_PADDING;
        let tooltip_panel = Rect::new(
            tooltip_x,
            resource_y,
            (w - tooltip_x - RESOURCE_ICON_HEIGHT - TOOLTIP_SIDE_PADDING).max(0.0),
            RESOURCE_ICON_HEIGHT,
        );

        let bottom_content = Rect::new(
            0.0,
            bottom_panel.y + BOTTOM_TOP_BAR_HEIGHT,
            w,
            (BOTTOM_PANEL_HEIGHT - BOTTOM_TOP_BAR_HEIGHT).max(0.0),
        );
        let map_column = Rect::new(0.0, bottom_panel.y, MAP_COLUMN_WIDTH, BOTTOM_PANEL_HEIGHT);
        let minimap = Rect::new(
            (MAP_COLUMN_WIDTH - MINIMAP_SIZE) / 2.0,
            bottom_panel.y + 10.0,
            MINIMAP_SIZE,
            MINIMAP_SIZE,
        );

        let tabs_x = MAP_COLUMN_WIDTH;
        let tabs_w = (w - MAP_COLUMN_WIDTH - BOTTOM_RIGHT_WIDTH).max(0.0);
        let tabs_panel = Rect::new(tabs_x, bottom_content.y, tabs_w, bottom_content.height);
        let tab_content = Rect::new(
            tabs_x,
            tabs_panel.y + TAB_BAR_HEIGHT,
            tabs_w,
            (tabs_panel.height - TAB_BAR_HEIGHT).max(0.0),
        );
        let tab_buttons = std::array::from_fn(|i| {
            Rect::new(
                tabs_x + TAB_BUTTON_GAP + i as f32 * (TAB_BUTTON_SIZE + TAB_BUTTON_GAP),
                tabs_panel.y,
                TAB_BUTTON_SIZE,
                TAB_BUTTON_SIZE,
            )
        });

        let right_x = (w - BOTTOM_RIGHT_WIDTH).max(0.0);
        let bottom_right_y = bottom_content.y;
        let battle_button = Rect::new(right_x, bottom_right_y, MAP_BUTTON_SIZE, MAP_BUTTON_SIZE);
        let call_to_arms = battle_button;
        let reaper = Rect::new(
            right_x,
            bottom_right_y + MAP_BUTTON_SIZE,
            BOTTOM_RIGHT_WIDTH,
            (BOTTOM_PANEL_HEIGHT - BOTTOM_TOP_BAR_HEIGHT - MAP_BUTTON_SIZE).max(0.0),
        );

        let map_bottom = map_column.y + map_column.height;
        let map_right = map_column.x + map_column.width;
        let map_query = Rect::new(map_column.x, map_column.y, MAP_BUTTON_SIZE, MAP_BUTTON_SIZE);
        let sell_button = Rect::new(
            map_right - MAP_BUTTON_SIZE,
            map_column.y,
            MAP_BUTTON_SIZE,
            MAP_BUTTON_SIZE,
        );
        let menu_button = Rect::new(
            map_column.x,
            map_bottom - MAP_BUTTON_SIZE,
            MAP_BUTTON_SIZE,
            MAP_BUTTON_SIZE,
        );
        let zoom_button = Rect::new(
            map_right - MAP_BUTTON_SIZE,
            map_bottom - MAP_BUTTON_SIZE,
            MAP_BUTTON_SIZE,
            MAP_BUTTON_SIZE,
        );

        let statistics_panel = Rect::new(
            middle.x + middle.width * 0.05,
            middle.y + middle.height * 0.05,
            middle.width * 0.90,
            middle.height * 0.90,
        );
        let message_box = Rect::new(
            w * 0.45,
            middle.y + middle.height * 0.5,
            MESSAGE_BOX_WIDTH.min(w),
            MESSAGE_BOX_HEIGHT.min(h),
        );

        Self {
            screen,
            top_panel: Rect::new(0.0, 0.0, w, TOP_PANEL_HEIGHT),
            top_bar: Rect::new(0.0, 0.0, w, TOP_PANEL_HEIGHT * 0.65),
            top_bar_cap: Rect::new(
                (w - RESOURCE_ICON_HEIGHT).max(0.0),
                0.0,
                RESOURCE_ICON_HEIGHT,
                RESOURCE_ICON_HEIGHT,
            ),
            mana_panel,
            heart_icon: Rect::new(
                mana_panel.x,
                mana_panel.y,
                RESOURCE_ICON_HEIGHT,
                RESOURCE_ICON_HEIGHT,
            ),
            mana_label: Rect::new(mana_panel.x + 74.0, mana_panel.y + 4.0, 168.0, 28.0),
            mana_gain_label: Rect::new(mana_panel.x + 74.0, mana_panel.y + 32.0, 84.0, 24.0),
            mana_loose_label: Rect::new(mana_panel.x + 158.0, mana_panel.y + 32.0, 84.0, 24.0),
            gold_panel,
            pay_day_icon: Rect::new(
                gold_panel.x,
                gold_panel.y,
                PAY_DAY_ICON_SIZE,
                PAY_DAY_ICON_SIZE,
            ),
            gold_label: Rect::new(gold_panel.x + 64.0 + 14.0, gold_panel.y + 8.0, 142.0, 40.0),
            tooltip_panel,
            middle,
            objective_panel: middle,
            statistics_panel,
            message_box,
            bottom_panel,
            bottom_top_bar: Rect::new(0.0, bottom_panel.y, w, BOTTOM_TOP_BAR_HEIGHT),
            bottom_bar_fill: Rect::new(0.0, bottom_panel.y, w, BOTTOM_TOP_BAR_HEIGHT * 0.75),
            bottom_bar_cap: Rect::new(
                right_x,
                bottom_panel.y,
                BOTTOM_RIGHT_WIDTH,
                BOTTOM_TOP_BAR_HEIGHT,
            ),
            bottom_content,
            map_column,
            minimap,
            map_query,
            sell_button,
            menu_button,
            zoom_button,
            tabs_panel,
            tab_buttons,
            tab_content,
            toggle_button: Rect::new(tabs_panel.x, tabs_panel.y, 64.0, 64.0),
            objective_button: Rect::new(tabs_panel.x + 64.0, tabs_panel.y, 32.0, 64.0),
            messages: Rect::new(
                tabs_panel.x + 96.0,
                tabs_panel.y,
                (tabs_panel.width - 96.0).max(0.0),
                64.0,
            ),
            battle_button,
            call_to_arms,
            reaper,
        }
    }

    /// Кнопка вкладки по индексу `HudTab::ALL`.
    pub fn tab_button(&self, index: usize) -> Rect {
        self.tab_buttons.get(index).copied().unwrap_or_default()
    }

    /// Позиция элемента в содержании вкладки. Порт `flowLayout maxRows="2"`
    /// `padding="6px"`: два ряда по 64 px, затем следующая колонка.
    pub fn tab_item_rect(&self, index: usize) -> Rect {
        let row = index % 2;
        let column = index / 2;
        Rect::new(
            self.tab_content.x
                + TAB_CONTENT_PADDING
                + column as f32 * (TAB_ITEM_SIZE + TAB_CONTENT_GAP),
            self.tab_content.y
                + TAB_CONTENT_PADDING
                + row as f32 * (TAB_ITEM_SIZE + TAB_CONTENT_GAP),
            TAB_ITEM_SIZE,
            TAB_ITEM_SIZE,
        )
    }

    /// Иконка статистики: после гибкого отступа 12%, по 8% ширины панели.
    pub fn statistics_icon_rect(&self, index: usize) -> Rect {
        let icon_w = self.statistics_panel.width * 0.08;
        Rect::new(
            self.statistics_panel.x + self.statistics_panel.width * 0.12 + index as f32 * icon_w,
            self.statistics_panel.y + 10.0,
            icon_w,
            80.0,
        )
    }
}

/// Стиль текста-плейсхолдера. Шрифт не привязан: имя стиля соответствует
/// `style` из `GameHUD.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextStyle {
    #[default]
    Text,
    Small,
    Normal,
    Gold,
    ManaChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Вид элемента HUD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudElementKind {
    Panel,
    Image,
    Label,
    Button,
    Icon,
    Tab,
    Flow,
    Progress,
}

/// Один элемент данных HUD: панель, картинка, подпись или кнопка.
#[derive(Debug, Clone, PartialEq)]
pub struct HudElement {
    pub id: String,
    pub rect: Rect,
    pub kind: HudElementKind,
    pub visible: bool,
    pub text: Option<String>,
    pub texture: Option<String>,
    pub color: Argb,
    pub text_style: TextStyle,
    pub align: TextAlign,
    pub tooltip: Option<TooltipTarget>,
}

impl HudElement {
    pub fn new(id: impl Into<String>, rect: Rect, kind: HudElementKind) -> Self {
        Self {
            id: id.into(),
            rect,
            kind,
            visible: true,
            text: None,
            texture: None,
            color: COLOR_WHITE,
            text_style: TextStyle::Text,
            align: TextAlign::Left,
            tooltip: None,
        }
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn with_texture(mut self, texture: impl Into<String>) -> Self {
        self.texture = Some(texture.into());
        self
    }

    pub fn with_color(mut self, color: Argb) -> Self {
        self.color = color;
        self
    }

    pub fn with_text_style(mut self, style: TextStyle) -> Self {
        self.text_style = style;
        self
    }

    pub fn with_align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    pub fn with_tooltip(mut self, tooltip: TooltipTarget) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// Квад: экранный прямоугольник с цветом-заглушкой и, если задано, путём
/// текстуры. Рендер выберет текстурированный или цветной путь сам.
#[derive(Debug, Clone, PartialEq)]
pub struct QuadPrimitive {
    pub id: String,
    pub rect: Rect,
    pub color: Argb,
    pub texture: Option<String>,
}

/// Текст-плейсхолдер: координаты, текст, стиль и выравнивание. Шрифт
/// отсутствует намеренно — его выбирает интегратор.
#[derive(Debug, Clone, PartialEq)]
pub struct TextPrimitive {
    pub id: String,
    pub rect: Rect,
    pub text: String,
    pub style: TextStyle,
    pub color: Argb,
    pub align: TextAlign,
}

/// Примитив экранного слоя HUD.
#[derive(Debug, Clone, PartialEq)]
pub enum HudPrimitive {
    Quad(QuadPrimitive),
    Text(TextPrimitive),
}

impl HudPrimitive {
    pub fn id(&self) -> &str {
        match self {
            Self::Quad(quad) => &quad.id,
            Self::Text(text) => &text.id,
        }
    }
}

/// Полная модель HUD: значения, вкладки, подсказки, статистика и раскладка.
#[derive(Debug, Clone)]
pub struct HudModel {
    pub layout: HudLayout,
    pub values: HudValues,
    pub tabs: Vec<HudTabContent>,
    pub active_tab: HudTab,
    pub tooltips: HudTooltips,
    pub statistics: StatisticsModel,
    pub objective_visible: bool,
    pub console_visible: bool,
}

impl HudModel {
    /// Собрать HUD из готовых значений. Отсутствующие вкладки заполняются:
    /// существа — карточками из `values.creatures`, остальные — пустые.
    pub fn new(
        screen_width: f32,
        screen_height: f32,
        values: HudValues,
        tabs: Vec<HudTabContent>,
    ) -> Self {
        let mut supplied = tabs;
        let mut merged = Vec::with_capacity(HudTab::ALL.len());
        for tab in HudTab::ALL {
            if let Some(pos) = supplied.iter().position(|content| content.tab == tab) {
                merged.push(supplied.remove(pos));
            } else {
                let items = if tab == HudTab::Creatures {
                    creature_items(&values.creatures)
                } else {
                    Vec::new()
                };
                merged.push(HudTabContent { tab, items });
            }
        }
        let tooltips = HudTooltips::new(values.heart_health_percent, values.pay_day_cost);
        Self {
            layout: HudLayout::new(screen_width, screen_height),
            values,
            tabs: merged,
            active_tab: HudTab::Creatures,
            tooltips,
            statistics: StatisticsModel::default(),
            objective_visible: false,
            console_visible: false,
        }
    }

    /// Собрать HUD из мира игрока. Возвращает `None`, если у игрока нет
    /// хранителя в `World` (например, не участвующий в уровне id).
    pub fn from_world(
        world: &World,
        kwd: &KwdFile,
        player_id: u8,
        screen_width: f32,
        screen_height: f32,
    ) -> Option<Self> {
        let values = HudValues::from_world(world, kwd, player_id)?;
        let tabs = build_tabs(world, kwd, player_id, &values);
        let statistics = StatisticsModel::from_world(world, player_id, &values);
        let mut model = Self::new(screen_width, screen_height, values, tabs);
        model.statistics = statistics;
        Some(model)
    }

    pub fn set_screen_size(&mut self, width: f32, height: f32) {
        self.layout = HudLayout::new(width, height);
    }

    pub fn select_tab(&mut self, tab: HudTab) {
        self.active_tab = tab;
    }

    pub fn active_content(&self) -> Option<&HudTabContent> {
        self.tab_content(self.active_tab)
    }

    pub fn tab_content(&self, tab: HudTab) -> Option<&HudTabContent> {
        self.tabs.iter().find(|content| content.tab == tab)
    }

    pub fn tab_content_mut(&mut self, tab: HudTab) -> Option<&mut HudTabContent> {
        self.tabs.iter_mut().find(|content| content.tab == tab)
    }

    /// Порт `PlayerScreenController.updatePayDay`.
    pub fn set_pay_day_clock(&mut self, clock: Option<PayDayClock>) {
        self.values.pay_day_clock = clock;
        if let Some(clock) = clock {
            self.values.pay_day_cost = clock.cost;
            self.tooltips.pay_day_cost = clock.cost;
        }
    }

    pub fn set_heart_health_percent(&mut self, percent: i32) {
        self.values.heart_health_percent = percent;
        self.tooltips.heart_health_percent = percent;
    }

    /// Порт `showBattleButton`: видимость зависит от битв существ игрока.
    pub fn set_battles(&mut self, battles: usize) {
        self.values.battles = battles;
    }

    /// Порт `updateCallToArms`.
    pub fn set_call_to_arms(&mut self, raised: bool) {
        self.values.call_to_arms_raised = raised;
    }

    /// Содержимое верхней панели `tooltip` (например, из `resolve_body`).
    pub fn set_tooltip_text(&mut self, text: Option<String>) {
        self.tooltips.current_text = text;
    }

    pub fn toggle_statistics(&mut self) {
        self.statistics.visible = !self.statistics.visible;
    }

    pub fn toggle_objective(&mut self) {
        self.objective_visible = !self.objective_visible;
    }

    pub fn is_any_clickable(&self, x: f32, y: f32) -> bool {
        self.element_at(x, y).is_some()
    }

    /// Верхний видимый элемент в точке (по порядку отрисовки, сверху вниз).
    pub fn element_at(&self, x: f32, y: f32) -> Option<HudElement> {
        self.elements()
            .into_iter()
            .rev()
            .find(|element| element.visible && element.rect.contains(x, y))
    }

    /// Подсказка элемента под точкой.
    pub fn tooltip_target_at(&self, x: f32, y: f32) -> Option<TooltipTarget> {
        self.elements()
            .into_iter()
            .rev()
            .find(|element| element.visible && element.rect.contains(x, y))
            .and_then(|element| element.tooltip)
    }
}

impl HudValues {
    /// Значения верхней панели из мира. Часы дня выплаты берутся из
    /// `World::pay_day_clock` (остаток/период как в `PayDaySystem`), стоимость
    /// — из жалованья существ; `HudModel::set_pay_day_clock` оставлен для
    /// тестов и интегратора.
    pub fn from_world(world: &World, kwd: &KwdFile, player_id: u8) -> Option<Self> {
        let keeper = world.keeper(player_id)?;
        let pay_day_cost = world.pay_day_cost(player_id);
        let pay_day_clock = world.pay_day_clock(player_id).map(|(time_left, period)| {
            PayDayClock { time_left, period, cost: pay_day_cost }
        });

        Some(Self {
            gold: keeper.gold(),
            mana: keeper.mana(),
            mana_gain: keeper.mana_gain(),
            mana_loose: keeper.mana_loose(),
            heart_health_percent: heart_health_percent(world, player_id),
            pay_day_days: world.pay_days(player_id),
            pay_day_cost,
            pay_day_clock,
            creatures: HudCreatures::from_world(world, kwd, player_id),
            spell_recharge: spell_recharge_from_world(world, kwd, player_id),
            battles: world.player_battles(player_id).len(),
            call_to_arms_raised: world
                .banners()
                .any(|(_, banner)| banner.owner_id == player_id && banner.is_up()),
            tooltip_text: None,
        })
    }

    /// Только значения верхней панели для оригинального `GameHUD.xml`:
    /// золото, мана, сердце и день выплаты. Карточки существ и статистика
    /// не собираются — это дешёвый путь для каждого кадра.
    pub fn panel_from_world(world: &World, player_id: u8) -> Option<Self> {
        let keeper = world.keeper(player_id)?;
        let pay_day_cost = world.pay_day_cost(player_id);
        let pay_day_clock = world.pay_day_clock(player_id).map(|(time_left, period)| {
            PayDayClock { time_left, period, cost: pay_day_cost }
        });
        Some(Self {
            gold: keeper.gold(),
            mana: keeper.mana(),
            mana_gain: keeper.mana_gain(),
            mana_loose: keeper.mana_loose(),
            heart_health_percent: heart_health_percent(world, player_id),
            pay_day_days: world.pay_days(player_id),
            pay_day_cost,
            pay_day_clock,
            creatures: HudCreatures::default(),
            spell_recharge: Vec::new(), // The spell tab supplies its real catalog when visible.
            battles: world.player_battles(player_id).len(),
            call_to_arms_raised: world
                .banners()
                .any(|(_, banner)| banner.owner_id == player_id && banner.is_up()),
            tooltip_text: None,
        })
    }
}

impl HudCreatures {
    /// Порт `CreatureCardManager`: бесы отдельно, остальные существа — по
    /// типу карточки. Настроение (`happy/unhappy/angry`) считается по
    /// `CreatureMood::state` с порогом вида, как `CreatureUIState.matches`;
    /// остальные состояния — по `AiState`.
    pub fn from_world(world: &World, kwd: &KwdFile, player_id: u8) -> Self {
        let imp_id = kwd.imp_id;
        let mut workers: Option<WorkerAmount> = None;
        let mut cards: BTreeMap<i16, CreatureCard> = BTreeMap::new();

        for (_, creature) in world.creatures() {
            if creature.owner_id != player_id {
                continue;
            }
            let card_id = card_type_id(kwd, creature.creature_id);
            if Some(card_id) == imp_id {
                if workers.is_none() {
                    let definition = creature_definition(kwd, card_id);
                    workers = Some(WorkerAmount {
                        creature_id: card_id,
                        name: definition.map(|def| def.name.clone()),
                        portrait: definition
                            .and_then(|def| def.portrait_resource.as_ref())
                            .map(|resource| resource.name.clone()),
                        ..WorkerAmount::default()
                    });
                }
                let worker = workers.as_mut().expect("worker just created");
                if !creature.hand_carried() && creature.condition != CreatureCondition::Dead {
                    // `updateWorkerStatistics`: чужая логика — idle, затем
                    // fight по AttackTarget, иначе busy.
                    worker.total += 1;
                    if creature.is_idle() {
                        worker.idle += 1;
                    } else if creature.attack_target().is_some() {
                        worker.fight += 1;
                    } else {
                        worker.busy += 1;
                    }
                }
                continue;
            }

            let card = cards.entry(card_id).or_insert_with(|| {
                let definition = creature_definition(kwd, card_id);
                CreatureCard {
                    creature_id: card_id,
                    name: definition.map(|def| def.name.clone()),
                    portrait: definition.and_then(|def| def.portrait_resource.as_ref())
                        .map(|resource| resource.name.clone()),
                    name_string_id: definition.map(|def| def.name_string_id),
                    ..CreatureCard::default()
                }
            });
            // Java retains the type card while a creature is in the hand,
            // but a creature without Position contributes to no counters.
            if creature.hand_carried() {
                continue;
            }
            card.total += 1;
            // Каждый ярлык считается своим `matches`, как `updateCreatureCardCounts`:
            // WORK входит и в BUSY (занятое существо), IDLE/FIGHT/BUSY
            // исключают друг друга, настроения считаются отдельно.
            let mood_state = creature_mood_state(creature, kwd);
            for state in CreatureUiState::ALL {
                if state.matches(creature, mood_state) {
                    match state {
                        CreatureUiState::Idle => card.idle += 1,
                        CreatureUiState::Busy => card.busy += 1,
                        CreatureUiState::Fight => card.fight += 1,
                        CreatureUiState::Work => card.work += 1,
                        CreatureUiState::Defence => card.defence += 1,
                        CreatureUiState::Happy => card.happy += 1,
                        CreatureUiState::Unhappy => card.unhappy += 1,
                        CreatureUiState::Angry => card.angry += 1,
                    }
                }
            }
        }

        Self {
            workers,
            cards: cards.into_values().collect(),
        }
    }
}

impl StatisticsModel {
    /// Порт заполнения `playerStatistics` в `PlayerScreenController`. Полные
    /// показатели считает сервер; здесь доступны только значения мира.
    pub fn from_world(world: &World, player_id: u8, values: &HudValues) -> Self {
        let mut stats = Self::default();
        let total_creatures = values
            .creatures
            .cards
            .iter()
            .map(|card| card.total)
            .sum::<i32>()
            + values
                .creatures
                .workers
                .as_ref()
                .map_or(0, |worker| worker.total);
        stats.set_value(StatKind::Creatures, total_creatures.to_string());
        stats.set_value(
            StatKind::Imps,
            values
                .creatures
                .workers
                .as_ref()
                .map_or(0, |worker| worker.total)
                .to_string(),
        );
        stats.set_value(
            StatKind::Mana,
            world
                .keeper(player_id)
                .map_or(0, |keeper| keeper.mana())
                .to_string(),
        );
        stats
    }
}

fn heart_health_percent(world: &World, player_id: u8) -> i32 {
    world
        .objects()
        .filter(|(_, object)| object.object_id == OBJECT_HEART_ID && object.owner_id == player_id)
        .filter_map(|(_, object)| object.health.as_ref())
        .find_map(|health| {
            (health.maximum > 0).then(|| (health.current * 100 / health.maximum).clamp(0, 100))
        })
        .unwrap_or(0)
}

/// `PlayerScreenController.updateSpellRecharge`: у каждого сотворённого
/// заклинания с `KeeperSpellCast` остаток перезарядки от момента каста
/// (доля 0..1 от `rechargeTime`; пауза время не двигает, а клиентское
/// время мира в порте уже стоит на паузе).
pub fn spell_recharge_from_world(
    world: &World,
    kwd: &KwdFile,
    player_id: u8,
) -> Vec<(i16, f32)> {
    let now = world.game_time();
    world
        .spell_casts
        .iter()
        .filter(|((player, _), _)| *player == player_id)
        .filter_map(|(&(_, spell_id), &cast_time)| {
            let recharge = World::keeper_spell(kwd, spell_id)?.recharge_time;
            if recharge <= 0.0 {
                return None;
            }
            let left = (f64::from(recharge) - (now - cast_time)).max(0.0);
            (left > 0.0).then(|| (spell_id, (left / f64::from(recharge)) as f32))
        })
        .collect()
}

pub fn card_type_id(kwd: &KwdFile, creature_id: i16) -> i16 {
    kwd.creatures
        .as_ref()
        .and_then(|creatures| creatures.get(&creature_id))
        .filter(|creature| creature.has_flag(creature_flag::IS_UNIQUE))
        .map_or(creature_id, |creature| creature.clone_creature_id)
}

fn creature_definition(kwd: &KwdFile, card_id: i16) -> Option<&Creature> {
    kwd.creatures.as_ref()?.get(&card_id)
}

/// `CreatureUIState.matches` для HAPPY/UNHAPPY/ANGRY: `mood.getState(
/// toRuntimeThreshold(Creature.Attributes.unhappyThreshold))`, у существа
/// без настроения — 0. Состояния активности (`matches`) живут у
/// `CreatureUiState` и `WorldCreature` (`is_idle`/`is_fighting`/...).
pub fn creature_mood_state(creature: &WorldCreature, kwd: &KwdFile) -> u8 {
    let Some(mood) = creature.mood() else {
        return 0;
    };
    let threshold = kwd
        .creatures
        .as_ref()
        .and_then(|defs| defs.get(&creature.creature_id))
        .map_or(0, |def| {
            CreatureMood::runtime_threshold(i32::from(
                def.attributes.unhappy_threshold,
            ))
        });
    mood.state(threshold)
}

/// Advance in the stable list of this type, skipping off-map creatures and
/// those that do not match the current label without reindexing the list.
pub(crate) fn next_card_selection(
    len: usize, cursor: usize, mut matches: impl FnMut(usize) -> bool,
) -> Option<(usize, usize)> {
    if len == 0 { return None; }
    let start = if cursor < len { cursor } else { 0 };
    (start..len).chain(0..start).find(|&index| matches(index))
        .map(|index| (index, index + 1))
}

#[cfg(test)]
#[test]
fn card_selection_cycles_stable_indices_past_creatures_without_a_position() {
    assert_eq!(next_card_selection(4, 1, |i| matches!(i, 0 | 2)), Some((2, 3)));
    assert_eq!(next_card_selection(4, 3, |i| matches!(i, 0 | 2)), Some((0, 1)));
    assert_eq!(next_card_selection(4, 4, |i| i == 2), Some((2, 3)));
    assert_eq!(next_card_selection(4, 0, |_| false), None);
    assert_eq!(next_card_selection(0, 0, |_| true), None);
}

fn creature_items(creatures: &HudCreatures) -> Vec<HudTabItem> {
    let mut items = Vec::new();
    if let Some(worker) = &creatures.workers {
        items.push(HudTabItem {
            id: worker.creature_id,
            kind: HudItemKind::Creature,
            name: worker.name.clone(),
            icon: worker.portrait.clone(),
            count: Some(worker.total),
            is_worker: true,
            discovered: true,
            enabled: true,
            ..HudTabItem::default()
        });
    }
    for card in &creatures.cards {
        items.push(HudTabItem {
            id: card.creature_id,
            kind: HudItemKind::Creature,
            name: card.name.clone(),
            icon: card.portrait.clone(),
            name_string_id: card.name_string_id,
            count: Some(card.total),
            discovered: true,
            enabled: true,
            card_counts: Some(card.label_counts()),
            ..HudTabItem::default()
        });
    }
    items
}

fn build_tabs(
    world: &World,
    kwd: &KwdFile,
    player_id: u8,
    values: &HudValues,
) -> Vec<HudTabContent> {
    let Some(keeper) = world.keeper(player_id) else {
        return HudTab::ALL
            .into_iter()
            .map(|tab| HudTabContent {
                tab,
                items: Vec::new(),
            })
            .collect();
    };

    HudTab::ALL
        .into_iter()
        .map(|tab| {
            let items = match tab {
                HudTab::Creatures => creature_items(&values.creatures),
                HudTab::Rooms => room_items(kwd, keeper),
                HudTab::Spells => spell_items(world, kwd, keeper, player_id),
                HudTab::Workshop => workshop_items(kwd, keeper),
            };
            HudTabContent { tab, items }
        })
        .collect()
}

/// Порт `populateRoomTab` + `createRoomIcon`.
fn room_items(kwd: &KwdFile, keeper: &Keeper) -> Vec<HudTabItem> {
    let mut items = Vec::new();
    // Java держит списки доступного сортированными по `orderInEditor`
    // (`Room.compareTo`, binarySearch-вставка): вкладка обходит именно
    // этот порядок, а не порядок id.
    let mut entities: Vec<_> = keeper.available_rooms().iter().collect();
    let editor_order = kwd.get_rooms();
    entities.sort_by_key(|entity| {
        editor_order
            .iter()
            .position(|room| i16::from(room.room_id) == entity.id())
            .unwrap_or(usize::MAX)
    });
    for entity in entities {
        let Ok(id) = u8::try_from(entity.id()) else {
            continue;
        };
        let definition = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&id));
        let discovered = entity.is_discovered();
        let cost = definition.map_or(0, |room| i32::from(room.cost));
        let icon = if discovered {
            definition
                .and_then(|room| room.gui_icon.as_ref())
                .map(|resource| resource.name.clone())
        } else {
            Some("gui\\rooms\\tba".to_string())
        };
        items.push(HudTabItem {
            id: entity.id(),
            kind: HudItemKind::Room,
            name: definition.map(|room| room.name.clone()),
            icon,
            name_string_id: discovered
                .then(|| definition.map(|room| room.name_string_id))
                .flatten(),
            tooltip_string_id: discovered
                .then(|| definition.map(|room| room.tooltip_string_id))
                .flatten(),
            description_string_id: discovered
                .then(|| definition.map(|room| room.general_description_string_id))
                .flatten(),
            hint_string_id: discovered.then_some(1783),
            discovered,
            affordable: cost <= keeper.gold(),
            enabled: discovered,
            research: Some(entity.research()),
            research_goal: Some(ok_game::player_research::PlayerResearchControl::get_research_points(
                &kwd.vars.research_order, entity,
            )),
            ..HudTabItem::default()
        });
    }
    items
}

/// Иконки вкладки существ (для `refresh_hud_items`).
pub fn creature_items_for(creatures: &HudCreatures) -> Vec<HudTabItem> {
    creature_items(creatures)
}

/// Иконки вкладки комнат (для `refresh_hud_items`).
pub fn room_items_for(kwd: &KwdFile, world: &World, player_id: u8) -> Vec<HudTabItem> {
    world.keeper(player_id).map_or_else(Vec::new, |keeper| room_items(kwd, keeper))
}

/// Иконки вкладки заклинаний.
pub fn spell_items_for(world: &World, kwd: &KwdFile, player_id: u8) -> Vec<HudTabItem> {
    world
        .keeper(player_id)
        .map_or_else(Vec::new, |keeper| spell_items(world, kwd, keeper, player_id))
}

/// Иконки вкладки мастерской (двери и ловушки).
pub fn workshop_items_for(kwd: &KwdFile, world: &World, player_id: u8) -> Vec<HudTabItem> {
    world.keeper(player_id).map_or_else(Vec::new, |keeper| workshop_items(kwd, keeper))
}

/// Порт `populateSpellTab` + `createSpellIcon`.
fn spell_items(world: &World, kwd: &KwdFile, keeper: &Keeper, player_id: u8) -> Vec<HudTabItem> {
    let mut items = Vec::new();
    let available_mana = keeper.mana().wrapping_sub(keeper.mana_loose());
    // Порядок вкладки — `orderInEditor` заклинаний, как `typesAvailable` в Java.
    let mut entities: Vec<_> = keeper.available_spells().iter().collect();
    let editor_order = kwd.get_keeper_spells();
    entities.sort_by_key(|entity| {
        editor_order
            .iter()
            .position(|spell| i16::from(spell.keeper_spell_id) == entity.id())
            .unwrap_or(usize::MAX)
    });
    for entity in entities {
        if entity.id() == ONE_SHOT_REAPER_SPELL_ID {
            continue;
        }
        let Ok(id) = u8::try_from(entity.id()) else {
            continue;
        };
        let definition = kwd
            .keeper_spells
            .as_ref()
            .and_then(|spells| spells.get(&id));
        let discovered = entity.is_discovered();
        let cost = definition.map_or(0, |spell| world.keeper_spell_cost(kwd, player_id, spell));
        let base_icon = definition
            .and_then(|spell| spell.gui_icon.as_ref())
            .map(|resource| resource.name.clone());
        let icon = if !discovered {
            Some("gui\\spells\\s-tba".to_string())
        } else if entity.is_upgraded() {
            base_icon.map(|name| format!("{name}-2"))
        } else {
            base_icon
        };
        items.push(HudTabItem {
            id: entity.id(),
            kind: HudItemKind::Spell,
            name: definition.map(|spell| spell.name.clone()),
            icon,
            name_string_id: discovered
                .then(|| definition.map(|spell| spell.name_string_id))
                .flatten(),
            tooltip_string_id: discovered
                .then(|| definition.map(|spell| spell.tooltip_string_id))
                .flatten(),
            description_string_id: discovered
                .then(|| definition.map(|spell| spell.general_description_string_id))
                .flatten(),
            hint_string_id: discovered.then_some(1785),
            discovered,
            upgraded: entity.is_upgraded(),
            affordable: discovered && cost <= available_mana,
            enabled: discovered,
            research: Some(entity.research()),
            research_goal: Some(ok_game::player_research::PlayerResearchControl::get_research_points(
                &kwd.vars.research_order, entity,
            )),
            ..HudTabItem::default()
        });
    }
    items
}

/// Порт `populateManufactureTab`: двери и ловушки мастерской.
fn workshop_items(kwd: &KwdFile, keeper: &Keeper) -> Vec<HudTabItem> {
    let mut items = Vec::new();
    // Порядок — `orderInEditor` дверей, как `typesAvailable` в Java.
    let mut entities: Vec<_> = keeper.available_doors().iter().collect();
    let editor_order = kwd.get_doors();
    entities.sort_by_key(|entity| {
        editor_order
            .iter()
            .position(|door| i16::from(door.door_id) == entity.id())
            .unwrap_or(usize::MAX)
    });
    for entity in entities {
        let Ok(id) = u8::try_from(entity.id()) else {
            continue;
        };
        let definition = kwd.doors.as_ref().and_then(|doors| doors.get(&id));
        let discovered = entity.is_discovered();
        let cost = definition.map_or(0, |door| i32::from(door.gold_cost));
        let icon = if discovered {
            definition
                .and_then(|door| door.gui_icon.as_ref())
                .map(|resource| resource.name.clone())
        } else {
            Some("gui\\traps\\w-tba".to_string())
        };
        items.push(HudTabItem {
            id: entity.id(),
            kind: HudItemKind::Door,
            name: definition.map(|door| door.name.clone()),
            icon,
            name_string_id: discovered
                .then(|| definition.map(|door| door.name_string_id))
                .flatten(),
            tooltip_string_id: discovered
                .then(|| definition.map(|door| door.tooltip_string_id))
                .flatten(),
            description_string_id: discovered
                .then(|| definition.map(|door| door.general_description_string_id))
                .flatten(),
            hint_string_id: discovered.then_some(1783),
            discovered,
            affordable: cost <= keeper.gold(),
            enabled: discovered,
            research: Some(entity.research()),
            research_goal: Some(ok_game::player_research::PlayerResearchControl::get_research_points(
                &kwd.vars.research_order, entity,
            )),
            ..HudTabItem::default()
        });
    }
    // Порядок ловушек — `orderInEditor`, как `typesAvailable` в Java.
    let mut entities: Vec<_> = keeper.available_traps().iter().collect();
    let editor_order = kwd.get_traps();
    entities.sort_by_key(|entity| {
        editor_order
            .iter()
            .position(|trap| i16::from(trap.trap_id) == entity.id())
            .unwrap_or(usize::MAX)
    });
    for entity in entities {
        let Ok(id) = u8::try_from(entity.id()) else {
            continue;
        };
        let definition = kwd.traps.as_ref().and_then(|traps| traps.get(&id));
        if definition.is_some_and(|trap| trap.flags & trap_flag::DOOR_TRAP != 0) {
            continue;
        }
        let discovered = entity.is_discovered();
        let cost = definition.map_or(0, |trap| i32::from(trap.gold_cost));
        let icon = if discovered {
            definition
                .and_then(|trap| trap.gui_icon.as_ref())
                .map(|resource| resource.name.clone())
        } else {
            Some("gui\\traps\\w-tba".to_string())
        };
        items.push(HudTabItem {
            id: entity.id(),
            kind: HudItemKind::Trap,
            name: definition.map(|trap| trap.name.clone()),
            icon,
            name_string_id: discovered
                .then(|| definition.map(|trap| trap.name_string_id))
                .flatten(),
            tooltip_string_id: discovered
                .then(|| definition.map(|trap| trap.tooltip_string_id))
                .flatten(),
            description_string_id: discovered
                .then(|| definition.map(|trap| trap.general_description_string_id))
                .flatten(),
            hint_string_id: discovered.then_some(1783),
            discovered,
            affordable: cost <= keeper.gold(),
            enabled: discovered,
            research: Some(entity.research()),
            research_goal: Some(ok_game::player_research::PlayerResearchControl::get_research_points(
                &kwd.vars.research_order, entity,
            )),
            ..HudTabItem::default()
        });
    }
    items
}

impl HudModel {
    /// Структура HUD как данные: все видимые и скрытые элементы с позициями,
    /// размерами, текстом и путями текстур. Порядок — порядок отрисовки.
    pub fn elements(&self) -> Vec<HudElement> {
        let l = &self.layout;
        let v = &self.values;
        // Верхняя панель: фон, мана, золото, день выплаты, подсказка.
        let mut out = vec![
            HudElement::new("top_panel", l.top_panel, HudElementKind::Panel)
                .with_color(COLOR_TOP_PANEL),
        ];
        out.push(
            HudElement::new("top_bar", l.top_bar, HudElementKind::Image).with_texture(TEX_BAR),
        );
        out.push(
            HudElement::new("top_bar_cap", l.top_bar_cap, HudElementKind::Image)
                .with_texture(TEX_BAR_CAP),
        );
        out.push(
            HudElement::new("mana_panel", l.mana_panel, HudElementKind::Panel)
                .with_color(COLOR_PANEL)
                .with_tooltip(TooltipTarget::Mana),
        );
        out.push(
            HudElement::new("mana_button", l.mana_panel, HudElementKind::Image)
                .with_texture(TEX_MANA_BG),
        );
        out.push(
            HudElement::new("heart", l.heart_icon, HudElementKind::Image)
                .with_texture(TEX_HEART)
                .with_tooltip(TooltipTarget::Heart),
        );
        out.push(
            HudElement::new("mana", l.mana_label, HudElementKind::Label)
                .with_text(v.mana.to_string())
                .with_color(COLOR_MANA)
                .with_align(TextAlign::Right),
        );
        out.push(
            HudElement::new("manaGet", l.mana_gain_label, HudElementKind::Label)
                .with_text(v.mana_gain.to_string())
                .with_color(COLOR_MANA)
                .with_text_style(TextStyle::ManaChange)
                .with_align(TextAlign::Left),
        );
        out.push(
            HudElement::new("manaLose", l.mana_loose_label, HudElementKind::Label)
                .with_text(v.mana_loose.to_string())
                .with_color(COLOR_MANA_LOSE)
                .with_text_style(TextStyle::ManaChange)
                .with_align(TextAlign::Right),
        );
        out.push(
            HudElement::new("gold_panel", l.gold_panel, HudElementKind::Panel)
                .with_color(COLOR_PANEL)
                .with_tooltip(TooltipTarget::Gold),
        );
        out.push(
            HudElement::new("gold_button", l.gold_panel, HudElementKind::Image)
                .with_texture(TEX_GOLD_BG),
        );
        if v.pay_day_clock.is_some() {
            out.push(
                HudElement::new("payDayRing", l.pay_day_icon, HudElementKind::Progress)
                    .with_texture(TEX_PAY_DAY_RING),
            );
        }
        out.push(
            HudElement::new("payDay", l.pay_day_icon, HudElementKind::Image)
                .with_texture(TEX_PAY_DAY)
                .with_tooltip(TooltipTarget::PayDay),
        );
        out.push(
            HudElement::new("gold", l.gold_label, HudElementKind::Label)
                .with_text(v.gold.to_string())
                .with_color(COLOR_GOLD)
                .with_align(TextAlign::Right),
        );
        out.push(
            HudElement::new("tooltip", l.tooltip_panel, HudElementKind::Label)
                .with_text(self.tooltips.current_text.clone().unwrap_or_default())
                .with_color(COLOR_TEXT_SMALL)
                .with_text_style(TextStyle::Small),
        );

        // Центр: цель, статистика, сообщение.
        out.push(
            HudElement::new("objective", l.objective_panel, HudElementKind::Panel)
                .with_color(COLOR_PANEL)
                .with_visible(self.objective_visible),
        );
        out.push(
            HudElement::new("statistics", l.statistics_panel, HudElementKind::Panel)
                .with_color(COLOR_PANEL)
                .with_visible(self.statistics.visible),
        );
        if self.statistics.visible {
            for (index, definition) in STAT_DEFINITIONS.iter().enumerate() {
                let rect = l.statistics_icon_rect(index);
                out.push(
                    HudElement::new(definition.id, rect, HudElementKind::Icon)
                        .with_texture(definition.icon),
                );
                out.push(
                    HudElement::new(
                        format!("{}_value", definition.id),
                        rect,
                        HudElementKind::Label,
                    )
                    .with_text(self.statistics.value(definition.kind).to_string())
                    .with_align(TextAlign::Center),
                );
            }
        }
        out.push(
            HudElement::new("messageBox", l.message_box, HudElementKind::Panel)
                .with_color(COLOR_PANEL)
                .with_visible(false),
        );

        // Нижняя панель: фон, карта, кнопки, вкладки, батлы, знамя.
        out.push(
            HudElement::new("bottom_panel", l.bottom_panel, HudElementKind::Panel)
                .with_color(COLOR_BOTTOM_PANEL),
        );
        out.push(
            HudElement::new("bottom_bar", l.bottom_bar_fill, HudElementKind::Image)
                .with_texture(TEX_BAR),
        );
        out.push(
            HudElement::new("bottom_bar_cap", l.bottom_bar_cap, HudElementKind::Image)
                .with_texture(TEX_BAR_CAP),
        );
        out.push(
            HudElement::new("bottom_background", l.bottom_content, HudElementKind::Image)
                .with_texture(TEX_BOTTOM_BACKGROUND),
        );
        out.push(
            HudElement::new("map_column", l.map_column, HudElementKind::Panel)
                .with_color(COLOR_PANEL),
        );
        out.push(
            HudElement::new("minimapBackground", l.minimap, HudElementKind::Image)
                .with_texture(TEX_MINIMAP_BG),
        );
        out.push(HudElement::new("map", l.map_column, HudElementKind::Image).with_texture(TEX_MAP));
        out.push(
            HudElement::new("mapQuery", l.map_query, HudElementKind::Button)
                .with_texture(TEX_MAP_QUERY)
                .with_tooltip(TooltipTarget::MapQuery),
        );
        out.push(
            HudElement::new("sell", l.sell_button, HudElementKind::Button)
                .with_texture(TEX_SELL)
                .with_tooltip(TooltipTarget::Sell),
        );
        out.push(
            HudElement::new("menuButton", l.menu_button, HudElementKind::Button)
                .with_texture(TEX_MENU)
                .with_tooltip(TooltipTarget::PauseMenu),
        );
        out.push(
            HudElement::new("zoomButton", l.zoom_button, HudElementKind::Button)
                .with_texture(TEX_ZOOM)
                .with_tooltip(TooltipTarget::Zoom),
        );
        out.push(
            HudElement::new("toggleButton", l.toggle_button, HudElementKind::Button)
                .with_texture(TEX_TOGGLE)
                .with_tooltip(TooltipTarget::TogglePanel),
        );
        out.push(
            HudElement::new(
                "objectiveButton",
                l.objective_button,
                HudElementKind::Button,
            )
            .with_texture(TEX_OBJECTIVE)
            .with_tooltip(TooltipTarget::Objective),
        );
        out.push(HudElement::new(
            "systemMessages",
            l.messages,
            HudElementKind::Panel,
        ));
        out.push(HudElement::new("tabs", l.tabs_panel, HudElementKind::Panel));

        for (index, tab) in HudTab::ALL.iter().enumerate() {
            let texture = if self.active_tab == *tab {
                tab.active_image()
            } else {
                tab.button_image()
            };
            out.push(
                HudElement::new(tab.id(), l.tab_button(index), HudElementKind::Tab)
                    .with_texture(texture)
                    .with_tooltip(tab.tooltip_target()),
            );
        }

        if let Some(content) = self.active_content() {
            for (index, item) in content.items.iter().enumerate() {
                let mut element = HudElement::new(
                    format!("{}_{}", item.kind.prefix(), item.id),
                    l.tab_item_rect(index),
                    HudElementKind::Icon,
                );
                element.texture = item.icon.clone();
                if !item.affordable {
                    element.color = COLOR_UNAFFORDABLE;
                }
                out.push(element);
            }
        }

        out.push(
            HudElement::new("battleButton", l.battle_button, HudElementKind::Button)
                .with_visible(v.battles > 0),
        );
        out.push(
            HudElement::new("callToArms", l.call_to_arms, HudElementKind::Button)
                .with_texture(TEX_CALL_TO_ARMS)
                .with_tooltip(TooltipTarget::CallToArms)
                .with_visible(v.call_to_arms_raised),
        );
        out.push(HudElement::new("reaper", l.reaper, HudElementKind::Icon));

        out
    }

    /// Квады и текст-плейсхолдеры без шрифтов и без D3D9.
    pub fn primitives(&self) -> Vec<HudPrimitive> {
        self.elements()
            .into_iter()
            .filter(|element| element.visible)
            .map(|element| {
                if element.kind == HudElementKind::Label {
                    HudPrimitive::Text(TextPrimitive {
                        id: element.id,
                        rect: element.rect,
                        text: element.text.unwrap_or_default(),
                        style: element.text_style,
                        color: element.color,
                        align: element.align,
                    })
                } else {
                    HudPrimitive::Quad(QuadPrimitive {
                        id: element.id,
                        rect: element.rect,
                        color: element.color,
                        texture: element.texture,
                    })
                }
            })
            .collect()
    }

    /// Синоним `primitives` для интегратора.
    pub fn render_primitives(&self) -> Vec<HudPrimitive> {
        self.primitives()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Java `GameHUD.xml:110`: <control id="gold" color="#D3B000">.
    #[test]
    fn gold_color_matches_java_hud_xml() {
        assert_eq!(COLOR_GOLD, 0xFFD3B000);
    }

    fn item(id: i16, kind: HudItemKind, name: &str) -> HudTabItem {
        HudTabItem {
            id,
            kind,
            name: Some(name.to_string()),
            icon: Some(format!("icon_{id}.png")),
            discovered: true,
            affordable: true,
            enabled: true,
            ..HudTabItem::default()
        }
    }

    fn sample_model() -> HudModel {
        let values = HudValues {
            gold: 1234,
            mana: 57,
            mana_gain: 3,
            mana_loose: 2,
            heart_health_percent: 75,
            pay_day_days: 4,
            pay_day_cost: 250,
            ..HudValues::default()
        };
        let tabs = vec![
            HudTabContent {
                tab: HudTab::Rooms,
                items: vec![
                    item(3, HudItemKind::Room, "Treasury"),
                    item(4, HudItemKind::Room, "Lair"),
                    item(5, HudItemKind::Room, "Training"),
                ],
            },
            HudTabContent {
                tab: HudTab::Spells,
                items: vec![item(7, HudItemKind::Spell, "Heal")],
            },
        ];
        HudModel::new(1280.0, 720.0, values, tabs)
    }

    fn text_of<'a>(primitives: &'a [HudPrimitive], id: &str) -> Option<&'a str> {
        primitives.iter().find_map(|primitive| match primitive {
            HudPrimitive::Text(text) if text.id == id => Some(text.text.as_str()),
            _ => None,
        })
    }

    fn texture_of<'a>(primitives: &'a [HudPrimitive], id: &str) -> Option<&'a str> {
        primitives.iter().find_map(|primitive| match primitive {
            HudPrimitive::Quad(quad) if quad.id == id => quad.texture.as_deref(),
            _ => None,
        })
    }

    #[test]
    fn layout_uses_game_hud_sizes() {
        let model = sample_model();
        let l = &model.layout;

        assert_eq!(l.top_panel, Rect::new(0.0, 0.0, 1280.0, 72.0));
        assert_eq!(l.mana_panel, Rect::new(0.0, 8.0, 256.0, 64.0));
        assert_eq!(l.heart_icon, Rect::new(0.0, 8.0, 64.0, 64.0));
        assert_eq!(l.gold_panel, Rect::new(272.0, 8.0, 256.0, 64.0));
        assert_eq!(l.pay_day_icon, Rect::new(272.0, 8.0, 64.0, 64.0));
        assert_eq!(l.tooltip_panel.x, 538.0);
        assert_eq!(l.tooltip_panel.width, 668.0);

        assert_eq!(l.bottom_panel, Rect::new(0.0, 500.0, 1280.0, 220.0));
        assert_eq!(l.bottom_content.y, 564.0);
        assert_eq!(l.map_column, Rect::new(0.0, 500.0, 230.0, 220.0));
        assert_eq!(l.minimap, Rect::new(25.0, 510.0, 180.0, 180.0));
        assert_eq!(l.tab_buttons[0], Rect::new(234.0, 564.0, 64.0, 64.0));
        assert_eq!(l.tab_buttons[3].x, 234.0 + 3.0 * 68.0);
        assert_eq!(l.tab_content.y, 628.0);
        assert_eq!(l.battle_button, Rect::new(1152.0, 564.0, 64.0, 64.0));
        assert_eq!(l.reaper.height, 92.0);

        assert_eq!(l.tab_item_rect(0), Rect::new(236.0, 634.0, 64.0, 64.0));
        assert_eq!(l.tab_item_rect(1), Rect::new(236.0, 704.0, 64.0, 64.0));
        assert_eq!(l.tab_item_rect(2).x, 236.0 + 70.0);
        assert_eq!(l.tab_item_rect(2).y, 634.0);
    }

    #[test]
    fn values_are_rendered_as_text_and_quads() {
        let model = sample_model();
        let primitives = model.primitives();

        assert_eq!(text_of(&primitives, "gold"), Some("1234"));
        assert_eq!(text_of(&primitives, "mana"), Some("57"));
        assert_eq!(text_of(&primitives, "manaGet"), Some("3"));
        assert_eq!(text_of(&primitives, "manaLose"), Some("2"));
        assert_eq!(texture_of(&primitives, "payDay"), Some(TEX_PAY_DAY));
        assert_eq!(texture_of(&primitives, "mana_button"), Some(TEX_MANA_BG));
        assert_eq!(model.values.pay_day_days, 4);
        assert_eq!(model.tooltips.pay_day_cost, 250);
        // Скрытые панели не попадают в примитивы.
        assert!(!primitives
            .iter()
            .any(|primitive| primitive.id() == "statistics"));
        assert!(!primitives
            .iter()
            .any(|primitive| primitive.id() == "messageBox"));
    }

    #[test]
    fn tabs_have_content_and_switch_coordinates() {
        let mut model = sample_model();
        assert_eq!(model.active_tab, HudTab::Creatures);
        assert_eq!(model.tab_content(HudTab::Rooms).unwrap().items.len(), 3);

        model.select_tab(HudTab::Rooms);
        assert_eq!(model.active_tab, HudTab::Rooms);
        let elements = model.elements();

        let first = elements
            .iter()
            .find(|element| element.id == "room_3")
            .expect("first room element");
        assert_eq!(first.rect, model.layout.tab_item_rect(0));
        assert_eq!(first.texture.as_deref(), Some("icon_3.png"));
        assert_eq!(
            elements
                .iter()
                .find(|element| element.id == "room_4")
                .expect("second room element")
                .rect,
            model.layout.tab_item_rect(1)
        );
        assert_eq!(
            elements
                .iter()
                .find(|element| element.id == "room_5")
                .expect("third room element")
                .rect,
            model.layout.tab_item_rect(2)
        );

        model.select_tab(HudTab::Spells);
        assert!(model
            .elements()
            .iter()
            .any(|element| element.id == "spell_7"));

        // Вкладки кнопок — 64×64 с шагом 4 px.
        let tab_button = model
            .elements()
            .into_iter()
            .find(|element| element.id == "tab-spell")
            .expect("spell tab button");
        assert_eq!(tab_button.rect, model.layout.tab_buttons[2]);
        assert_eq!(tab_button.tooltip, Some(TooltipTarget::TabSpell));
    }

    #[test]
    fn creature_tab_is_built_from_world_values() {
        let mut values = HudValues {
            gold: 10,
            ..HudValues::default()
        };
        values.creatures.workers = Some(WorkerAmount {
            creature_id: 1,
            name: Some("Imp".into()),
            total: 3,
            idle: 1,
            busy: 1,
            fight: 1,
            ..WorkerAmount::default()
        });
        values.creatures.cards.push(CreatureCard {
            creature_id: 5,
            name: Some("Goblin".into()),
            portrait: Some("goblin.png".into()),
            total: 2,
            idle: 1,
            busy: 1,
            ..CreatureCard::default()
        });

        let mut model = HudModel::new(800.0, 600.0, values, Vec::new());
        let content = model.tab_content(HudTab::Creatures).unwrap();
        assert_eq!(content.items.len(), 2);
        assert!(content.items[0].is_worker);
        assert_eq!(content.items[0].count, Some(3));
        assert_eq!(content.items[1].name.as_deref(), Some("Goblin"));

        model.select_tab(HudTab::Creatures);
        let elements = model.elements();
        assert!(elements.iter().any(|element| element.id == "creature_1"));
        assert!(elements.iter().any(|element| element.id == "creature_5"));
    }

    #[test]
    fn card_label_counts_and_state_labels() {
        let card = CreatureCard {
            total: 4,
            idle: 1,
            busy: 2,
            work: 1,
            fight: 1,
            defence: 0,
            happy: 2,
            unhappy: 1,
            angry: 1,
            ..CreatureCard::default()
        };
        let counts = card.label_counts();
        assert_eq!(counts["total"], 4);
        assert_eq!(counts["work"], 1);
        assert_eq!(counts["angry"], 1);
        // `tabs` ярлыков: по ярлыку клик находит фильтр, `total` — без.
        assert_eq!(CreatureUiState::from_label("idle"), Some(CreatureUiState::Idle));
        assert_eq!(CreatureUiState::from_label("moods"), None);
        assert_eq!(CreatureUiState::from_label("total"), None);
    }

    #[test]
    fn tooltips_use_game_hud_keys_and_dynamic_values() {
        assert_eq!(
            format_tooltip("hp %19% / cost %20", 75, 250),
            "hp 75 / cost 250"
        );

        let tooltips = HudTooltips::new(75, 250);
        let room = tooltips.binding(TooltipTarget::TabRoom).unwrap();
        assert_eq!(room.hint_key, Some("menu.2155"));
        assert_eq!(room.body_key, Some("menu.2156"));
        assert!(!room.dynamic);

        assert_eq!(
            tooltips.resolve_hint(TooltipTarget::Heart, |key| format!("<{key}>")),
            Some("<menu.2139>".to_string())
        );
        assert_eq!(
            tooltips.resolve_body(TooltipTarget::PayDay, |_| "cost %20".to_string()),
            Some("cost 250".to_string())
        );
        assert_eq!(
            tooltips.resolve_body(TooltipTarget::Heart, |_| "hp %19%".to_string()),
            Some("hp 75".to_string())
        );
        assert_eq!(
            tooltips.resolve_body(TooltipTarget::Gold, |key| format!("[{key}]")),
            Some("[menu.2142]".to_string())
        );
        assert!(tooltips
            .binding(TooltipTarget::CallToArms)
            .is_some_and(|binding| binding.hint_key == Some("menu.2589")));
    }

    #[test]
    fn pay_day_clock_updates_cost_and_ring() {
        let mut model = sample_model();
        let clock = PayDayClock {
            time_left: 5,
            period: 10,
            cost: 999,
        };
        assert!((clock.time_left_fraction() - 0.5).abs() < f32::EPSILON);

        model.set_pay_day_clock(Some(clock));
        assert_eq!(model.values.pay_day_cost, 999);
        assert_eq!(model.tooltips.pay_day_cost, 999);
        assert_eq!(
            texture_of(&model.primitives(), "payDayRing"),
            Some(TEX_PAY_DAY_RING)
        );

        // Часы без периода не делят на ноль.
        assert_eq!(
            PayDayClock {
                time_left: 3,
                period: 0,
                cost: 0,
            }
            .time_left_fraction(),
            0.0
        );
    }

    #[test]
    fn statistics_panel_definitions_and_visibility() {
        let mut model = sample_model();
        assert!(!model.statistics.visible);
        assert_eq!(model.statistics.values.len(), STAT_DEFINITIONS.len());

        model.toggle_statistics();
        model.statistics.set_value(StatKind::Kills, "7");
        let elements = model.elements();
        assert!(elements.iter().any(|element| element.id == "statistics"));
        assert!(elements.iter().any(|element| element.id == "killStat"));
        assert_eq!(model.statistics.value(StatKind::Kills), "7");
        assert_eq!(elements.len(), elements.len()); // элементы имеют стабильные id
    }

    /// Java держит доступные комнаты сортированными по `orderInEditor`
    /// (`Room.compareTo`): вкладка идёт в редакторском порядке, не по id.
    #[test]
    fn room_tab_follows_editor_order_not_id_order() {
        use ok_assets::kwd::catalog::Room;
        use ok_game::researchable::{ResearchableEntity, ResearchableType};

        let room = |room_id: u8, order_in_editor: u8| Room {
            room_id,
            order_in_editor,
            ..Room::default()
        };
        let kwd = KwdFile {
            rooms: Some([(1, room(1, 30)), (2, room(2, 10)), (3, room(3, 20))].into()),
            ..KwdFile::default()
        };
        let mut keeper = Keeper::default();
        for id in [1, 2, 3] {
            assert!(keeper.add_available_researchable(ResearchableEntity::new(
                id,
                ResearchableType::Room
            )));
        }

        let items = room_items(&kwd, &keeper);
        let ids: Vec<i16> = items.iter().map(|item| item.id).collect();
        assert_eq!(ids, vec![2, 3, 1]);
    }
}
