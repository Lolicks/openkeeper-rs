//! Порт меню паузы `PlayerScreenController.pauseMenuNavigate`: страницы,
//! пункты меню и их действия. Данные меню строятся как в Java, а рисует их
//! окно (`scene.rs`).
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

/// `PauseMenuState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseMenuPage {
    Main,
    Objective,
    Game,
    Load,
    Save,
    Graphics,
    Sound,
    Controls,
    Cameras,
    CameraEdit,
    Quit,
    Confirmation,
}

impl PauseMenuPage {
    /// Заголовок страницы (`page.title.setText`).
    pub fn title(self) -> u32 {
        match self {
            Self::Main => 94,
            Self::Objective => 537,
            Self::Game => 97,
            Self::Load => 143,
            Self::Save => 201,
            Self::Graphics => 96,
            Self::Sound => 95,
            Self::Controls => 98,
            Self::Cameras => 1490,
            // Заголовок CAMERA_EDIT и CONFIRMATION задаёт вызывающий.
            Self::CameraEdit | Self::Confirmation | Self::Quit => 1266,
        }
    }
}

/// Действие пункта меню.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseMenuAction {
    /// `pauseMenu()`: закрыть меню и снять паузу.
    Resume,
    /// `pauseMenuNavigate(page)`.
    Navigate(PauseMenuPage),
    /// `pauseMenuNavigate(CONFIRMATION, back, title, method)`.
    Confirm {
        back: PauseMenuPage,
        title: u32,
        method: ConfirmMethod,
    },
    /// `applyGraphicsSettings()`.
    ApplyGraphics,
    /// `applySoundSettings()`.
    ApplySound,
}

/// Метод подтверждения (`confirmMethod` строкой в Java).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmMethod {
    QuitToMainMenu,
    QuitToOS,
    QuitToDebriefing,
}

/// Пункт меню: иконка `i-*`, текст, действие и колонка.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseMenuItem {
    /// Имя иконки из `Textures/GUI/Options/<id>.png`.
    pub icon: &'static str,
    /// Id строки бандла.
    pub text: u32,
    pub action: PauseMenuAction,
    pub column: PauseColumn,
}

/// Куда кладётся пункт (`page.columnOne`/`columnTwo`/`navigationOne`/...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseColumn {
    One,
    Two,
    NavigationOne,
    NavigationTwo,
}

/// Собранная страница: заголовок, пункты и текстовые метки колонки 1.
#[derive(Debug, Clone, PartialEq)]
pub struct PauseMenu {
    pub page: PauseMenuPage,
    /// Заголовок (у CAMERA_EDIT/CONFIRMATION — из вызова).
    pub title: u32,
    pub items: Vec<PauseMenuItem>,
    /// Текстовые метки (`buildTextLabel`): id строки и стиль.
    pub labels: Vec<PauseMenuLabel>,
    /// Поле ввода имени сохранения (`TextFieldBuilder("saveGameName", "")`).
    pub save_name: Option<String>,
    /// Строки настроек со слайдерами (`addSlider`): страницы звука.
    pub slider_rows: Vec<PauseSliderRow>,
    /// Строки-дропдауны (`addDropDown` в Java): страницы звука.
    pub dropdown_rows: Vec<PauseDropdownRow>,
}

/// Слайдер страницы настроек (`SliderBuilder`): id контрола, подпись и
/// значение 0..=1 (`masterVolume` и другие — Java-ключи настроек).
#[derive(Debug, Clone, PartialEq)]
pub struct PauseSliderRow {
    pub id: &'static str,
    pub text: u32,
    pub value: f32,
    /// Чекбокс включённости справа от слайдера (`checkBoxId` в Java).
    pub checkbox: Option<PauseCheckbox>,
}

/// Чекбокс включённости канала (`voiceEnabled` и другие).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseCheckbox {
    pub id: &'static str,
    pub checked: bool,
}

/// Строка-дропдаун страницы настроек (`addDropDown` в Java): подпись и
/// выбор из списка. Порт рисует текущий выбор; клик листает варианты
/// (раскрытый список Nifty не переносился), применение — кнопкой страницы.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseDropdownRow {
    pub id: &'static str,
    /// Подпись строки: в Java буквальная строка, не ключ бандла.
    pub label: &'static str,
    pub options: Vec<&'static str>,
    pub selected: usize,
}

