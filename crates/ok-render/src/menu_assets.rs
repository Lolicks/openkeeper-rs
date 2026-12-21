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
use ok_assets::textures::LoadingScreenFile;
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
const ENGINE_WAD: &str = "Data/EngineTextures.WAD";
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
    /// Тексты `Text.str` для menu.N и ручных числовых подписей.
    pub texts: HashMap<u32, String>,
    localized: HashMap<String, HashMap<u32, String>>,
    /// Логотип `(ширина, высота, пиксели 0xRRGGBBAA)`; `None`, если нет.
    pub logo: Option<(u32, u32, Vec<u32>)>,
    /// Каталог `Data/Text/Default` — откуда читаются STR-бандлы уровней.
    text_dir: PathBuf,
    /// `Data/FrontEnd.WAD` — картинки целей брифинга.
    frontend_wad: PathBuf,
    engine_wad: PathBuf,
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
        let text_dir = game_file(dk2_root, TEXT_DIR);

        let mut fonts = Vec::with_capacity(FONT_FILES.len());
        for &(face, size, file) in &FONT_FILES {
            let path = text_dir.join(file);
            fonts.push(load_font(&path, face, size)?);
        }

        let texts = load_texts(&game_file(&text_dir, "Text.str"))?;
        let localized = optional_bundles(&text_dir);

        let frontend_wad = game_file(dk2_root, FRONTEND_WAD);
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
            localized,
            logo,
            text_dir,
            frontend_wad,
            engine_wad: game_file(dk2_root, ENGINE_WAD),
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
        load_texts(&game_file(&self.text_dir, &format!("{name}.str")))
    }

    /// Resolves the same distinct names registered by Main.setupNiftyResourceBundles.
    pub fn substitute(&self, text: &str) -> String {
        substitute_with(text, |bundle, index| {
            if bundle == "menu" {
                self.texts.get(&index)
            } else {
                self.localized.get(bundle)?.get(&index)
            }
        })
    }

    /// Images in Java's converted Textures tree are relative archive
    /// entries in FrontEnd or EngineTextures; loading screens can be .444.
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

    fn read_frontend_image(&self, name: &str) -> Option<(u32, u32, Vec<u32>)> {
        let candidates = wad_image_candidates(name);
        for path in [&self.frontend_wad, &self.engine_wad] {
            let wad = match WadFile::open(path) {
                Ok(wad) => wad,
                Err(error) => {
                    log::debug!("меню: {}: {error}", path.display());
                    continue;
                }
            };
            for candidate in &candidates {
                let Some(entry) = wad.wad_file_entries()
                    .find(|entry| normalize_wad_name(entry) == *candidate)
                else {
                    continue;
                };
                match wad.get_file_data(entry).ok().and_then(|bytes| decode_wad_image(&bytes, entry)) {
                    Some(image) => return Some(image),
                    None => log::warn!("меню: некорректная картинка {entry} в {}", path.display()),
                }
            }
        }
        None
    }
}

fn game_file(root: &Path, relative: &str) -> PathBuf {
    ok_assets::kwd::resolve_real_file_name(root, Path::new(relative))
        .unwrap_or_else(|_| root.join(relative))
}

