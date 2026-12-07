//! Порт `ArtResource`, `Light` (`toniarts.openkeeper.tools.convert.map`) и
//! `Color` (`toniarts.openkeeper.utils`).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use thiserror::Error;

use super::KwdError;
use crate::bytes::{java_trim, ByteReader};

/// Порт `toniarts.openkeeper.utils.Color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

/// Порт `ArtResource.ArtResourceType`.
///
/// `ConversionUtils.parseEnum` для неизвестного байта возвращает `null`; здесь
/// [`ArtResourceType::from_raw`] возвращает `None`. Осознанное расхождение в
/// потребителе [`read_art_resource`] — см. его документацию.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtResourceType {
    None,
    Sprite,
    Alpha,
    AdditiveAlpha,
    TerrainMesh,
    Mesh,
    AnimatingMesh,
    ProceduralMesh,
    MeshCollection,
    /// Значение 12 в данных ("UNKNOWN" в оригинале).
    Unknown,
}

impl ArtResourceType {
    pub fn from_raw(raw: u8) -> Option<Self> {
        Some(match raw {
            0 => Self::None,
            1 => Self::Sprite,
            2 => Self::Alpha,
            3 => Self::AdditiveAlpha,
            4 => Self::TerrainMesh,
            5 => Self::Mesh,
            6 => Self::AnimatingMesh,
            7 => Self::ProceduralMesh,
            8 => Self::MeshCollection,
            12 => Self::Unknown,
            _ => return None,
        })
    }
}

/// Порт `ArtResource.ArtResourceFlag` — битовые значения.
pub mod art_resource_flag {
    pub const UNKNOWN: u32 = 0x0001;
    pub const PLAYER_COLOURED: u32 = 0x0002;
    pub const ANIMATING_TEXTURE: u32 = 0x0004;
    pub const HAS_START_ANIMATION: u32 = 0x0008;
    pub const HAS_END_ANIMATION: u32 = 0x0010;
    pub const RANDOM_START_FRAME: u32 = 0x0020;
    pub const ORIGIN_AT_BOTTOM: u32 = 0x0040;
    pub const DOESNT_LOOP: u32 = 0x0080;
    pub const FLAT: u32 = 0x0100;
    pub const DOESNT_USE_PROGRESSIVE_MESH: u32 = 0x0200;
    pub const RANDOM_SWIPE: u32 = 0x0400;
    pub const UNKNOWN_2: u32 = 0x8000;
    pub const USE_ANIMATING_TEXTURE_FOR_SELECTION: u32 = 0x1_0000;
    pub const PRELOAD: u32 = 0x2_0000;
    pub const BLOOD: u32 = 0x4_0000;

    /// Объединение объявленных битов.
    pub const MASK: u32 = UNKNOWN
        | PLAYER_COLOURED
        | ANIMATING_TEXTURE
        | HAS_START_ANIMATION
        | HAS_END_ANIMATION
        | RANDOM_START_FRAME
        | ORIGIN_AT_BOTTOM
        | DOESNT_LOOP
        | FLAT
        | DOESNT_USE_PROGRESSIVE_MESH
        | RANDOM_SWIPE
        | UNKNOWN_2
        | USE_ANIMATING_TEXTURE_FOR_SELECTION
        | PRELOAD
        | BLOOD;
}

/// Атрибутный блок ArtResource (12 байтов), зависит от типа.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArtResourceData {
    None,
    Sprite {
        width: f32,
        height: f32,
        frames: u32,
    },
    TerrainMesh {
        unknown: [u32; 3],
    },
    Mesh {
        scale: f32,
        frames: u32,
        unknown: u32,
    },
    AnimatingMesh {
        frames: u32,
        fps: u32,
        start_dist: u16,
        end_dist: u16,
    },
    ProceduralMesh {
        id: u32,
        unknown: [u32; 2],
    },
    MeshCollection {
        unknown: [u32; 3],
    },
    /// Тип 12 из данных.
    UnknownType {
        unknown: [u32; 3],
    },
}

/// Порт `ArtResource` (84 байта на запись).
#[derive(Debug, Clone, PartialEq)]
pub struct ArtResource {
    pub name: String,
    pub flags: u32,
    /// Сырое значение типа; `None` — неизвестное (как null в parseEnum).
    pub type_raw: u8,
    pub r#type: Option<ArtResourceType>,
    pub sometimes_one: u8,
    /// Только для ANIMATING_MESH (флаги HAS_START/HAS_END_ANIMATION).
    pub start_af: Option<u8>,
    pub end_af: Option<u8>,
    /// Для остальных типов (u16 на месте startAf).
    pub unknown_n: Option<u16>,
    pub data: ArtResourceData,
}