/// Текст метки: строка бандла или буквальная строка (`NOT_IMPLEMENTED_TEXT`
/// в Java не локализуется).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelText {
    Id(u32),
    Literal(&'static str),
}

/// Текстовая метка страницы.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseMenuLabel {
    pub text: LabelText,
    pub style: LabelStyle,
}

/// `NOT_IMPLEMENTED_TEXT`: буквальная строка, не ключ бандла.
pub const NOT_IMPLEMENTED_TEXT: &str = "Currently not implemented";

/// Стили меток Java (`textGold`, `text`, `textNormal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelStyle {
    Gold,
    Text,
    Normal,
}

impl Default for PauseMenu {
    fn default() -> Self {
        Self {
            page: PauseMenuPage::Main,
            title: 94,
            items: Vec::new(),
            labels: Vec::new(),
            save_name: None,
            slider_rows: Vec::new(),
            dropdown_rows: Vec::new(),
        }
    }
}

impl PauseMenu {
    /// Пустое меню страницы (`page.clear()` + `buildXPage`).
    pub fn page(page: PauseMenuPage) -> Self {
        Self {
            page,
            title: page.title(),
            ..Self::default()
        }
    }

    fn item(mut self, icon: &'static str, text: u32, action: PauseMenuAction, column: PauseColumn) -> Self {
        self.items.push(PauseMenuItem {
            icon,
            text,
            action,
            column,
        });
        self
    }

    /// `addContinueAndBack`: «продолжить» и «назад».
    fn continue_and_back(self, back: PauseMenuPage) -> Self {
        self.item("i-accept", 142, PauseMenuAction::Resume, PauseColumn::NavigationOne)
            .item("i-back", 20, PauseMenuAction::Navigate(back), PauseColumn::NavigationTwo)
    }

    /// `buildMainPage`.
    pub fn main() -> Self {
        Self::page(PauseMenuPage::Main)
            .item("i-objective", 537, PauseMenuAction::Navigate(PauseMenuPage::Objective), PauseColumn::One)
            .item("i-game", 97, PauseMenuAction::Navigate(PauseMenuPage::Game), PauseColumn::One)
            .item("i-load", 143, PauseMenuAction::Navigate(PauseMenuPage::Load), PauseColumn::One)
            .item("i-save", 201, PauseMenuAction::Navigate(PauseMenuPage::Save), PauseColumn::One)
            .item("i-quit", 1266, PauseMenuAction::Navigate(PauseMenuPage::Quit), PauseColumn::Two)
            .item("i-restart", 1269, PauseMenuAction::Resume, PauseColumn::Two)
            .item("i-accept", 142, PauseMenuAction::Resume, PauseColumn::NavigationOne)
    }

    /// `buildObjectivePage`: цели уровня вставляет вызывающий.
    pub fn objective() -> Self {
        Self::page(PauseMenuPage::Objective)
            .label(1408, LabelStyle::Gold)
            .label(1409, LabelStyle::Gold)
            .continue_and_back(PauseMenuPage::Main)
    }

    /// `buildGamePage`.
    pub fn game() -> Self {
        Self::page(PauseMenuPage::Game)
            .item("i-graphics", 96, PauseMenuAction::Navigate(PauseMenuPage::Graphics), PauseColumn::One)
            .item("i-audio", 95, PauseMenuAction::Navigate(PauseMenuPage::Sound), PauseColumn::One)
            .item("i-controls", 98, PauseMenuAction::Navigate(PauseMenuPage::Controls), PauseColumn::Two)
            .item("i-camera", 1490, PauseMenuAction::Navigate(PauseMenuPage::Cameras), PauseColumn::Two)
            .continue_and_back(PauseMenuPage::Main)
    }

    /// `buildLoadPage`: списка сохранений пока нет (`NOT_IMPLEMENTED_TEXT`).
    pub fn load() -> Self {
        Self::page(PauseMenuPage::Load)
            .literal_label(NOT_IMPLEMENTED_TEXT, LabelStyle::Normal)
            .continue_and_back(PauseMenuPage::Main)
    }

