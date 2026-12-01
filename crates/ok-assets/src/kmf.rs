//! Порт `KmfFile` и структур пакета `toniarts.openkeeper.tools.convert.kmf`.
//!
//! KMF — модели Bullfrog/EA: чанковый формат (4CC + u32 размер секции):
//! `KMSH` → `HEAD` → `MATL` (`MAT2`) → `MESH` | `ANIM` | `GROP`.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use thiserror::Error;

use crate::bytes::{decode_windows_1252, ByteReader};

#[derive(Error, Debug)]
pub enum KmfError {
    #[error("unexpected end of KMF data at offset {0}")]
    Eof(usize),
    #[error("Header should be \"{0}\" and it was \"{1}\"! Cancelling!")]
    BadHeader(String, String),
    #[error("Type must be 1-3! Was {0}!")]
    BadType(u32),
}

impl From<crate::bytes::UnexpectedEof> for KmfError {
    fn from(e: crate::bytes::UnexpectedEof) -> Self {
        KmfError::Eof(e.offset)
    }
}

/// Порт `KmfFile.Type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KmfType {
    Mesh,
    Anim,
    Grop,
}

impl KmfType {
    fn to_type(index: u32) -> Result<Self, KmfError> {
        match index {
            1 => Ok(KmfType::Mesh),
            2 => Ok(KmfType::Anim),
            3 => Ok(KmfType::Grop),
            other => Err(KmfError::BadType(other)),
        }
    }
}

/// Порт `Material.MaterialFlag` — битовые значения.
pub mod material_flag {
    pub const HAS_ALPHA: u32 = 0x0001;
    pub const DOUBLE_SIDED: u32 = 0x0002;
    pub const ALPHA_ADDITIVE: u32 = 0x0004;
    pub const IS_SHININESS_SET: u32 = 0x0008;
}

/// Порт `kmf.Material` (KMF-материал, не путать с каталогом KWD).
#[derive(Debug, Clone, Default)]
pub struct KmfMaterial {
    pub name: String,
    pub textures: Vec<String>,
    /// Порт `Material.MaterialFlag` (сырое значение).
    pub flag: u32,
    pub brightness: f32,
    pub shininess: f32,
    pub environment_mapping_texture: String,
}

/// Порт `kmf.MeshControl`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MeshControl {
    pub unknown1: u32,
    pub unknown2: u32,
}

/// Порт `kmf.AnimControl`.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimControl {
    pub unknown1: u16,
    pub unknown2: u16,
    pub unknown3: u32,
}

/// Порт `kmf.Triangle` (индексы вершин).
#[derive(Debug, Clone, Copy, Default)]
pub struct Triangle {
    pub indices: [u8; 3],
}

/// Порт `kmf.Uv`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Uv {
    pub u: u16,
    pub v: u16,
}

/// Порт `kmf.MeshVertex`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MeshVertex {
    pub geom_index: u16,
    pub uv: Uv,
    pub normal: [f32; 3],
}

/// Порт `kmf.AnimVertex`.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimVertex {
    pub uv: Uv,
    pub normal: [f32; 3],
    pub itab_index: u16,
}

/// Порт `kmf.MeshSprite`.
#[derive(Debug, Clone, Default)]
pub struct MeshSprite {
    /// Читается из SPHD, очищается после чтения треугольников.
    pub triangle_counts: Option<Vec<u32>>,
    pub vertices_count: u32,
    pub mm_factor: f32,
    pub material_index: u32,
    /// Треугольники по LOD-уровням.
    pub triangles: Vec<Vec<Triangle>>,
    pub vertices: Vec<MeshVertex>,
}

/// Порт `kmf.AnimSprite`.
#[derive(Debug, Clone, Default)]
pub struct AnimSprite {
    pub triangle_counts: Option<Vec<u32>>,
    pub vertices_count: u32,
    pub mm_factor: f32,
    pub material_index: u32,
    pub triangles: Vec<Vec<Triangle>>,
    pub vertices: Vec<AnimVertex>,
}

/// Порт `kmf.Mesh`.
#[derive(Debug, Clone, Default)]
pub struct KmfMesh {
    pub name: String,
    pub sprs_count: u32,
    pub geom_count: u32,
    pub pos: [f32; 3],
    pub scale: f32,
    pub lod_count: u32,
    pub controls: Vec<MeshControl>,
    pub sprites: Vec<MeshSprite>,
    pub geoms: Vec<[f32; 3]>,
}

