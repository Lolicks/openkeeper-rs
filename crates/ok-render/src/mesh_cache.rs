//! Кеш мешей: KMF из Meshes.WAD → геометрия (Y-up) с материалами.
//!
//! Порт `KmfModelLoader` (этап): LOD0, вершины (x, -z, y), UV/32768,
//! группировка по материалу. Для `Anim` берётся bind-поза кадра 0
//! (`itab[0][i] + offsets[i][0]`), как в `KmfModelLoader.handleAnim`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ok_assets::kmf::{material_flag, KmfAnim, KmfFile, KmfType};
use ok_assets::wad::WadFile;

/// Группа одного материала.
#[derive(Debug, Clone, Default)]
pub struct MeshGroup {
    /// Имя текстуры из материала KMF (для кеша EngineTextures).
    pub texture: Option<String>,
    /// Порт `KmfModelLoader.MATERIAL_ALTERNATIVE_TEXTURES`: DiffuseMap всех
    /// альтернативных материалов, отсортированные `TextureSorter`. Первый —
    /// вариант «по умолчанию»; индекс 0 в Java не меняет материал.
    pub alternative_textures: Vec<String>,
    /// Порт `Material.setTransparent(true)`: HAS_ALPHA/ALPHA_ADDITIVE.
    pub alpha_blend: bool,
    /// Порт `RenderState.BlendMode.AlphaAdditive`.
    pub alpha_additive: bool,
    /// Порт `KmfModelLoader.setMaterialFlags`: `FaceCullMode.Off` только для
    /// `MaterialFlag.DOUBLE_SIDED`.
    pub double_sided: bool,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Индексы в positions (треугольники).
    pub indices: Vec<u32>,
}

/// Данные меша (уже Y-up, масштаб оригинала).
#[derive(Debug, Clone, Default)]
pub struct MeshData {
    pub groups: Vec<MeshGroup>,
}

impl MeshData {
    /// Общее число вершин (после развёртки индексов).
    pub fn vertex_count(&self) -> usize {
        self.groups.iter().map(|g| g.indices.len()).sum()
    }
}

/// Числовой суффикс имени текстуры — порт `KmfModelLoader.TextureSorter`:
/// регулярное выражение `\D+(?<number>\d+)\.png`. В KMF имена хранятся без
/// расширения, поэтому `.png` отбрасывается.
fn texture_number(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".png").unwrap_or(&lower);
    let digits = stem.len() - stem.chars().rev().take_while(|c| c.is_ascii_digit()).count();
    // `\D+` — перед числом должен быть хотя бы один нецифровой символ.
    if digits == 0 || digits == stem.len() {
        return None;
    }
    stem[digits..].parse().ok()
}

/// Компаратор `TextureSorter`: числовой суффикс, затем регистронезависимо.
pub(crate) fn texture_sorter(a: &str, b: &str) -> std::cmp::Ordering {
    match (texture_number(a), texture_number(b)) {
        (Some(x), Some(y)) if x != y => x.cmp(&y),
        _ => a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()),
    }
}

/// Порт `createGeometry`: список DiffuseMap альтернативных материалов,
/// отсортированный `TextureSorter`.
fn alternative_texture_names(textures: &[String]) -> Vec<String> {
    let mut names = textures.to_vec();
    names.sort_by(|a, b| texture_sorter(a, b));
    names
}

/// Префикс вариантных текстур (`CreatureVariantTextures.UNIQUE_PREFIX`).
const UNIQUE_PREFIX: &str = "Unique_";

/// Порт `CreatureVariantTextures.apply`: подмена DiffuseMap на
/// `Unique_<имя>` в той же папке, если вариант существует в ассетах.
///
/// Java проверяет базовое имя (после последнего `/`) на префикс
/// регистр-чувствительно и строит `getCanonicalAssetKey`; существование
/// здесь — проверка кеша текстур, как `assetManager.locateAsset`.
pub(crate) fn unique_texture_variant(
    name: &str,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    let (dir, base) = match name.rfind('/') {
        Some(i) => (&name[..=i], &name[i + 1..]),
        None => ("", name),
    };
    if base.starts_with(UNIQUE_PREFIX) {
        return None;
    }
    let unique = format!("{dir}{UNIQUE_PREFIX}{base}");
    exists(&unique).then_some(unique)
}

