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
    /// Intersect in local mesh space with the same yaw/translation as the
    /// renderer. A direction need not be normalized if all candidates use
    /// the same ray.
    pub(crate) fn ray_hit(
        &self, origin: [f32; 3], direction: [f32; 3], translation: [f32; 3], yaw: f32,
    ) -> Option<f32> {
        let (sin, cos) = yaw.sin_cos();
        let rotate = |[x, y, z]: [f32; 3]| [x * cos - z * sin, y, x * sin + z * cos];
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f32; 3], b: [f32; 3]| [
            a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0],
        ];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
        let origin = rotate(sub(origin, translation));
        let direction = rotate(direction);
        let mut hit: Option<f32> = None;
        for group in &self.groups {
            for indices in group.indices.chunks_exact(3) {
                let (Some(&a), Some(&b), Some(&c)) = (
                    group.positions.get(indices[0] as usize),
                    group.positions.get(indices[1] as usize),
                    group.positions.get(indices[2] as usize),
                ) else { continue };
                let edge1 = sub(b, a);
                let edge2 = sub(c, a);
                let p = cross(direction, edge2);
                let det = dot(edge1, p);
                if det.abs() < 1e-6 { continue; }
                let rel = sub(origin, a);
                let u = dot(rel, p) / det;
                if !(0.0..=1.0).contains(&u) { continue; }
                let q = cross(rel, edge1);
                let v = dot(direction, q) / det;
                if v < 0.0 || u + v > 1.0 { continue; }
                let t = dot(edge2, q) / det;
                if t >= 0.0 && hit.is_none_or(|best| t < best) {
                    hit = Some(t);
                }
            }
        }
        hit
    }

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
    if digits == 0 || digits == stem.len() || stem[..digits].bytes().any(|b| b.is_ascii_digit()) {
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
            Some(KmfType::Grop) => self.group_mesh(name, &kmf, frame),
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

    /// Root translation attached by Java KmfModelLoader (in the same Y-up space
    /// as the vertex arrays). Not baked into the cached world meshes.
    pub(crate) fn local_origin(&mut self, name: &str) -> Option<[f32; 3]> {
        let kmf = self.animation_file(name)?;
        let [x, y, z] = kmf.anim.as_ref().map(|a| a.pos)
            .or_else(|| kmf.mesh.as_ref().map(|m| m.pos))?;
        Some([x, -z, y])
    }

    /// Java VisualEffect.loadMeshCollectionParts: independently rendered
    /// immediate children, not the flattened KMF group mesh.
    pub(crate) fn collection_parts(&mut self, name: &str) -> Vec<(String, [f32; 3])> {
        self.animation_file(name)
            .filter(|kmf| kmf.r#type == Some(KmfType::Grop))
            .map(|kmf| kmf.grops.iter().filter_map(|part| {
                let [x, y, z] = part.pos;
                let key = group_part_key(&part.name);
                (!key.is_empty() && x.is_finite() && y.is_finite() && z.is_finite())
                    .then_some((key, [x, -z, y]))
            }).take(256).collect())
            .unwrap_or_default()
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
        if kmf.r#type == Some(KmfType::Grop) {
            self.group_mesh(name, &kmf, 0.0)
        } else {
            leaf_mesh(&kmf, 0.0)
        }
    }

    fn group_mesh(&mut self, name: &str, kmf: &KmfFile, frame: f32) -> Option<MeshData> {
        flatten_group(name, kmf, frame, |part| self.animation_file(part))
    }
}

fn leaf_mesh(kmf: &KmfFile, frame: f32) -> Option<MeshData> {
    match kmf.r#type {
        Some(KmfType::Mesh) => static_mesh(kmf),
        Some(KmfType::Anim) => anim_frame(kmf, kmf.anim.as_ref()?, frame),
        _ => None,
    }
}