/// Порт `Anim.FrameFactorFunction` (сырое значение).
pub type FrameFactorFunction = u32;

/// Порт `kmf.AnimGeom`.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimGeom {
    pub geometry: [f32; 3],
    pub frame_base: u8,
}

/// Порт `kmf.Anim`.
#[derive(Debug, Clone, Default)]
pub struct KmfAnim {
    pub name: String,
    pub sprs_count: u32,
    pub frames: u32,
    pub indexes: u32,
    pub geom_count: u32,
    pub frame_factor_function: FrameFactorFunction,
    pub pos: [f32; 3],
    pub cube_scale: f32,
    pub scale: f32,
    pub lod_count: u32,
    pub controls: Vec<AnimControl>,
    pub sprites: Vec<AnimSprite>,
    /// ITAB: чанки по 128 кадров × indexCount.
    pub itab: Vec<Vec<u32>>,
    /// Геометрия анимации (+1 для интерполяции, как в оригинале).
    pub geometries: Vec<AnimGeom>,
    /// VGEO: indexCount × frameCount смещений.
    pub offsets: Vec<Vec<u8>>,
}

/// Порт `kmf.Grop`.
#[derive(Debug, Clone, Default)]
pub struct Grop {
    pub name: String,
    pub pos: [f32; 3],
}

/// Порт `KmfFile`.
#[derive(Debug, Clone, Default)]
pub struct KmfFile {
    pub version: u32,
    pub r#type: Option<KmfType>,
    pub materials: Vec<KmfMaterial>,
    pub mesh: Option<KmfMesh>,
    pub anim: Option<KmfAnim>,
    pub grops: Vec<Grop>,
}

fn check_header(r: &mut ByteReader, expected: &str) -> Result<(), KmfError> {
    let extracted = r.read_string(4)?;
    if extracted != expected {
        return Err(KmfError::BadHeader(expected.to_string(), extracted));
    }
    Ok(())
}

/// varying-length string: читается до нулевого байта (C-строка).
/// Порт `ResourceChunkReader.readVaryingLengthStrings`.
fn read_vls(r: &mut ByteReader) -> Result<String, KmfError> {
    let mut bytes = Vec::new();
    loop {
        let b = r.read_u8()?;
        if b == 0 {
            break;
        }
        bytes.push(b);
    }
    Ok(decode_windows_1252(&bytes))
}

impl KmfFile {
    /// Порт `KmfFile(byte[] data)`.
    pub fn parse(data: &[u8]) -> Result<Self, KmfError> {
        let mut r = ByteReader::new(data);
        let mut kmf = KmfFile::default();

        // Первый чанк 28 байтов: KMSH + размер + версия + HEAD + ...
        check_header(&mut r, "KMSH")?;
        r.skip(4)?; // размер секции
        kmf.version = r.read_u32()?;

        check_header(&mut r, "HEAD")?;
        r.skip(4)?; // размер секции
        kmf.r#type = Some(KmfType::to_type(r.read_u32()?)?);
        let _unknown = r.read_u32()?;

        // Остаток файла
        let rest = r.read_bytes(r.remaining())?;
        let mut body = ByteReader::new(rest);

        if kmf.r#type != Some(KmfType::Grop) {
            check_header(&mut body, "MATL")?;
            parse_matl(&mut body, &mut kmf.materials)?;
        }

        let four_cc = body.read_string(4)?;
        if four_cc == "MESH" {
            kmf.mesh = Some(parse_mesh(&mut body)?);
        }

        if kmf.r#type == Some(KmfType::Anim) && four_cc == "ANIM" {
            kmf.anim = Some(parse_anim(&mut body)?);
        }

        if kmf.r#type == Some(KmfType::Grop) && four_cc == "GROP" {
            kmf.grops = parse_grop(&mut body)?;
        }

        Ok(kmf)
    }
}

fn parse_matl(r: &mut ByteReader, materials: &mut Vec<KmfMaterial>) -> Result<(), KmfError> {
    r.skip(4)?; // размер секции
    let materials_count = r.read_u32()?;

    for _ in 0..materials_count {
        check_header(r, "MAT2")?;
        r.skip(4)?; // размер секции

        let mut m = KmfMaterial::default();
        m.name = read_vls(r)?;
        let textures_count = r.read_u32()?;
        for _ in 0..textures_count {
            m.textures.push(read_vls(r)?);
        }
        m.flag = r.read_u32()?;
        m.brightness = f32::from_bits(r.read_u32()?);
        m.shininess = f32::from_bits(r.read_u32()?);
        m.environment_mapping_texture = read_vls(r)?;
        materials.push(m);
    }
    Ok(())
}