impl ArtResource {
    /// Java: `getName().isEmpty() || getType() == null` → запись null.
    pub fn is_null(&self) -> bool {
        self.name.is_empty() || self.r#type.is_none()
    }
}

/// Порт `Light.LightFlag` — битовые значения.
pub mod light_flag {
    pub const UNKNOWN: u32 = 0x0001;
    pub const FLICKER: u32 = 0x0002;
    pub const PULSE: u32 = 0x0004;
    pub const PLAYER_COLOURED: u32 = 0x0080;
    pub const COLOR_RED: u32 = 0x0000_0800;
    pub const COLOR_GREEN: u32 = 0x0000_1000;
    pub const COLOR_BLUE: u32 = 0x0000_2000;

    /// Объединение объявленных битов.
    pub const MASK: u32 =
        UNKNOWN | FLICKER | PULSE | PLAYER_COLOURED | COLOR_RED | COLOR_GREEN | COLOR_BLUE;
}

/// Порт `Light` (24 байта): позиция и радиус в fixed point (0x1000 = 1.0).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Light {
    pub pos: [f32; 3],
    pub radius: f32,
    pub flags: u32,
    pub color: Color,
}

#[derive(Error, Debug)]
#[error("unexpected end of data at offset {0}")]
pub struct EofError(usize);

impl From<crate::bytes::UnexpectedEof> for EofError {
    fn from(e: crate::bytes::UnexpectedEof) -> Self {
        EofError(e.offset)
    }
}

/// Порт `KwdFile.readColor(IResourceChunkReader)` (3 байта, alpha = 255).
pub fn read_color(r: &mut ByteReader) -> Result<Color, KwdError> {
    Ok(Color {
        red: r.read_u8()?,
        green: r.read_u8()?,
        blue: r.read_u8()?,
        alpha: 255,
    })
}

/// Порт `KwdFile.readLight(IResourceChunkReader)`.
pub fn read_light(r: &mut ByteReader) -> Result<Light, KwdError> {
    let x = r.read_i32_as_float()?;
    let y = r.read_i32_as_float()?;
    let z = r.read_i32_as_float()?;
    let radius = r.read_i32_as_float()?;
    let flags = r.read_u32()? & light_flag::MASK;
    let red = r.read_u8()?;
    let green = r.read_u8()?;
    let blue = r.read_u8()?;
    let alpha = r.read_u8()?;
    Ok(Light {
        pos: [x, y, z],
        radius,
        flags,
        color: Color {
            red,
            green,
            blue,
            alpha,
        },
    })
}

fn check_null_block(bytes: &[u8], what: &str) {
    for (i, b) in bytes.iter().enumerate() {
        if *b != 0 {
            log::warn!("Value not 0 in {what} at {i}! Was {b}!");
        }
    }
}