fn decode_wad_image(bytes: &[u8], entry: &str) -> Option<(u32, u32, Vec<u32>)> {
    if normalize_wad_name(entry).ends_with(".444") {
        let image = LoadingScreenFile::parse(bytes).ok()?.image;
        // PNG decoding returns RGBA; the existing menu uploader accepts it.
        Some((image.width, image.height, image.pixels.into_iter().map(|p| p.rotate_left(8)).collect()))
    } else {
        decode_png_rgba(bytes, entry).ok()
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

fn wad_image_candidates(name: &str) -> Vec<String> {
    let name = normalize_wad_name(name);
    let relative = name.strip_prefix("textures/").unwrap_or(&name);
    let mut wanted = vec![name.clone()];
    if relative != name {
        wanted.push(relative.to_owned());
    }
    // Keep an existing PNG preferred within each archive; also accept both
    // relative (normal) and prefixed (repacked) loading-screen assets.
    for png in wanted.clone() {
        if let Some(stem) = png.strip_suffix(".png") {
            wanted.push(format!("{stem}.444"));
        }
    }
    wanted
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

fn optional_bundles(text_dir: &Path) -> HashMap<String, HashMap<u32, String>> {
    let paths = [("speech".to_string(), "Speech.str".to_string())]
        .into_iter()
        .chain((1..=6).map(|index| {
            (format!("mpd{index}"), format!("LEVELMPD{index}_BRIEFING.str"))
        }));
    paths.filter_map(|(alias, filename)| {
        let path = game_file(text_dir, &filename);
        match load_texts(&path) {
            Ok(bundle) => Some((alias, bundle)),
            Err(error) => {
                log::debug!("меню: {error}");
                None
            }
        }
    }).collect()
}

/// Resolve placeholders for consumers that only use the numeric menu table.
pub fn substitute(text: &str, texts: &HashMap<u32, String>) -> String {
    substitute_with(text, |bundle, index| (bundle == "menu").then(|| texts.get(&index)).flatten())
}

fn substitute_with<'a>(text: &str, resolve: impl Fn(&str, u32) -> Option<&'a String>) -> String {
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
        let value = if key == "PROP.VERSION" {
            Some(env!("CARGO_PKG_VERSION"))
        } else {
            key.split_once('.')
                .and_then(|(bundle, index)| resolve(bundle, index.parse().ok()?))
                .map(String::as_str)
        };
        match value {
            Some(value) => out.push_str(value),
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
    fn loading_screen_finds_and_decodes_444_from_engine_archive() {
        // 8x8, no alpha. Each color channel has an 8-bit DC value and
        // the two-bit 10 end-of-block code. A second word pads look-ahead.
        let texture_words = [(2u32 << 22) | (2 << 12) | (2 << 2), 0];
        let mut texture: Vec<u8> = [8u16, 8].into_iter().flat_map(u16::to_le_bytes).collect();
        texture.extend(0u32.to_le_bytes());
        texture.extend(texture_words.into_iter().flat_map(u32::to_le_bytes));

        let directory = std::env::temp_dir().join(format!("openkeeper-444-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let engine_wad = directory.join("EngineTextures.WAD");
        let entry = b"LoadingScreen\\LoadingScreen800x600.444";
        let name_offset = 0x80u32;
        let mut archive = b"DWFB".to_vec();
        archive.extend(2u32.to_le_bytes());
        archive.resize(0x48, 0);
        for word in [1u32, name_offset, entry.len() as u32, 0,
            0, name_offset, entry.len() as u32, name_offset + entry.len() as u32,
            texture.len() as u32, 0, texture.len() as u32, 0, 0, 0,
        ] {
            archive.extend(word.to_le_bytes());
        }
        archive.extend(entry);
        archive.extend(texture);
        std::fs::write(&engine_wad, archive).unwrap();

        let assets = MenuAssets {
            fonts: Vec::new(), texts: HashMap::new(), localized: HashMap::new(), logo: None,
            text_dir: directory.clone(), frontend_wad: directory.join("absent.wad"),
            engine_wad, images: RefCell::new(HashMap::new()),
        };
        let (w, h, pixels) = assets.frontend_image("Textures/LoadingScreen/LoadingScreen800x600.png")
            .expect("decode the stock .444 entry via the converted PNG key");
        assert_eq!((w, h, pixels.len()), (8, 8, 64));
        assert!(pixels.iter().all(|pixel| pixel & 0xff == 0xff));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn accepts_both_stock_and_repacked_wad_image_names() {
        assert_eq!(
            wad_image_candidates("Textures\\LoadingScreen\\LoadingScreen1600x1200.PNG"),
            [
                "textures/loadingscreen/loadingscreen1600x1200.png",
                "loadingscreen/loadingscreen1600x1200.png",
                "textures/loadingscreen/loadingscreen1600x1200.444",
                "loadingscreen/loadingscreen1600x1200.444",
            ],
        );
    }

    #[test]
    fn resolves_menu_speech_and_mpd_by_bundle_even_when_ids_collide() {
        let assets = MenuAssets {
            fonts: Vec::new(),
            texts: HashMap::from([(0, "menu name".into()), (1417, "wrong film title".into())]),
            localized: HashMap::from([
                ("speech".into(), HashMap::from([(1417, "Right film title".into())])),
                ("mpd1".into(), HashMap::from([(0, "Pet Dungeon title".into())])),
            ]),
            logo: None, text_dir: PathBuf::new(), frontend_wad: PathBuf::new(),
            engine_wad: PathBuf::new(), images: RefCell::new(HashMap::new()),
        };
        assert_eq!(assets.substitute("${menu.0} / ${speech.1417} / ${mpd1.0}"),
            "menu name / Right film title / Pet Dungeon title");
        assert_eq!(assets.substitute("${mpd2.0} ${speech.0}"), "${mpd2.0} ${speech.0}");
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
