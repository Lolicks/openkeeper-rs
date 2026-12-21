//! Кеш текстур: EngineTextures.dat/.dir (DCT-декодер) → RGBA для D3D9.
//!
//! Порт `ConvertTextures` (этап): имена ресурсов + "MM<мип>" → записи кеша.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use ok_assets::textures::{Dk2TextureDecoder, EngineTexturesFile};

/// Декодированная текстура: ширина, высота и пиксели ARGB.
type DecodedTexture = (u32, u32, Vec<u32>);

/// Кеш декодированных текстур (внутренняя мутабельность — get(&self)).
pub struct TextureCache {
    file: EngineTexturesFile,
    dat: Vec<u8>,
    decoder: RefCell<Dk2TextureDecoder>,
    decoded: RefCell<HashMap<String, DecodedTexture>>,
    /// Имя записи → индекс (точное и нижний регистр) — без линейного поиска.
    by_name: HashMap<String, usize>,
    by_name_lower: HashMap<String, usize>,
    /// База без мипа (`TorchMM0` → `Torch`) → индекс; предпочитается MM0.
    by_base: HashMap<String, usize>,
    by_base_lower: HashMap<String, usize>,
}

/// База имени без мип-суффикса `MM<цифра>` (`TorchMM0` → `Torch`).
fn mip_base(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    if bytes.len() <= 3 {
        return None;
    }
    let suffix = &bytes[bytes.len() - 3..];
    if suffix[0].eq_ignore_ascii_case(&b'M')
        && suffix[1].eq_ignore_ascii_case(&b'M')
        && suffix[2].is_ascii_digit()
    {
        return Some(&name[..name.len() - 3]);
    }
    None
}

/// Заканчивается ли имя на `MM0` (любой регистр).
fn is_mm0(name: &str) -> bool {
    name.len() > 3 && name[name.len() - 3..].eq_ignore_ascii_case("MM0")
}

/// Имя текстуры Nifty → имя записи `EngineTextures`.
///
/// Убирает ведущий `Textures/` и расширение `.png`, приводит `\` к `/`.
/// Регистр не меняется: точный поиск сам проверяет оба варианта.
fn normalize_texture_name(name: &str) -> Option<String> {
    let mut normalized = name.replace('\\', "/");
    let has_prefix = {
        let bytes = normalized.as_bytes();
        bytes.len() >= 9 && bytes[..9].eq_ignore_ascii_case(b"Textures/")
    };
    if has_prefix {
        normalized = normalized[9..].to_string();
    }
    normalized = normalized.trim_start_matches('/').to_string();
    let has_png = {
        let bytes = normalized.as_bytes();
        bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".png")
    };
    if has_png {
        normalized.truncate(normalized.len() - 4);
    }
    (!normalized.is_empty()).then_some(normalized)
}

impl TextureCache {
    /// `dk2_root` — корень установки DK2 (там лежит DK2TextureCache).
    pub fn open(dk2_root: &Path) -> Result<Self, String> {
        let dat = dk2_root
            .join("DK2TextureCache")
            .join("EngineTextures.dat");
        let file =
            EngineTexturesFile::open(&dat).map_err(|e| format!("EngineTextures: {e}"))?;
        let dat = std::fs::read(&dat).map_err(|e| format!("чтение .dat: {e}"))?;
        let mut by_name = HashMap::with_capacity(file.entries.len());
        let mut by_name_lower = HashMap::with_capacity(file.entries.len());
        let mut by_base: HashMap<String, usize> = HashMap::with_capacity(file.entries.len());
        let mut by_base_lower: HashMap<String, usize> =
            HashMap::with_capacity(file.entries.len());
        for (index, entry) in file.entries.iter().enumerate() {
            by_name.insert(entry.name.clone(), index);
            by_name_lower.insert(entry.name.to_ascii_lowercase(), index);
            // `TorchMM0` → база `Torch`: поиск по базе сразу даёт нужный мип.
            if let Some(base) = mip_base(&entry.name) {
                let prefer = is_mm0(&entry.name);
                let replace = match by_base.get(base) {
                    None => true,
                    Some(&existing) => prefer && !is_mm0(&file.entries[existing].name),
                };
                if replace {
                    by_base.insert(base.to_string(), index);
                }
                let lower = base.to_ascii_lowercase();
                let replace_lower = match by_base_lower.get(&lower) {
                    None => true,
                    Some(&existing) => prefer && !is_mm0(&file.entries[existing].name),
                };
                if replace_lower {
                    by_base_lower.insert(lower, index);
                }
            }
        }
        Ok(Self {
            file,
            dat,
            decoder: RefCell::new(Dk2TextureDecoder::new()),
            decoded: RefCell::new(HashMap::new()),
            by_name,
            by_name_lower,
            by_base,
            by_base_lower,
        })
    }

