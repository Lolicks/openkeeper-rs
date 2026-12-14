//! Ассеты главного меню DK2: шрифты фронтенда, тексты и логотип.
//!
//! Порт загрузки интерфейсных ресурсов OpenKeeper (Nifty-меню):
//! * `Data/Text/Default/FONT_FRONTEND*.bf4` -> [`ok_assets::bf4::Bf4File`]
//!   и [`ok_assets::font::FontAsset`] (грани `Frontend14`, `Frontend20`,
//!   `Frontend28`, `Frontend36`);
//! * `Data/Text/Default/Text.str` (рядом `MBToUni.dat`) -> карта текстов по
//!   числовому индексу; [`substitute`] разворачивает `${menu.N}`,
//!   `${speech.N}` и `${PROP.VERSION}`;
//! * `Data/FrontEnd.WAD`, запись `Logo.png` -> PNG в RGBA-пиксели.
//!
//! Файлы установки нужны только [`MenuAssets::load`]; unit-тесты покрывают
//! лишь [`substitute`] и не требуют установленного Dungeon Keeper 2.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::io::Cursor as IoCursor;
use std::path::{Path, PathBuf};

use ok_assets::bf4::{Bf4Error, Bf4File};
use ok_assets::font::FontAsset;
use ok_assets::str::{StrError, StrFile};
use ok_assets::wad::{WadError, WadFile};

/// Шрифты главного меню: (имя грани, размер, имя файла BF4).
const FONT_FILES: [(&str, u32, &str); 4] = [
    ("Frontend14", 14, "FONT_FRONTEND14.bf4"),
    ("Frontend20", 20, "FONT_FRONTEND20.bf4"),
    ("Frontend28", 28, "FONT_FRONTEND28.bf4"),
    ("Frontend36", 36, "FONT_FRONTEND36.bf4"),
];

/// Подпапка установки DK2 с текстами и шрифтами фронтенда.
const TEXT_DIR: &str = "Data/Text/Default";
/// WAD с логотипом и прочими изображениями фронтенда.
const FRONTEND_WAD: &str = "Data/FrontEnd.WAD";
/// Имя записи логотипа внутри `FrontEnd.WAD`.
const LOGO_ENTRY: &str = "Logo.png";

/// Ошибка загрузки ассетов меню.
#[derive(Debug)]
pub enum MenuAssetsError {
    /// Не удалось прочитать файл установки.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// BF4-шрифт не разобрался.
    Font { path: PathBuf, source: Bf4Error },
    /// `Text.str` или `MBToUni.dat` не разобрались.
    Text { path: PathBuf, source: StrError },
    /// `FrontEnd.WAD` не открылся или не отдал запись.
    Wad { path: PathBuf, source: WadError },
    /// PNG-логотип не декодировался.
    Png { name: String, message: String },
}

impl fmt::Display for MenuAssetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "не удалось прочитать {}: {source}", path.display())
            }
            Self::Font { path, source } => {
                write!(f, "BF4 {}: {source}", path.display())
            }
            Self::Text { path, source } => {
                write!(f, "тексты {}: {source}", path.display())
            }
            Self::Wad { path, source } => {
                write!(f, "WAD {}: {source}", path.display())
            }
            Self::Png { name, message } => write!(f, "PNG {name}: {message}"),
        }
    }
}

impl std::error::Error for MenuAssetsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Font { source, .. } => Some(source),
            Self::Text { source, .. } => Some(source),
            Self::Wad { source, .. } => Some(source),
            Self::Png { .. } => None,
        }
    }
}

/// Изображение меню: ширина, высота и пиксели ARGB.
type MenuImage = (u32, u32, Vec<u32>);

/// Загруженные ассеты главного меню.
#[derive(Debug, Clone)]
pub struct MenuAssets {
    /// Шрифты `(имя грани, актив)` в порядке 14, 20, 28, 36.
    pub fonts: Vec<(String, FontAsset)>,
    /// Тексты `Text.str` по числовому индексу (`menu.N`/`speech.N` -> `N`).
    pub texts: HashMap<u32, String>,
    /// Логотип `(ширина, высота, пиксели 0xRRGGBBAA)`; `None`, если нет.
    pub logo: Option<(u32, u32, Vec<u32>)>,
    /// Каталог `Data/Text/Default` — откуда читаются STR-бандлы уровней.
    text_dir: PathBuf,
    /// `Data/FrontEnd.WAD` — картинки целей брифинга.
    frontend_wad: PathBuf,
    /// Кеш изображений FrontEnd.WAD по запрошенному имени записи.
    images: RefCell<HashMap<String, Option<MenuImage>>>,
}