    /// `buildSavePage`: метка, поле имени и «не реализовано».
    pub fn save() -> Self {
        let mut menu = Self::page(PauseMenuPage::Save)
            .label(1393, LabelStyle::Normal)
            .literal_label(NOT_IMPLEMENTED_TEXT, LabelStyle::Normal);
        menu.save_name = Some(String::new());
        menu.continue_and_back(PauseMenuPage::Main)
    }

    /// `buildGraphicsPage`.
    pub fn graphics() -> Self {
        Self::page(PauseMenuPage::Graphics)
            .item("i-accept", 201, PauseMenuAction::ApplyGraphics, PauseColumn::Two)
            .continue_and_back(PauseMenuPage::Game)
    }

    /// `buildSoundPage`: громкости каналов, чекбоксы включённости и
    /// дропдаун `audioOutputMode` — порядок и подписи Java
    /// `PauseMenuSettings.buildSound`; начальные значения — настройки
    /// пользователя. HRTF-свёртка режима наушников — осознанное
    /// отступление (спека OD-3 §4).
    pub(crate) fn sound(settings: &crate::menu::MenuSettings) -> Self {
        let mut menu = Self::page(PauseMenuPage::Sound);
        menu.slider_rows = vec![
            PauseSliderRow {
                id: "masterVolume",
                text: 1460,
                value: settings.master_volume,
                checkbox: None,
            },
            PauseSliderRow {
                id: "voiceVolume",
                text: 1457,
                value: settings.voice_volume,
                checkbox: Some(PauseCheckbox {
                    id: "voiceEnabled",
                    checked: settings.voice_enabled,
                }),
            },
            PauseSliderRow {
                id: "musicVolume",
                text: 1459,
                value: settings.music_volume,
                checkbox: Some(PauseCheckbox {
                    id: "musicEnabled",
                    checked: settings.music_enabled,
                }),
            },
            PauseSliderRow {
                id: "sfxVolume",
                text: 1458,
                value: settings.sfx_volume,
                checkbox: Some(PauseCheckbox {
                    id: "sfxEnabled",
                    checked: settings.sfx_enabled,
                }),
            },
        ];
        // `addDropDown(parent, "Spatial audio", "audioOutputMode", "220px")`:
        // порядок и подписи — `AudioOutputMode.values()`.
        menu.dropdown_rows.push(PauseDropdownRow {
            id: "audioOutputMode",
            label: "Spatial audio",
            options: crate::menu::AudioOutputMode::ALL
                .iter()
                .map(|mode| mode.label())
                .collect(),
            selected: crate::menu::AudioOutputMode::ALL
                .iter()
                .position(|mode| *mode == settings.audio_output_mode)
                .unwrap_or(0),
        });
        menu.item("i-accept", 201, PauseMenuAction::ApplySound, PauseColumn::Two)
            .continue_and_back(PauseMenuPage::Game)
    }

    /// `buildControlsPage`.
    pub fn controls() -> Self {
        Self::page(PauseMenuPage::Controls).continue_and_back(PauseMenuPage::Game)
    }

    /// `buildCamerasPage`: три пользовательские камеры.
    pub fn cameras() -> Self {
        let mut menu = Self::page(PauseMenuPage::Cameras);
        for camera_number in 1..=3u32 {
            menu = menu.item(
                "i-camera",
                1485 + camera_number,
                PauseMenuAction::Navigate(PauseMenuPage::CameraEdit),
                PauseColumn::One,
            );
        }
        menu.continue_and_back(PauseMenuPage::Game)
    }

    /// `buildCameraEditPage`: редактирование камеры не перенесено, Java
    /// тоже пишет только «Currently not implemented».
    pub fn camera_edit(title: u32) -> Self {
        let mut menu = Self::page(PauseMenuPage::CameraEdit);
        menu.title = title;
        menu.label(1686, LabelStyle::Normal)
            .literal_label(NOT_IMPLEMENTED_TEXT, LabelStyle::Normal)
            .item("i-accept", 1489, PauseMenuAction::Navigate(PauseMenuPage::Cameras), PauseColumn::One)
            .continue_and_back(PauseMenuPage::Cameras)
    }