fn static_mesh(kmf: &KmfFile) -> Option<MeshData> {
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

// GROP contains named child models, not geometry. Expanding it here makes
// both the static and explicitly sampled frame consumers see the same parts.
fn flatten_group(
    name: &str, root: &KmfFile, frame: f32,
    load: impl FnMut(&str) -> Option<Arc<KmfFile>>,
) -> Option<MeshData> {
    let mut group = GroupAssembly {
        frame, load, path: vec![group_part_key(name)],
        groups: Vec::new(), remaining_parts: 1024, remaining_geometry: 1_000_000,
    };
    group.append(root, [0.0; 3]);
    (!group.groups.is_empty()).then_some(MeshData { groups: group.groups })
}

fn group_part_key(name: &str) -> String {
    let key = name.to_lowercase();
    key.strip_suffix(".kmf").unwrap_or(&key).to_owned()
}

struct GroupAssembly<F> {
    frame: f32,
    load: F,
    path: Vec<String>,
    groups: Vec<MeshGroup>,
    remaining_parts: usize,
    remaining_geometry: usize,
}

impl<F: FnMut(&str) -> Option<Arc<KmfFile>>> GroupAssembly<F> {
    fn append(&mut self, kmf: &KmfFile, offset: [f32; 3]) {
        if kmf.r#type == Some(KmfType::Grop) {
            // Active-path cycle detection keeps valid repeated sibling
            // parts, while depth/part budgets bound pathological groups.
            if self.path.len() >= 32 {
                return;
            }
            for part in &kmf.grops {
                if self.remaining_parts == 0 || self.remaining_geometry == 0 {
                    return;
                }
                self.remaining_parts -= 1;
                let key = group_part_key(&part.name);
                if self.path.contains(&key) {
                    continue;
                }
                let [x, y, z] = part.pos;
                // KmfModelLoader.createGroup maps KMF translation to Y-up.
                let translation = [offset[0] + x, offset[1] - z, offset[2] + y];
                if !translation.iter().all(|coordinate| coordinate.is_finite()) {
                    continue;
                }
                if let Some(child) = (self.load)(&key) {
                    self.path.push(key);
                    self.append(&child, translation);
                    self.path.pop();
                }
            }
        } else if let Some(mesh) = leaf_mesh(kmf, self.frame) {
            let geometry: usize = mesh.groups.iter()
                .map(|group| group.positions.len() + group.indices.len()).sum();
            if geometry > self.remaining_geometry {
                return;
            }
            self.remaining_geometry -= geometry;
            for mut group in mesh.groups {
                for vertex in &mut group.positions {
                    for axis in 0..3 {
                        vertex[axis] += offset[axis];
                    }
                }
                self.groups.push(group);
            }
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
mod grop_tests {
    use super::*;
    use ok_assets::kmf::{Grop, KmfMesh, MeshSprite, MeshVertex, Triangle};

    fn triangle() -> KmfFile {
        KmfFile {
            r#type: Some(KmfType::Mesh),
            mesh: Some(KmfMesh {
                geoms: vec![[0.0, 1.0, 2.0], [1.0, 1.0, 2.0], [0.0, 0.0, 2.0]],
                sprites: vec![MeshSprite {
                    triangles: vec![vec![Triangle { indices: [0, 1, 2] }]],
                    vertices: (0..3).map(|geom_index| MeshVertex {
                        geom_index,
                        normal: [0.0, 0.0, 1.0], ..MeshVertex::default()
                    }).collect(),
                    ..MeshSprite::default()
                }],
                ..KmfMesh::default()
            }),
            ..KmfFile::default()
        }
    }

    fn group(parts: &[(&str, [f32; 3])]) -> KmfFile {
        KmfFile {
            r#type: Some(KmfType::Grop),
            grops: parts.iter().map(|&(name, pos)| Grop { name: name.into(), pos }).collect(),
            ..KmfFile::default()
        }
    }

    #[test]
    fn texture_sorting_uses_lexical_order_when_the_prefix_contains_digits() {
        use std::cmp::Ordering;
        assert_eq!(texture_sorter("Room2Wall2", "Room2Wall10"), Ordering::Greater);
        assert_eq!(texture_sorter("Wall2", "Wall10"), Ordering::Less);
    }

    #[test]
    fn nested_grop_shows_each_child_with_converted_offsets_and_skips_only_bad_links() {
        let table = HashMap::from([
            ("nested", Arc::new(group(&[
                ("TrIaNgLe.KMF", [10.0, 20.0, 30.0]),
                ("root", [0.0; 3]), // cycle: the good sibling must still render
                ("unavailable", [0.0; 3]),
            ]))),
            ("triangle", Arc::new(triangle())),
        ]);
        let model = group(&[
            ("Nested", [1.0, 2.0, 3.0]), ("nested", [4.0, 5.0, 6.0]),
        ]);
        let expanded = flatten_group("Root", &model, 0.0, |name| table.get(name).cloned()).unwrap();
        assert_eq!(expanded.vertex_count(), 6);
        assert_eq!(expanded.groups[0].positions[0], [11.0, -35.0, 23.0]);
        assert_eq!(expanded.groups[1].positions[0], [14.0, -38.0, 26.0]);
        assert_eq!(expanded.groups[0].normals[0], [0.0, -1.0, 0.0]);
        assert_eq!(expanded.groups[1].indices, [0, 1, 2]);
    }
}


#[cfg(test)]
#[test]
fn mesh_pick_passes_through_empty_box_and_respects_translation_and_yaw() {
    let mesh = MeshData { groups: vec![MeshGroup {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        indices: vec![0, 1, 2],
        ..Default::default()
    }] };
    let rotation = std::f32::consts::FRAC_PI_2;
    let translation = [5.0, 2.0, 8.0];
    assert_eq!(mesh.ray_hit([6.0, 2.2, 7.8], [-1.0, 0.0, 0.0], translation, rotation), Some(1.0));
    assert_eq!(mesh.ray_hit([6.0, 2.8, 7.2], [-1.0, 0.0, 0.0], translation, rotation), None);
}