fn parse_mesh(r: &mut ByteReader) -> Result<KmfMesh, KmfError> {
    r.skip(4)?; // размер секции

    check_header(r, "HEAD")?;
    r.skip(4)?;

    let mut m = KmfMesh::default();
    m.name = read_vls(r)?;
    m.sprs_count = r.read_u32()?;
    m.geom_count = r.read_u32()?;
    m.pos = [
        f32::from_bits(r.read_u32()?),
        f32::from_bits(r.read_u32()?),
        f32::from_bits(r.read_u32()?),
    ];
    m.scale = f32::from_bits(r.read_u32()?);
    m.lod_count = r.read_u32()?;

    // CTRL
    check_header(r, "CTRL")?;
    r.skip(4)?;
    let control_count = r.read_u32()?;
    for _ in 0..control_count {
        m.controls.push(MeshControl {
            unknown1: r.read_u32()?,
            unknown2: r.read_u32()?,
        });
    }

    // SPRS
    check_header(r, "SPRS")?;
    r.skip(4)?;
    for _ in 0..m.sprs_count {
        // SPHD
        check_header(r, "SPHD")?;
        r.skip(4)?;
        let mut sprite = MeshSprite::default();
        let mut triangle_counts = Vec::with_capacity(m.lod_count as usize);
        for _ in 0..m.lod_count {
            triangle_counts.push(r.read_u32()?);
        }
        sprite.triangle_counts = Some(triangle_counts);
        sprite.vertices_count = r.read_u32()?;
        sprite.mm_factor = f32::from_bits(r.read_u32()?);
        m.sprites.push(sprite);
    }
    for i in 0..m.sprs_count {
        // SPRS данные
        check_header(r, "SPRS")?;
        r.skip(4)?;
        let sprite = &mut m.sprites[i as usize];
        sprite.material_index = r.read_u32()?;

        let counts = sprite.triangle_counts.clone().unwrap_or_default();
        for count in &counts {
            let mut tris = Vec::with_capacity(*count as usize);
            for _ in 0..*count {
                tris.push(Triangle {
                    indices: [r.read_u8()?, r.read_u8()?, r.read_u8()?],
                });
            }
            sprite.triangles.push(tris);
        }
        sprite.triangle_counts = None; // больше не нужно

        for _ in 0..sprite.vertices_count {
            sprite.vertices.push(MeshVertex {
                geom_index: r.read_u16()?,
                uv: Uv {
                    u: r.read_u16()?,
                    v: r.read_u16()?,
                },
                normal: [
                    f32::from_bits(r.read_u32()?),
                    f32::from_bits(r.read_u32()?),
                    f32::from_bits(r.read_u32()?),
                ],
            });
        }
    }

    // GEOM
    check_header(r, "GEOM")?;
    r.skip(4)?;
    for _ in 0..m.geom_count {
        m.geoms.push([
            f32::from_bits(r.read_u32()?),
            f32::from_bits(r.read_u32()?),
            f32::from_bits(r.read_u32()?),
        ]);
    }

    Ok(m)
}