    /// `buildQuitPage`: выход в главное меню и из игры (Windows — 13,
    /// иначе 14). `has_end_game` — на экране итогов (2913 вместо 12).
    pub fn quit(has_end_game: bool, windows: bool) -> Self {
        let mut menu = Self::page(PauseMenuPage::Quit);
        let (text, method) = if has_end_game {
            (2913, ConfirmMethod::QuitToDebriefing)
        } else {
            (12, ConfirmMethod::QuitToMainMenu)
        };
        menu = menu.item(
            "i-quit",
            text,
            PauseMenuAction::Confirm {
                back: PauseMenuPage::Quit,
                title: text,
                method,
            },
            PauseColumn::One,
        );
        let (exit_text, exit_icon) = if windows { (13, "i-exit_to_windows") } else { (14, "i-quit") };
        menu = menu.item(
            exit_icon,
            exit_text,
            PauseMenuAction::Confirm {
                back: PauseMenuPage::Quit,
                title: exit_text,
                method: ConfirmMethod::QuitToOS,
            },
            PauseColumn::One,
        );
        menu.continue_and_back(PauseMenuPage::Main)
    }

    /// `buildConfirmationPage`.
    pub fn confirmation(back: PauseMenuPage, title: u32, method: ConfirmMethod) -> Self {
        let mut menu = Self::page(PauseMenuPage::Confirmation);
        menu.title = title;
        menu.labels.push(PauseMenuLabel {
            text: LabelText::Id(15),
            style: LabelStyle::Normal,
        });
        menu = menu
            .item("i-accept", 21, PauseMenuAction::Confirm { back, title, method }, PauseColumn::One)
            .item("i-accept", 142, PauseMenuAction::Resume, PauseColumn::NavigationOne)
            .item("i-back", 20, PauseMenuAction::Navigate(back), PauseColumn::NavigationTwo);
        menu
    }

    fn label(mut self, text: u32, style: LabelStyle) -> Self {
        self.labels.push(PauseMenuLabel {
            text: LabelText::Id(text),
            style,
        });
        self
    }

    fn literal_label(mut self, text: &'static str, style: LabelStyle) -> Self {
        self.labels.push(PauseMenuLabel {
            text: LabelText::Literal(text),
            style,
        });
        self
    }
}

