//! Кеш текстур: EngineTextures.dat/.dir (DCT-декодер) → RGBA для D3D9.
//!
//! Порт `ConvertTextures` (этап): имена ресурсов + "MM<мип>" → записи кеша.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use ok_assets::textures::{Dk2TextureDecoder, EngineTexturesFile};

/// Кеш декодированных текстур (внутренняя мутабельность — get(&self)).
pub struct TextureCache {
    file: EngineTexturesFile,
    dat: Vec<u8>,
    decoder: RefCell<Dk2TextureDecoder>,
    decoded: RefCell<HashMap<String, (u32, u32, Vec<u32>)>>,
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
        Ok(Self {
            file,
            dat,
            decoder: RefCell::new(Dk2TextureDecoder::new()),
            decoded: RefCell::new(HashMap::new()),
        })
    }

    /// Поиск записи по имени ресурса: точное имя → name+MM0..MM3.
    fn find_entry(&self, name: &str) -> Option<&ok_assets::textures::EngineTextureEntry> {
        let candidates = [
            name.to_string(),
            format!("{name}MM0"),
            format!("{name}MM1"),
            format!("{name}MM2"),
            format!("{name}MM3"),
        ];
        for c in &candidates {
            if let Some(e) = self
                .file
                .entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(c))
            {
                return Some(e);
            }
        }
        None
    }

    /// Есть ли запись с таким именем (без декодирования).
    pub fn has(&self, name: &str) -> bool {
        self.find_entry(name).is_some()
    }

    /// Декодированные пиксели (ARGB u32) по имени ресурса; возвращает клон.
    pub fn get(&self, name: &str) -> Option<(u32, u32, Vec<u32>)> {
        {
            let decoded = self.decoded.borrow();
            if let Some((w, h, px)) = decoded.get(name) {
                return Some((*w, *h, px.clone()));
            }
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

    pub fn len(&self) -> usize {
        self.file.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.file.entries.is_empty()
    }
}