/// Кеш мешей.
pub struct MeshCache {
    wad: WadFile,
    /// Имя entry в нижнем регистре → настоящее имя в WAD (как canonical path в Java).
    names: HashMap<String, String>,
    parsed: HashMap<String, Option<MeshData>>,
    /// KMF анимаций для покадровой выборки (Anim).
    anims: HashMap<String, Option<Arc<KmfFile>>>,
}

#[derive(Clone, Copy)]
pub(crate) struct AnimationInfo {
    pub(crate) frames: u32,
    /// `FrameFactorFunction.CLAMP` plays forwards, then backwards in Java.
    pub(crate) cycle: bool,
}

impl MeshCache {
    /// `meshes_wad` — путь к Meshes.WAD.
    pub fn open(meshes_wad: &Path) -> Result<Self, String> {
        let wad = WadFile::open(meshes_wad).map_err(|e| format!("Meshes.WAD: {e}"))?;
        let names = wad
            .wad_file_entries()
            .map(|name| (name.to_lowercase(), name.to_string()))
            .collect();
        Ok(Self {
            wad,
            names,
            parsed: HashMap::new(),
            anims: HashMap::new(),
        })
    }

    /// Меш по имени ресурса (name → name.kmf, без учёта регистра).
    pub fn get(&mut self, name: &str) -> Option<&MeshData> {
        let key = name.to_lowercase();
        if !self.parsed.contains_key(&key) {
            let data = self.load_mesh(&key);
            self.parsed.insert(key.clone(), data);
        }
        self.parsed.get(&key).and_then(|m| m.as_ref())
    }

    /// Кадр Anim-меша (интерполяция между ключевыми позами, как PoseTrack).
    ///
    /// `frame` — дробный номер кадра; зацикливание выполняет вызывающий код
    /// (порт `ArtResource.DOESNT_LOOP`).
    pub fn get_frame(&mut self, name: &str, frame: f32) -> Option<MeshData> {
        let kmf = self.animation_file(name)?;
        match kmf.r#type {
            Some(KmfType::Anim) => {
                let anim = kmf.anim.as_ref()?;
                anim_frame(&kmf, anim, frame)
            }
            Some(KmfType::Mesh) => self.get(name).cloned(),
            _ => None,
        }
    }

    pub(crate) fn animation_info(&mut self, name: &str) -> Option<AnimationInfo> {
        let kmf = self.animation_file(name)?;
        let anim = kmf.anim.as_ref().filter(|anim| anim.frames > 0)?;
        Some(AnimationInfo {
            frames: anim.frames,
            cycle: anim.frame_factor_function == 0,
        })
    }

    fn animation_file(&mut self, name: &str) -> Option<Arc<KmfFile>> {
        let key = name.to_lowercase();
        if !self.anims.contains_key(&key) {
            let kmf = self.load_kmf(&key).map(Arc::new);
            self.anims.insert(key.clone(), kmf);
        }
        self.anims.get(&key)?.clone()
    }

    fn load_kmf(&mut self, key: &str) -> Option<KmfFile> {
        let kmf_name = format!("{key}.kmf");
        let actual = self.names.get(&kmf_name)?;
        let bytes = self.wad.get_file_data(actual).ok()?;
        KmfFile::parse(&bytes).ok()
    }

    fn load_mesh(&mut self, name: &str) -> Option<MeshData> {
        let kmf = self.load_kmf(name)?;
        match kmf.r#type {
            Some(KmfType::Mesh) => {
                let mesh = kmf.mesh.as_ref()?;
                let mut groups: Vec<MeshGroup> = Vec::new();

                for sprite in &mesh.sprites {
                    let Some(triangles) = sprite.triangles.first() else {
                        continue;
                    };
                    if triangles.is_empty() {
                        continue;
                    }

                    // Вершины спрайта: порт KmfModelLoader — (v.x, -v.z, v.y),
                    // Y-up. `mesh.pos` НЕ прибавляем: в Java `AssetUtils.loadModel`
                    // сразу вызывает `resetSpatial`, который обнуляет
                    // localTranslation модели (включая `node.setLocalTranslation(pos)`).
                    let positions: Vec<[f32; 3]> = sprite
                        .vertices
                        .iter()
                        .map(|v| {
                            let g = mesh
                                .geoms
                                .get(v.geom_index as usize)
                                .copied()
                                .unwrap_or([0.0; 3]);
                            [g[0], -g[2], g[1]]
                        })
                        .collect();
                    let normals: Vec<[f32; 3]> = sprite
                        .vertices
                        .iter()
                        .map(|v| {
                            let n = v.normal;
                            [n[0], -n[2], n[1]]
                        })
                        .collect();
                    let uvs: Vec<[f32; 2]> = sprite
                        .vertices
                        .iter()
                        .map(|v| [v.uv.u as f32 / 32768.0, v.uv.v as f32 / 32768.0])
                        .collect();

                    push_sprite(
                        &mut groups,
                        &kmf,
                        sprite.material_index,
                        positions,
                        normals,
                        uvs,
                        triangles,
                    );
                }

                if groups.is_empty() {
                    None
                } else {
                    Some(MeshData { groups })
                }
            }
            Some(KmfType::Anim) => {
                let anim = kmf.anim.as_ref()?;
                anim_frame(&kmf, anim, 0.0)
            }
            _ => None,
        }
    }
}