impl MenuAssets {
    /// Загрузить ассеты из корня установки DK2.
    ///
    /// Шрифты и тексты обязательны: без них меню не нарисовать. Логотип
    /// необязателен — при отсутствии или ошибке он будет `None` (с
    /// предупреждением в лог), чтобы меню всё равно запустилось.
    pub fn load(dk2_root: &Path) -> Result<Self, MenuAssetsError> {
        let text_dir = dk2_root.join(TEXT_DIR);

        let mut fonts = Vec::with_capacity(FONT_FILES.len());
        for &(face, size, file) in &FONT_FILES {
            let path = text_dir.join(file);
            fonts.push(load_font(&path, face, size)?);
        }

        let texts = load_texts(&text_dir.join("Text.str"))?;

        let frontend_wad = dk2_root.join(FRONTEND_WAD);
        let logo = match load_logo(&frontend_wad) {
            Ok(logo) => logo,
            Err(error) => {
                log::warn!("меню: логотип не загружен: {error}");
                None
            }
        };

        Ok(Self {
            fonts,
            texts,
            logo,
            text_dir,
            frontend_wad,
            images: RefCell::new(HashMap::new()),
        })
    }

    /// Прочитать STR-бандл `Data/Text/Default/<name>.str` (кодовая страница
    /// `MBToUni.dat` лежит рядом) в карту «индекс -> текст».
    ///
    /// Имя бандла — без расширения, например `LEVEL1_BRIEFING`. Ошибка
    /// (нет файла, битый заголовок) означает, что брифинга нет.
    pub fn load_str_bundle(
        &self,
        name: &str,
    ) -> Result<HashMap<u32, String>, MenuAssetsError> {
        load_texts(&self.text_dir.join(format!("{name}.str")))
    }

    /// Достать PNG из `Data/FrontEnd.WAD` и декодировать в RGBA-пиксели
    /// `(ширина, высота, 0xRRGGBBAA)`.
    ///
    /// Разделители пути и регистр не важны: записи WAD на Windows хранят
    /// `\`, а Nifty-имена используют `/`. Результат кешируется по
    /// запрошенному имени; `None` — записи нет или PNG не декодировался.
    pub fn frontend_image(&self, name: &str) -> Option<(u32, u32, Vec<u32>)> {
        if let Some(cached) = self.images.borrow().get(name) {
            return (*cached).clone();
        }
        let image = self.read_frontend_image(name);
        self.images
            .borrow_mut()
            .insert(name.to_string(), image.clone());
        image
    }

    /// Загрузка одного изображения FrontEnd.WAD без учёта кеша.
    fn read_frontend_image(&self, name: &str) -> Option<(u32, u32, Vec<u32>)> {
        let wad = match WadFile::open(&self.frontend_wad) {
            Ok(wad) => wad,
            Err(error) => {
                log::warn!("меню: FrontEnd.WAD: {error}");
                return None;
            }
        };
        let Some(entry) = find_wad_entry(&wad, name) else {
            log::warn!("меню: в FrontEnd.WAD нет {name}");
            return None;
        };
        let bytes = match wad.get_file_data(&entry) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::warn!("меню: {entry}: {error}");
                return None;
            }
        };
        match decode_png_rgba(&bytes, &entry) {
            Ok(image) => Some(image),
            Err(error) => {
                log::warn!("меню: {error}");
                None
            }
        }
    }
}