    /// Поиск записи по имени ресурса: точное имя → база с мипом (MM0 в
    /// приоритете). Порт разрешения имён `ConvertTextures`.
    ///
    /// Имена Nifty (`Textures/GUI/Windows/Bar-00.png`) не совпадают с
    /// записями `EngineTextures` (`GUI/Windows/Bar-00`), поэтому после
    /// точного поиска пробуется нормализованное имя без `Textures/` и `.png`.
    fn find_entry(&self, name: &str) -> Option<&ok_assets::textures::EngineTextureEntry> {
        if let Some(entry) = self.find_entry_exact(name) {
            return Some(entry);
        }
        let normalized = normalize_texture_name(name)?;
        if normalized != name {
            self.find_entry_exact(&normalized)
        } else {
            None
        }
    }

    /// Точный поиск по имени записи (с учётом мип-суффикса).
    fn find_entry_exact(
        &self,
        name: &str,
    ) -> Option<&ok_assets::textures::EngineTextureEntry> {
        if let Some(&index) = self.by_name.get(name) {
            return self.file.entries.get(index);
        }
        if let Some(&index) = self.by_base.get(name) {
            return self.file.entries.get(index);
        }
        let lower = name.to_ascii_lowercase();
        if let Some(&index) = self.by_name_lower.get(&lower) {
            return self.file.entries.get(index);
        }
        if let Some(&index) = self.by_base_lower.get(&lower) {
            return self.file.entries.get(index);
        }
        None
    }

    /// Пустой кеш: только для собранных вручную текстур (логотип меню).
    ///
    /// `Renderer` кэширует D3D-текстуры по имени, поэтому `put` и `get`
    /// работают и без установленного `EngineTextures.dat`.
    pub fn empty() -> Self {
        Self {
            file: EngineTexturesFile { entries: Vec::new() },
            dat: Vec::new(),
            decoder: RefCell::new(Dk2TextureDecoder::new()),
            decoded: RefCell::new(HashMap::new()),
            by_name: HashMap::new(),
            by_name_lower: HashMap::new(),
            by_base: HashMap::new(),
            by_base_lower: HashMap::new(),
        }
    }

    /// Есть ли запись с таким именем (без декодирования).
    ///
    /// Учитывает и текстуры, добавленные через [`TextureCache::put`]: иначе
    /// `ui_draw` отбросил бы команду логотипа, хотя пиксели уже в кеше.
    pub fn has(&self, name: &str) -> bool {
        if self.decoded.borrow().contains_key(name) {
            return true;
        }
        self.find_entry(name).is_some()
    }

    /// Source format, not whether the decoded ARGB happens to be opaque.
    /// Java's png exporter passes EngineTextureEntry.alphaFlag to ImageUtil,
    /// which explicitly chooses TYPE_INT_RGB versus TYPE_INT_ARGB.
    pub(crate) fn source_alpha_channel(&self, name: &str) -> Option<bool> {
        self.find_entry(name).map(|entry| entry.alpha_flag)
    }