fn parse_anim(r: &mut ByteReader) -> Result<KmfAnim, KmfError> {
    r.skip(4)?; // размер секции

    check_header(r, "HEAD")?;
    r.skip(4)?;

    let mut a = KmfAnim::default();
    a.name = read_vls(r)?;
    a.sprs_count = r.read_u32()?;
    let frame_count = r.read_u32()?;
    let index_count = r.read_u32()?;
    a.geom_count = r.read_u32()?;
    a.frame_factor_function = r.read_u32()?;
    a.pos = [
        f32::from_bits(r.read_u32()?),
        f32::from_bits(r.read_u32()?),
        f32::from_bits(r.read_u32()?),
    ];
    a.cube_scale = f32::from_bits(r.read_u32()?);
    a.scale = f32::from_bits(r.read_u32()?);
    a.lod_count = r.read_u32()?;
    a.frames = frame_count;
    a.indexes = index_count;

    // CTRL
    check_header(r, "CTRL")?;
    r.skip(4)?;
    let control_count = r.read_u32()?;
    for _ in 0..control_count {
        a.controls.push(AnimControl {
            unknown1: r.read_u16()?,
            unknown2: r.read_u16()?,
            unknown3: r.read_u32()?,
        });
    }

    // SPRS
    check_header(r, "SPRS")?;
    r.skip(4)?;
    for _ in 0..a.sprs_count {
        check_header(r, "SPHD")?;
        r.skip(4)?;
        let mut sprite = AnimSprite::default();
        let mut triangle_counts = Vec::with_capacity(a.lod_count as usize);
        for _ in 0..a.lod_count {
            triangle_counts.push(r.read_u32()?);
        }
        sprite.triangle_counts = Some(triangle_counts);
        sprite.vertices_count = r.read_u32()?;
        sprite.mm_factor = f32::from_bits(r.read_u32()?);
        a.sprites.push(sprite);
    }
    for i in 0..a.sprs_count {
        check_header(r, "SPRS")?;
        r.skip(4)?;
        let sprite = &mut a.sprites[i as usize];
        sprite.material_index = r.read_u32()?;

        // POLY
        check_header(r, "POLY")?;
        r.skip(4)?;
        let counts = sprite.triangle_counts.clone().unwrap_or_default();
        for count in &counts {
            let mut tris = Vec::with_capacity(*count as usize);
            for _ in 0..*count {
                tris.push(Triangle {
                    indices: [r.read_u8()?, r.read_u8()?, r.read_u8()?],
                });
            }
            sprite.triangles.push(tris);
        }
        sprite.triangle_counts = None;

        // VERT
        check_header(r, "VERT")?;
        r.skip(4)?;
        for _ in 0..sprite.vertices_count {
            sprite.vertices.push(AnimVertex {
                uv: Uv {
                    u: r.read_u16()?,
                    v: r.read_u16()?,
                },
                normal: [
                    f32::from_bits(r.read_u32()?),
                    f32::from_bits(r.read_u32()?),
                    f32::from_bits(r.read_u32()?),
                ],
                itab_index: r.read_u16()?,
            });
        }
    }

    // ITAB: чанки по 128 кадров
    check_header(r, "ITAB")?;
    r.skip(4)?;
    let chunks = ((frame_count as f64 - 1.0) / 128.0 + 1.0).floor() as usize;
    for _ in 0..chunks {
        let mut chunk = Vec::with_capacity(index_count as usize);
        for _ in 0..index_count {
            chunk.push(r.read_u32()?);
        }
        a.itab.push(chunk);
    }

    // GEOM (анимационная геометрия: 10 бит на координату)
    check_header(r, "GEOM")?;
    r.skip(4)?;
    for _ in 0..a.geom_count {
        let coordinates = r.read_u32()?;
        let x = (((coordinates >> 20) % 1024) as f32 - 512.0) / 511.0;
        let y = (((coordinates >> 10) % 1024) as f32 - 512.0) / 511.0;
        let z = ((coordinates % 1024) as f32 - 512.0) / 511.0;
        let frame_base = r.read_u8()?;
        a.geometries.push(AnimGeom {
            geometry: [x * a.scale, y * a.scale, z * a.scale],
            frame_base,
        });
    }
    // Для интерполяции последний добавляется ещё раз
    if let Some(last) = a.geometries.last().copied() {
        a.geometries.push(last);
    }

    // VGEO
    check_header(r, "VGEO")?;
    r.skip(4)?;
    for _ in 0..index_count {
        let mut offsets = Vec::with_capacity(frame_count as usize);
        for _ in 0..frame_count {
            offsets.push(r.read_u8()?);
        }
        a.offsets.push(offsets);
    }

    Ok(a)
}

fn parse_grop(r: &mut ByteReader) -> Result<Vec<Grop>, KmfError> {
    r.skip(4)?; // размер секции

    check_header(r, "HEAD")?;
    r.skip(4)?;
    let element_count = r.read_u32()?;

    let mut result = Vec::new();
    for _ in 0..element_count {
        check_header(r, "ELEM")?;
        r.skip(4)?;
        let mut grop = Grop::default();
        grop.name = read_vls(r)?;
        grop.pos = [
            f32::from_bits(r.read_u32()?),
            f32::from_bits(r.read_u32()?),
            f32::from_bits(r.read_u32()?),
        ];
        result.push(grop);
    }
    Ok(result)
}
