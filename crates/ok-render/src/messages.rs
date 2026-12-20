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

/// Two sources use the same narration channel in SoundState. Only the level
/// variant owns cinematic subtitles; the HUD message uses its source's dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Narration {
    Level { id: u32, show_text: bool },
    Mentor(u32),
}

impl Narration {
    pub(crate) fn id(self) -> u32 {
        match self {
            Self::Level { id, .. } | Self::Mentor(id) => id,
        }
    }

    pub(crate) fn category(self, level_category: &str) -> &str {
        match self {
            Self::Level { .. } => level_category,
            Self::Mentor(_) => ok_audio::archive::SPEECH_MENTOR,
        }
    }

    /// Java looks up the signed speech id minus one, not entry zero for id zero.
    pub(crate) fn text(self, level: &LevelTexts, mentor: &LevelTexts) -> String {
        let (table, bundle) = match self {
            Self::Level { .. } => (level, "level"),
            Self::Mentor(_) => (mentor, "speech"),
        };
        let index = (self.id() as i32).wrapping_sub(1);
        u32::try_from(index)
            .ok()
            .and_then(|key| table.text(key))
            .unwrap_or_else(|| format!("${{{bundle}.{index}}}"))
    }
}

/// SoundState.attachSpeech + update. Poll the audio worker only while somebody
/// waits; a pending voice never replaces the subtitle of an active one.
#[derive(Debug, Default)]
pub(crate) struct NarrationQueue {
    waiting: std::collections::VecDeque<Narration>,
    active: Option<ok_audio::SoundHandle>,
}

impl NarrationQueue {
    pub(crate) fn enqueue(&mut self, line: Narration, enabled: bool, category_exists: bool) {
        if enabled && category_exists {
            self.waiting.push_back(line);
        }
    }

    pub(crate) fn update(
        &mut self,
        is_playing: impl FnOnce(ok_audio::SoundHandle) -> bool,
        start: impl FnOnce(Narration) -> ok_audio::SoundHandle,
    ) -> Option<Narration> {
        if self.waiting.is_empty() || self.active.is_some_and(is_playing) {
            return None;
        }
        let line = self.waiting.pop_front()?;
        let handle = start(line);
        self.active = (!handle.is_none()).then_some(handle);
        self.active.map(|_| line)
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

impl SystemMessage {
    /// Nifty onActive for unread messages is independent of script flashes.
    pub(crate) fn icon_frame(&self, hovered: bool, pulse_ms: u64) -> u8 {
        if hovered {
            1
        } else if self.unread && (pulse_ms / 500).is_multiple_of(2) {
            2
        } else {
            0
        }
    }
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
        Self::try_load(dk2_root, name).unwrap_or_default()
    }

    /// Follow GameLevel's briefing metadata first, with packaged aliases
    /// retained only as fallbacks.
    pub(crate) fn load_briefing(dk2_root: &Path, level: &ok_assets::kwd::LevelInfo) -> Self {
        level.briefing_bundle_names().iter()
            .find_map(|name| Self::try_load(dk2_root, name).filter(|file| !file.entries.is_empty()))
            .unwrap_or_default()
    }

    fn try_load(dk2_root: &Path, name: &str) -> Option<Self> {
        let relative = PathBuf::from("Data/Text/Default").join(format!("{name}.str"));
        let path = ok_assets::kwd::resolve_real_file_name(dk2_root, &relative)
            .unwrap_or_else(|_| dk2_root.join(relative));
        match StrFile::open(&path) {
            Ok(file) => Some(Self {
                entries: file
                    .entries
                    .into_iter()
                    .filter_map(|(index, text)| {
                        u32::try_from(index).ok().map(|index| (index, text))
                    })
                    .collect(),
            }),
            Err(error) => {
                log::debug!("сообщения: бандл {}: {error}", path.display());
                None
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

    #[test]
    fn speech_is_fifo_across_sources_and_publishes_only_on_successful_start() {
        use ok_audio::SoundHandle;
        let mut queue = NarrationQueue::default();
        let first = Narration::Level { id: 10, show_text: true };
        let second = Narration::Mentor(11);
        let third = Narration::Level { id: 12, show_text: false };
        queue.enqueue(first, false, true);  // disabled voice
        queue.enqueue(second, true, false); // absent category
        assert_eq!(queue.update(|_| panic!(), |_| panic!()), None);
        for line in [first, second, third] {
            queue.enqueue(line, true, true);
        }
        let handle = SoundHandle(42, 1);
        assert_eq!(queue.update(|_| panic!(), |line| { assert_eq!(line, first); handle }), Some(first));
        assert_eq!(queue.update(|h| { assert_eq!(h, handle); true }, |_| panic!()), None);
        // The middle clip fails. It produces no HUD notification and doesn't
        // prevent the last speech from being attempted on the following frame.
        assert_eq!(queue.update(|_| false, |line| { assert_eq!(line, second); SoundHandle::NONE }), None);
        assert_eq!(queue.update(|_| panic!(), |line| { assert_eq!(line, third); handle }), Some(third));
        assert_eq!(queue.update(|_| panic!(), |_| panic!()), None);
    }

    #[test]
    fn speech_uses_the_correct_dictionary_and_category_for_each_source() {
        let level = LevelTexts { entries: HashMap::from([(4, "mission".into())]) };
        let mentor = LevelTexts { entries: HashMap::from([(4, "mentor".into())]) };
        let line = Narration::Level { id: 5, show_text: true };
        assert_eq!(line.category("SPEECH_LEVEL9"), "SPEECH_LEVEL9");
        assert_eq!(line.text(&level, &mentor), "mission");
        assert_eq!(Narration::Mentor(5).category("SPEECH_LEVEL9"), "SPEECH_MENTOR");
        assert_eq!(Narration::Mentor(5).text(&level, &mentor), "mentor");
        assert_eq!(Narration::Mentor(0).text(&level, &mentor), "${speech.-1}");
    }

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

    #[test]
    fn unread_message_pulses_without_a_script_flash_and_stops_when_read() {
        let mut message = SystemMessage {
            kind: MessageType::Info,
            text: "Dig to the portal".into(),
            created_ms: 0,
            unread: true,
        };
        assert_eq!(message.icon_frame(false, 0), 2);
        assert_eq!(message.icon_frame(false, 500), 0);
        assert_eq!(message.icon_frame(false, 1000), 2);
        assert_eq!(message.icon_frame(true, 1000), 1);
        message.unread = false;
        assert_eq!(message.icon_frame(false, 1000), 0);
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
