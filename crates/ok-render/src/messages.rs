//! Сообщения уровня, речь и субтитры (`SystemMessageState`,
//! `MessageBoxControl`, `SoundState.attachLevelSpeech`,
//! `PlayerScreenController.setCinematicText`).
//!
//! Java раскладывает сообщение на три части:
//! - очередь иконок `#systemMessages` в HUD (`addMessageIcon`), у каждой
//!   иконки текст-подсказка и срок жизни 60 секунд (`MESSAGE_LIFETIME`);
//! - окно `messageBox` (`MessageBoxControl`): текст и кнопки; открывается
//!   кликом по иконке, кнопка EXIT убирает иконку, TICK просто закрывает;
//! - субтитр `cinematic` (`setCinematicText`): строка `speechText` на экране
//!   полос widescreen.
//!
//! Тексты берутся из STR-бандла уровня (`Interface/Texts/<LEVELn>.str`,
//! ключ `${level.<id>}`), имя бандла даёт `TextTable.getLevelDictFile`.
//! Речь играет категория уровня (`GameLevel.getSoundCategory`), а не
//! `SPEECH_MENTOR` как у ментора.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ok_assets::str::StrFile;

/// `SystemMessageState.MESSAGE_LIFETIME` (мс).
pub const MESSAGE_LIFETIME_MS: u64 = 60_000;

/// `SystemMessageState.MessageType` (`mt-<icon>-<index>.png`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageType {
    Info,
    Fight,
    Ally,
    AllyMsg,
    PlayerExit,
    Creature,
}

impl MessageType {
    /// Имя иконки в текстуре `Textures/GUI/Tabs/Messages/mt-<icon>-00.png`.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Fight => "fight",
            Self::Ally => "ally",
            Self::AllyMsg => "allymsg",
            Self::PlayerExit => "playerexit",
            Self::Creature => "creature",
        }
    }

    /// Текстура иконки; `index` 00/01/02 — обычная/наведение/активная.
    pub fn texture(self, index: u8) -> String {
        format!(
            "Textures/GUI/Tabs/Messages/mt-{}-{index:02}.png",
            self.icon()
        )
    }
}

/// Одно сообщение в очереди (`SystemMessageControl`).
#[derive(Debug, Clone, PartialEq)]
pub struct SystemMessage {
    pub kind: MessageType,
    /// Готовый текст (уже подставлен из `${level.N}`).
    pub text: String,
    /// Создано в этот момент (мс от старта приложения), для срока жизни.
    pub created_ms: u64,
    /// Ещё не прочитано: иконка пульсирует (`unread`).
    pub unread: bool,
}

/// Состояние окна сообщений (`MessageBoxControl`): текст и источник.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MessageBox {
    pub text: String,
    /// Индекс сообщения, которое открыло окно (для кнопки EXIT).
    pub source: Option<usize>,
}

/// Словарь уровня: `Text.str`-бандл по имени (`LEVEL1`, `MULTIPLAYER`, ...).
#[derive(Debug, Default)]
pub struct LevelTexts {
    entries: HashMap<u32, String>,
}

impl LevelTexts {
    /// Загрузить бандл `Interface/Texts/<name>.str` из установки DK2.
    ///
    /// Отсутствие файла — обычный случай (DEMO, NONE): пустой словарь.
    pub fn load(dk2_root: &Path, name: Option<&str>) -> Self {
        let Some(name) = name else {
            return Self::default();
        };
        let path: PathBuf = dk2_root
            .join("Data")
            .join("Text")
            .join("Default")
            .join(format!("{name}.str"));
        match StrFile::open(&path) {
            Ok(file) => Self {
                entries: file
                    .entries
                    .into_iter()
                    .filter_map(|(index, text)| {
                        u32::try_from(index).ok().map(|index| (index, text))
                    })
                    .collect(),
            },
            Err(error) => {
                log::warn!("сообщения: бандл {}: {error}", path.display());
                Self::default()
            }
        }
    }

    /// Строка бандла по числовому индексу (`ResourceBundle.getString`).
    pub fn get(&self, index: u32) -> Option<&str> {
        self.entries.get(&index).map(String::as_str)
    }

    /// Строка бандла с `${level.N}` подстановками (`TextParserService`
    /// получает уже локализованный текст).
    pub fn text(&self, index: u32) -> Option<String> {
        let raw = self.get(index)?;
        Some(self.resolve(raw))
    }

    /// Подставить `${level.<id>}` в строку. Неизвестные ключи остаются как
    /// есть (Nifty не раскрывает их без ресурса).
    pub fn resolve(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("${") {
            let (head, tail) = rest.split_at(start);
            out.push_str(head);
            let Some(end) = tail.find('}') else {
                out.push_str(tail);
                rest = "";
                break;
            };
            let key = &tail[2..end];
            match key
                .strip_prefix("level.")
                .and_then(|id| id.parse::<u32>().ok())
                .and_then(|id| self.entries.get(&id))
            {
                Some(value) => out.push_str(value),
                None => out.push_str(&tail[..=end]),
            }
            rest = &tail[end + 1..];
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `${level.N}` подставляется, неизвестный ключ остаётся как есть.
    #[test]
    fn resolve_level_keys() {
        let texts = LevelTexts {
            entries: HashMap::from([(0u32, "Первое".to_string()), (17, "Второе".to_string())]),
        };
        assert_eq!(texts.resolve("${level.0}"), "Первое");
        assert_eq!(
            texts.resolve("a ${level.17} b ${level.99}"),
            "a Второе b ${level.99}"
        );
        assert_eq!(texts.resolve("без ключей"), "без ключей");
        assert_eq!(texts.resolve("${menu.3}"), "${menu.3}");
    }

    /// Иконки типов совпадают с именами Java-перечисления.
    #[test]
    fn message_icon_names() {
        assert_eq!(
            MessageType::Info.texture(0),
            "Textures/GUI/Tabs/Messages/mt-info-00.png"
        );
        assert_eq!(
            MessageType::AllyMsg.texture(2),
            "Textures/GUI/Tabs/Messages/mt-allymsg-02.png"
        );
    }
}