/// Порт `KwdFile.readArtResource(IResourceChunkReader)` (84 байта).
///
/// Пустое имя трактуется как `null`, как и в оригинале (после чтения Java
/// возвращает null при `name.isEmpty()`).
///
/// Осознанное расхождение для неизвестного `ArtResourceType`: Java
/// `switch (artResource.getType())` (KwdFile.java:781) при `parseEnum → null`
/// бросает `NullPointerException`, потому что `switch` по enum-ссылке не
/// допускает `null` (объявленная `default`-ветка недостижима). Здесь вместо
/// падения пишется предупреждение, 12 байтов проверяются на нули и
/// возвращается null-запись. Это сохраняет читаемость карт с повреждёнными
/// данными; строгое воспроизведение NPE сломало бы существующие карты.
/// Аналогичные не-`art.rs` enum (`Material`/`TileConstruction`/`JobClass`/
/// `FightStyle`) живут в catalog.rs/creatures.rs — они не входят в эту правку.
pub fn read_art_resource(r: &mut ByteReader) -> Result<Option<ArtResource>, KwdError> {
    let name = java_trim(&r.read_string(64)?).to_string();
    let flags = r.read_u32()? & art_resource_flag::MASK;

    // Область mark..+12 в Java: атрибутный блок, читается по типу
    let attr = r.read_bytes(12)?;
    let type_raw = r.read_u8()?;
    let b81 = r.read_u8()?;
    let b82 = r.read_u8()?;
    let sometimes_one = r.read_u8()?;

    let r#type = ArtResourceType::from_raw(type_raw);

    let (start_af, end_af, unknown_n) = if r#type == Some(ArtResourceType::AnimatingMesh) {
        (Some(b81), Some(b82), None)
    } else {
        (None, None, Some(u16::from_le_bytes([b81, b82])))
    };

    let data = match r#type {
        Some(ArtResourceType::None) => {
            check_null_block(attr, "ArtResource (type NONE)");
            ArtResourceData::None
        }
        Some(ArtResourceType::Sprite | ArtResourceType::Alpha | ArtResourceType::AdditiveAlpha) => {
            let mut p = ByteReader::new(attr);
            ArtResourceData::Sprite {
                width: p.read_i32_as_float()?,
                height: p.read_i32_as_float()?,
                frames: p.read_u32()?,
            }
        }
        Some(ArtResourceType::TerrainMesh) => {
            let mut p = ByteReader::new(attr);
            ArtResourceData::TerrainMesh {
                unknown: [p.read_u32()?, p.read_u32()?, p.read_u32()?],
            }
        }
        Some(ArtResourceType::Mesh) => {
            let mut p = ByteReader::new(attr);
            ArtResourceData::Mesh {
                scale: p.read_i32_as_float()?,
                frames: p.read_u32()?,
                unknown: p.read_u32()?,
            }
        }
        Some(ArtResourceType::AnimatingMesh) => {
            let mut p = ByteReader::new(attr);
            ArtResourceData::AnimatingMesh {
                frames: p.read_u32()?,
                fps: p.read_u32()?,
                start_dist: p.read_u16()?,
                end_dist: p.read_u16()?,
            }
        }
        Some(ArtResourceType::ProceduralMesh) => {
            let mut p = ByteReader::new(attr);
            ArtResourceData::ProceduralMesh {
                id: p.read_u32()?,
                unknown: [p.read_u32()?, p.read_u32()?],
            }
        }
        Some(ArtResourceType::MeshCollection | ArtResourceType::Unknown) => {
            let mut p = ByteReader::new(attr);
            ArtResourceData::MeshCollection {
                unknown: [p.read_u32()?, p.read_u32()?, p.read_u32()?],
            }
        }
        None => {
            // Java падает на switch(null); здесь — предупреждение и null-запись
            log::warn!("Unknown artResource type {type_raw}");
            check_null_block(attr, "ArtResource (unknown type)");
            ArtResourceData::None
        }
    };

    let resource = ArtResource {
        name,
        flags,
        type_raw,
        r#type,
        sometimes_one,
        start_af,
        end_af,
        unknown_n,
        data,
    };
    if resource.is_null() {
        return Ok(None);
    }
    Ok(Some(resource))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::decode_windows_1252;

    fn art_bytes(name: &[u8], type_raw: u8, flags: u32) -> Vec<u8> {
        let mut data = vec![0u8; 84];
        data[..name.len().min(64)].copy_from_slice(&name[..name.len().min(64)]);
        data[64..68].copy_from_slice(&flags.to_le_bytes());
        data[80] = type_raw;
        data
    }

    #[test]
    fn unknown_art_resource_type_is_null_like_java() {
        // parseEnum -> null, readArtResource -> null (даже если имя не пустое).
        let data = art_bytes(b"x", 99, 0);
        let mut r = ByteReader::new(&data);
        assert!(read_art_resource(&mut r).unwrap().is_none());
    }

    #[test]
    fn known_art_resource_type_and_flags() {
        let data = art_bytes(b"x", 1, u32::MAX); // SPRITE
        let mut r = ByteReader::new(&data);
        let resource = read_art_resource(&mut r).unwrap().expect("known type");
        assert_eq!(resource.r#type, Some(ArtResourceType::Sprite));
        assert_eq!(resource.flags, art_resource_flag::MASK);
        assert_eq!(resource.flags & 0x0800, 0);
        assert!(matches!(resource.data, ArtResourceData::Sprite { .. }));
    }

    #[test]
    fn light_flags_are_masked() {
        let mut data = vec![0u8; 24];
        data[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&data);
        let light = read_light(&mut r).unwrap();
        assert_eq!(light.flags, light_flag::MASK);
        assert_eq!(light.flags, 0x3887);
    }

    #[test]
    fn fixed_length_string_keeps_interior_nul_after_trim() {
        // Java readString читает всю длину; trim срезает только края.
        let raw = b" a\x00b \x00\x00";
        assert_eq!(java_trim(&decode_windows_1252(raw)), "a\u{0}b");
    }
}