    #[cfg(test)]
    pub(crate) fn put_test_engine_texture(&mut self, name: &str, alpha_flag: bool, pixel: u32) {
        self.by_name.insert(name.into(), self.file.entries.len());
        self.file.entries.push(ok_assets::textures::EngineTextureEntry {
            name: name.into(), alpha_flag, ..ok_assets::textures::EngineTextureEntry::default()
        });
        self.put(name, 1, 1, vec![pixel]);
    }

    /// Есть ли все кадры `prefix0..prefixN` (без декодирования).
    /// Порт проверки кадров атласа `TorchControl.createTexture`.
    pub fn has_frames(&self, prefix: &str, frames: usize) -> bool {
        (0..frames).all(|i| self.find_entry(&format!("{prefix}{i}")).is_some())
    }

    /// Горизонтальный атлас из кадров `prefix0..prefixN` (порт `TextureAtlas`).
    ///
    /// Кадры кладутся слева направо, как в `TorchControl.createTexture`;
    /// шейдер `LightingSprite.vert` выбирает кадр по `Time * Speed`.
    pub fn horizontal_atlas(
        &self,
        prefix: &str,
        frames: usize,
    ) -> Option<(u32, u32, Vec<u32>)> {
        let key = format!("{prefix}_atlas");
        {
            let decoded = self.decoded.borrow();
            if let Some((w, h, px)) = decoded.get(&key) {
                return Some((*w, *h, px.clone()));
            }
        }
        let mut parts = Vec::with_capacity(frames);
        for i in 0..frames {
            parts.push(self.get(&format!("{prefix}{i}"))?);
        }
        let (frame_w, frame_h, _) = parts[0];
        if parts
            .iter()
            .any(|(w, h, _)| *w != frame_w || *h != frame_h)
        {
            log::warn!("атлас {key}: кадры разного размера");
            return None;
        }
        let fw = frame_w as usize;
        let fh = frame_h as usize;
        let mut pixels = vec![0u32; fw * frames * fh];
        for (i, (_, _, part)) in parts.iter().enumerate() {
            for y in 0..fh {
                let src = &part[y * fw..(y + 1) * fw];
                let dst = y * fw * frames + i * fw;
                pixels[dst..dst + fw].copy_from_slice(src);
            }
        }
        let out = (frame_w * frames as u32, frame_h, pixels);
        self.decoded.borrow_mut().insert(key, out.clone());
        Some(out)
    }

    /// Декодированные пиксели (ARGB u32) по имени ресурса; возвращает клон.
    pub fn get(&self, name: &str) -> Option<(u32, u32, Vec<u32>)> {        {
            let decoded = self.decoded.borrow();
            if let Some((w, h, px)) = decoded.get(name) {
                return Some((*w, *h, px.clone()));
            }
        }
        // Атлас пламени факела собирается из ktorch0..19 (порт TorchControl).
        if name == "ktorch_atlas" {
            return self.horizontal_atlas("ktorch", 20);
        }
        let entry = self.find_entry(name)?.clone();
        let tex = self
            .file
            .decode_texture(&self.dat, &entry, &mut self.decoder.borrow_mut())
            .ok()?;
        let out = (tex.width, tex.height, tex.pixels);
        self.decoded
            .borrow_mut()
            .insert(name.to_string(), out.clone());
        Some(out)
    }

    /// Добавить сгенерированную текстуру (например, собранный `UnitFlower`).
    /// Имя должно быть уникальным и неизменным: рендер кэширует D3D-текстуру
    /// по этому имени.
    pub fn put(&self, name: &str, width: u32, height: u32, pixels: Vec<u32>) {
        self.decoded
            .borrow_mut()
            .insert(name.to_string(), (width, height, pixels));
    }

    pub fn len(&self) -> usize {
        self.file.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.file.entries.is_empty()
    }
}