/// Кадр Anim-меша с линейной интерполяцией между ключевыми позами.
///
/// Порт `KmfModelLoader.handleAnim` + `PoseTrack`:
/// `geomBase = itab[frame >> 7][itabIndex]`,
/// `geomOffset = offsets[itabIndex][frame]`,
/// `geomIndex = geomBase + geomOffset`; поза интерполируется между
/// `geometries[geomIndex]` и `geometries[geomIndex + 1]` по `frame_base`.
fn anim_frame(kmf: &KmfFile, anim: &KmfAnim, frame: f32) -> Option<MeshData> {
    if anim.frames == 0 {
        return None;
    }
    let frame = frame.rem_euclid(anim.frames as f32);
    let base = frame.floor() as usize;
    let chunk_index = base >> 7;
    // Локальный кадр внутри 128-кадрового чанка (дробный).
    let local_frame = (base & 0x7f) as f32 + (frame - base as f32);
    let mut groups: Vec<MeshGroup> = Vec::new();

    for sprite in &anim.sprites {
        // Java: пустой LOD0 — спрайт пропускается.
        let Some(triangles) = sprite.triangles.first() else {
            continue;
        };
        if triangles.is_empty() {
            continue;
        }

        let mut positions = Vec::with_capacity(sprite.vertices.len());
        let mut normals = Vec::with_capacity(sprite.vertices.len());
        let mut uvs = Vec::with_capacity(sprite.vertices.len());
        let mut valid = true;
        for vertex in &sprite.vertices {
            let itab_index = vertex.itab_index as usize;
            let Some(chunk) = anim.itab.get(chunk_index) else {
                valid = false;
                break;
            };
            let Some(&geom_base) = chunk.get(itab_index) else {
                valid = false;
                break;
            };
            let Some(offsets) = anim.offsets.get(itab_index) else {
                valid = false;
                break;
            };
            let Some(&geom_offset) = offsets.get(base) else {
                valid = false;
                break;
            };
            // Java: `int geomIndex = geomBase + geomOffset` — offset знаковый
            // (short); отрицательные значения допустимы.
            let geom_index = geom_base as i32 + geom_offset as i32;
            if geom_index < 0 {
                valid = false;
                break;
            }
            let geom_index = geom_index as usize;
            let Some(geom0) = anim.geometries.get(geom_index).copied().flatten() else {
                valid = false;
                break;
            };
            // Для интерполяции в конце списка продублирован последний элемент;
            // None — порт null-элемента Java (потребитель с null упал бы NPE).
            let geom1 = anim
                .geometries
                .get(geom_index + 1)
                .copied()
                .flatten()
                .unwrap_or(geom0);
            let span = geom1.frame_base as f32 - geom0.frame_base as f32;
            let factor = if span > 0.0 {
                ((local_frame - geom0.frame_base as f32) / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let c0 = geom0.geometry;
            let c1 = geom1.geometry;
            let c = [
                c0[0] + (c1[0] - c0[0]) * factor,
                c0[1] + (c1[1] - c0[1]) * factor,
                c0[2] + (c1[2] - c0[2]) * factor,
            ];
            positions.push([c[0], -c[2], c[1]]);
            let n = vertex.normal;
            normals.push([n[0], -n[2], n[1]]);
            uvs.push([
                vertex.uv.u as f32 / 32768.0,
                vertex.uv.v as f32 / 32768.0,
            ]);
        }
        if !valid {
            continue;
        }

        push_sprite(
            &mut groups,
            kmf,
            sprite.material_index,
            positions,
            normals,
            uvs,
            triangles,
        );
    }

    if groups.is_empty() {
        None
    } else {
        Some(MeshData { groups })
    }
}

/// Добавить спрайт в группы, сливая одинаковые материалы.
fn push_sprite(
    groups: &mut Vec<MeshGroup>,
    kmf: &KmfFile,
    material_index: u32,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    triangles: &[ok_assets::kmf::Triangle],
) {
    let material = kmf
        .materials
        .get(material_index as usize)
        .cloned()
        .unwrap_or_default();
    let texture = material.textures.first().cloned();
    let alternative_textures = alternative_texture_names(&material.textures);
    let alpha_blend =
        material.flag & (material_flag::HAS_ALPHA | material_flag::ALPHA_ADDITIVE) != 0;
    let alpha_additive = material.flag & material_flag::ALPHA_ADDITIVE != 0;
    let double_sided = material.flag & material_flag::DOUBLE_SIDED != 0;

    let mut indices = Vec::with_capacity(triangles.len() * 3);
    for tri in triangles {
        for &index in &tri.indices {
            let vi = index as usize;
            if vi < positions.len() {
                indices.push(vi as u32);
            }
        }
    }
    if indices.is_empty() {
        return;
    }

    if let Some(group) = groups.iter_mut().find(|g| {
        g.texture == texture
            && g.alternative_textures == alternative_textures
            && g.alpha_blend == alpha_blend
            && g.alpha_additive == alpha_additive
            && g.double_sided == double_sided
    }) {
        let base = group.positions.len() as u32;
        group.positions.extend(positions);
        group.normals.extend(normals);
        group.uvs.extend(uvs);
        group.indices.extend(indices.iter().map(|i| i + base));
    } else {
        groups.push(MeshGroup {
            texture,
            alternative_textures,
            alpha_blend,
            alpha_additive,
            double_sided,
            positions,
            normals,
            uvs,
            indices,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::unique_texture_variant;

    #[test]
    fn unique_texture_variant_substitutes_like_creature_variant_textures() {
        // `CreatureVariantTextures.apply`: DiffuseMap меняется на
        // `Unique_<имя>` в той же папке, только если ассет существует.
        let exists = |name: &str| name == "GUI/Creatures/Unique_Imp";
        assert_eq!(
            unique_texture_variant("GUI/Creatures/Imp", exists),
            Some("GUI/Creatures/Unique_Imp".to_string())
        );
        // Варианта нет — материал не меняется.
        assert_eq!(unique_texture_variant("GUI/Creatures/Warrior", exists), None);
    }

    #[test]
    fn unique_texture_variant_skips_already_unique_and_root_names() {
        let everything = |_: &str| true;
        // Имя уже `Unique_…` — второй префикс не наращивается.
        assert_eq!(
            unique_texture_variant("GUI/Creatures/Unique_Imp", everything),
            None
        );
        // Без папки — подмена в корне, как `name.substring(0, slash + 1)`.
        assert_eq!(
            unique_texture_variant("Imp", everything),
            Some("Unique_Imp".to_string())
        );
    }
}