/// `PauseMenuSettings.applySound`: значения страницы звука — в настройки
/// пользователя; сохранение в properties-файл и применение к микшеру
/// делает вызывающий (`scene.rs`).
pub(crate) fn apply_sound_page(menu: &PauseMenu, settings: &mut crate::menu::MenuSettings) {
    for row in &menu.slider_rows {
        match row.id {
            "masterVolume" => settings.master_volume = row.value,
            "voiceVolume" => settings.voice_volume = row.value,
            "musicVolume" => settings.music_volume = row.value,
            "sfxVolume" => settings.sfx_volume = row.value,
            _ => {}
        }
        if let Some(checkbox) = row.checkbox {
            match checkbox.id {
                "voiceEnabled" => settings.voice_enabled = checkbox.checked,
                "musicEnabled" => settings.music_enabled = checkbox.checked,
                "sfxEnabled" => settings.sfx_enabled = checkbox.checked,
                _ => {}
            }
        }
    }
    for row in &menu.dropdown_rows {
        // `applySound`: `setSetting(AUDIO_OUTPUT_MODE, mode.name())`.
        if row.id == "audioOutputMode" {
            settings.audio_output_mode = crate::menu::AudioOutputMode::ALL
                .get(row.selected)
                .copied()
                .unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Главная страница: пункты в колонках как в Java, continue без back.
    #[test]
    fn main_page_matches_java() {
        let menu = PauseMenu::main();
        assert_eq!(menu.title, 94);
        assert_eq!(menu.items.len(), 7);
        assert_eq!(menu.items[0].action, PauseMenuAction::Navigate(PauseMenuPage::Objective));
        assert_eq!(menu.items[6].action, PauseMenuAction::Resume);
        assert_eq!(menu.items[6].column, PauseColumn::NavigationOne);
    }

    /// Подстраницы возвращаются к своей родительской странице.
    #[test]
    fn subpages_back_to_parent() {
        let graphics = PauseMenu::graphics();
        assert_eq!(
            graphics.items.last().unwrap().action,
            PauseMenuAction::Navigate(PauseMenuPage::Game)
        );
        let quit = PauseMenu::quit(false, true);
        assert_eq!(quit.items[1].icon, "i-exit_to_windows");
    }

    /// Подтверждение хранит метод и возвращаемую страницу.
    #[test]
    fn confirmation_remembers_method() {
        let menu = PauseMenu::confirmation(PauseMenuPage::Quit, 12, ConfirmMethod::QuitToMainMenu);
        assert_eq!(menu.title, 12);
        assert_eq!(
            menu.items[0].action,
            PauseMenuAction::Confirm {
                back: PauseMenuPage::Quit,
                title: 12,
                method: ConfirmMethod::QuitToMainMenu
            }
        );
        assert_eq!(menu.labels[0].text, LabelText::Id(15));
    }

    /// Страница звука: слайдеры и чекбоксы в порядке Java `buildSound`,
    /// начальные значения — из настроек; применение пишет значения
    /// страницы в настройки (`applySound`).
    #[test]
    fn sound_page_carries_settings_and_applies_back() {
        let settings = crate::menu::MenuSettings {
            master_volume: 0.9,
            music_volume: 0.4,
            voice_volume: 0.8,
            sfx_volume: 0.3,
            music_enabled: false,
            voice_enabled: true,
            sfx_enabled: false,
            ..Default::default()
        };
        let menu = PauseMenu::sound(&settings);
        let ids: Vec<&str> = menu.slider_rows.iter().map(|row| row.id).collect();
        assert_eq!(ids, ["masterVolume", "voiceVolume", "musicVolume", "sfxVolume"]);
        assert_eq!(menu.slider_rows[0].value, 0.9);
        assert_eq!(menu.slider_rows[0].checkbox, None);
        assert_eq!(menu.slider_rows[1].checkbox.map(|c| c.checked), Some(true));
        assert_eq!(menu.slider_rows[2].checkbox.map(|c| c.checked), Some(false));
        assert_eq!(menu.slider_rows[3].checkbox.map(|c| c.checked), Some(false));
        let mut applied = crate::menu::MenuSettings::default();
        apply_sound_page(&menu, &mut applied);
        assert_eq!(applied.master_volume, 0.9);
        assert_eq!(applied.voice_volume, 0.8);
        assert_eq!(applied.music_volume, 0.4);
        assert_eq!(applied.sfx_volume, 0.3);
        assert!(applied.voice_enabled);
        assert!(!applied.music_enabled);
        assert!(!applied.sfx_enabled);
    }

    /// Дропдаун `audioOutputMode`: подпись и выбор из настроек, применение
    /// пишет выбранный режим обратно (`applySound`).
    #[test]
    fn sound_page_dropdown_carries_output_mode_and_applies_back() {
        let settings = crate::menu::MenuSettings {
            audio_output_mode: crate::menu::AudioOutputMode::Speakers,
            ..crate::menu::MenuSettings::default()
        };
        let menu = PauseMenu::sound(&settings);
        let [dropdown] = menu.dropdown_rows.as_slice() else {
            panic!("страница звука: один дропдаун audioOutputMode");
        };
        assert_eq!(dropdown.id, "audioOutputMode");
        assert_eq!(dropdown.label, "Spatial audio");
        assert_eq!(
            dropdown.options,
            ["Auto", "Headphones (HRTF)", "Speakers"]
        );
        assert_eq!(dropdown.selected, 2);

        let mut applied = crate::menu::MenuSettings::default();
        apply_sound_page(&menu, &mut applied);
        assert_eq!(
            applied.audio_output_mode,
            crate::menu::AudioOutputMode::Speakers
        );

        // Клик листает варианты по кругу; применение пишет листнутый.
        let mut menu = menu;
        menu.dropdown_rows[0].selected = (menu.dropdown_rows[0].selected + 1) % 3;
        apply_sound_page(&menu, &mut applied);
        assert_eq!(
            applied.audio_output_mode,
            crate::menu::AudioOutputMode::Auto
        );
    }
}