/// Нормализованное имя записи WAD: `/` и `\` — к одному виду, без регистра.
fn normalize_wad_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c == '/' || c == '\\' {
                '/'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

/// Найти запись WAD по имени без учёта регистра и вида разделителей.
fn find_wad_entry(wad: &WadFile, name: &str) -> Option<String> {
    let wanted = normalize_wad_name(name);
    wad.wad_file_entries()
        .find(|candidate| normalize_wad_name(candidate) == wanted)
        .map(|candidate| candidate.to_string())
}

/// Разобрать один BF4-шрифт в `FontAsset` с именем грани `face`.
fn load_font(
    path: &Path,
    face: &str,
    size: u32,
) -> Result<(String, FontAsset), MenuAssetsError> {
    let data = std::fs::read(path).map_err(|source| MenuAssetsError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let bf4 = Bf4File::parse(&data).map_err(|source| MenuAssetsError::Font {
        path: path.to_path_buf(),
        source,
    })?;
    // `file_name` задаёт face в .fnt: "Frontend14.png" -> face="Frontend14".
    let asset = FontAsset::build(&bf4, size, &format!("{face}.png"));
    Ok((face.to_string(), asset))
}

/// Прочитать `Text.str` (кодовая страница `MBToUni.dat` лежит рядом).
fn load_texts(path: &Path) -> Result<HashMap<u32, String>, MenuAssetsError> {
    let str_file = StrFile::open(path).map_err(|source| MenuAssetsError::Text {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(str_file
        .entries
        .into_iter()
        .filter_map(|(index, text)| {
            u32::try_from(index)
                .ok()
                .map(|index| (index, text))
        })
        .collect())
}

/// Достать `Logo.png` из `FrontEnd.WAD` и декодировать его.
///
/// `Ok(None)` — WAD или запись отсутствуют; `Err` — файл есть, но испорчен.
fn load_logo(
    wad_path: &Path,
) -> Result<Option<(u32, u32, Vec<u32>)>, MenuAssetsError> {
    if !wad_path.is_file() {
        log::warn!("меню: нет {}", wad_path.display());
        return Ok(None);
    }

    let wad = WadFile::open(wad_path).map_err(|source| MenuAssetsError::Wad {
        path: wad_path.to_path_buf(),
        source,
    })?;

    // Имена в WAD могут отличаться регистром — ищем точное, затем без регистра.
    let mut entry = wad.wad_file_entries().find(|name| *name == LOGO_ENTRY);
    if entry.is_none() {
        entry = wad
            .wad_file_entries()
            .find(|name| name.eq_ignore_ascii_case(LOGO_ENTRY));
    }
    let Some(entry) = entry else {
        log::warn!(
            "меню: в {} нет записи {LOGO_ENTRY}",
            wad_path.display()
        );
        return Ok(None);
    };
    let entry = entry.to_string();

    let bytes = wad
        .get_file_data(&entry)
        .map_err(|source| MenuAssetsError::Wad {
            path: wad_path.to_path_buf(),
            source,
        })?;
    let (width, height, pixels) = decode_png_rgba(&bytes, &entry)?;
    Ok(Some((width, height, pixels)))
}

/// Декодировать PNG в `(ширина, высота, пиксели 0xRRGGBBAA)`.
///
/// `EXPAND` разворачивает палитру и tRNS, поэтому RGBA приходит готовым;
/// RGB/градации серого дополняются непрозрачной альфой.
fn decode_png_rgba(
    bytes: &[u8],
    name: &str,
) -> Result<(u32, u32, Vec<u32>), MenuAssetsError> {
    let bad = |message: String| MenuAssetsError::Png {
        name: name.to_string(),
        message,
    };

    let mut decoder = png::Decoder::new(IoCursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| bad(e.to_string()))?;
    let buffer_size = reader
        .output_buffer_size()
        .ok_or_else(|| bad("недопустимый размер PNG".to_string()))?;
    let mut buffer = vec![0u8; buffer_size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|e| bad(e.to_string()))?;

    let (color, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight {
        return Err(bad(format!("неподдерживаемая битность {depth:?}")));
    }

    let data = &buffer[..info.buffer_size()];
    let pixels: Vec<u32> = match color {
        png::ColorType::Rgba => data
            .as_chunks::<4>().0
            .iter()
            .map(|p| {
                (u32::from(p[0]) << 24)
                    | (u32::from(p[1]) << 16)
                    | (u32::from(p[2]) << 8)
                    | u32::from(p[3])
            })
            .collect(),
        png::ColorType::Rgb => data
            .as_chunks::<3>().0
            .iter()
            .map(|p| {
                (u32::from(p[0]) << 24)
                    | (u32::from(p[1]) << 16)
                    | (u32::from(p[2]) << 8)
                    | 0xFF
            })
            .collect(),
        png::ColorType::Grayscale => data
            .iter()
            .map(|&v| {
                let v = u32::from(v);
                (v << 24) | (v << 16) | (v << 8) | 0xFF
            })
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>().0
            .iter()
            .map(|p| {
                let (v, a) = (u32::from(p[0]), u32::from(p[1]));
                (v << 24) | (v << 16) | (v << 8) | a
            })
            .collect(),
        png::ColorType::Indexed => {
            return Err(bad("палитра не развёрнута".to_string()));
        }
    };

    Ok((info.width, info.height, pixels))
}

/// Заменить плейсхолдеры `${menu.N}`, `${speech.N}` и `${PROP.VERSION}`.
///
/// `N` — числовой ключ в [`MenuAssets::texts`]. Неизвестные плейсхолдеры
/// (включая `N`, которого нет в карте) остаются в тексте как есть, чтобы
/// вызывающий код мог показать их или подставить позже.
pub fn substitute(text: &str, texts: &HashMap<u32, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            // Незакрытый плейсхолдер — не трогаем остаток строки.
            out.push_str(&rest[start..]);
            return out;
        };

        let key = &after[..end];
        match expand_placeholder(key, texts) {
            Some(value) => out.push_str(&value),
            None => {
                out.push_str("${");
                out.push_str(key);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }

    out.push_str(rest);
    out
}

/// Значение одного плейсхолдера без `${` и `}`.
fn expand_placeholder(key: &str, texts: &HashMap<u32, String>) -> Option<String> {
    if key == "PROP.VERSION" {
        return Some(env!("CARGO_PKG_VERSION").to_string());
    }

    let index = key
        .strip_prefix("menu.")
        .or_else(|| key.strip_prefix("speech."))?
        .parse::<u32>()
        .ok()?;
    texts.get(&index).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_texts() -> HashMap<u32, String> {
        HashMap::from([
            (71, "Single Player".to_string()),
            (72, "Multiplayer".to_string()),
            (134, "Credits".to_string()),
        ])
    }

    #[test]
    fn replaces_menu_and_speech_placeholders() {
        let texts = sample_texts();
        assert_eq!(substitute("${menu.71}", &texts), "Single Player");
        assert_eq!(substitute("${speech.72}", &texts), "Multiplayer");
        assert_eq!(substitute("${menu.134}", &texts), "Credits");
    }

    #[test]
    fn replaces_prop_version() {
        let texts = HashMap::new();
        assert_eq!(
            substitute("Version ${PROP.VERSION}", &texts),
            format!("Version {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn keeps_unknown_placeholders() {
        let texts = sample_texts();
        assert_eq!(substitute("${menu.999}", &texts), "${menu.999}");
        assert_eq!(substitute("${speech.999}", &texts), "${speech.999}");
        assert_eq!(substitute("${other.1}", &texts), "${other.1}");
        assert_eq!(substitute("${menu.abc}", &texts), "${menu.abc}");
    }

    #[test]
    fn replaces_every_occurrence_in_mixed_text() {
        let texts = sample_texts();
        assert_eq!(
            substitute("${menu.71} / ${menu.72} / ${menu.71}!", &texts),
            "Single Player / Multiplayer / Single Player!"
        );
    }

    #[test]
    fn leaves_plain_text_and_unclosed_placeholder() {
        let texts = sample_texts();
        assert_eq!(substitute("no placeholders", &texts), "no placeholders");
        assert_eq!(
            substitute("broken ${menu.71", &texts),
            "broken ${menu.71"
        );
    }

    #[test]
    fn substitutes_version_only_when_key_matches_exactly() {
        let texts = HashMap::new();
        assert_eq!(
            substitute("${prop.version}", &texts),
            "${prop.version}"
        );
        assert_eq!(
            substitute("${PROP.VERSION.extra}", &texts),
            "${PROP.VERSION.extra}"
        );
    }
}
