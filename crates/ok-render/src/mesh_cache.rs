//! Кеш terrain-мешей: KMF из Meshes.WAD → геометрия (Y-up) с материалами.
//!
//! Порт `KmfModelLoader` (этап): LOD0, вершины (x, -z, y), UV/32768,
//! группировка по материалам (texture name).

use std::collections::HashMap;
use std::path::Path;

use ok_assets::kmf::{KmfFile, KmfType};
use ok_assets::wad::WadFile;

/// Группа одного материала.
#[derive(Debug, Clone, Default)]
pub struct MeshGroup {
    /// Имя текстуры из материала KMF (для кеша EngineTextures).
    pub texture: Option<String>,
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

/// Кеш мешей.
pub struct MeshCache {
    wad: WadFile,
    /// Имя entry в нижнем регистре → настоящее имя в WAD (как canonical path в Java).
    names: HashMap<String, String>,
    parsed: HashMap<String, Option<MeshData>>,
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

    fn load_mesh(&mut self, name: &str) -> Option<MeshData> {
        let kmf_name = format!("{name}.kmf");
        let actual = self.names.get(&kmf_name)?;
        let bytes = self.wad.get_file_data(actual).ok()?;
        let kmf = KmfFile::parse(&bytes).ok()?;
        if kmf.r#type != Some(KmfType::Mesh) {
            return None;
        }
        let mesh = kmf.mesh.as_ref()?;

        let mut groups: Vec<MeshGroup> = Vec::new();

        for sprite in &mesh.sprites {
            let material = kmf
                .materials
                .get(sprite.material_index as usize)
                .cloned()
                .unwrap_or_default();
            let texture = material.textures.first().cloned();

            // LOD0
            let Some(triangles) = sprite.triangles.first() else {
                continue;
            };
            if triangles.is_empty() {
                continue;
            }

            // Вершины спрайта: порт KmfModelLoader — (v.x, -v.z, v.y), Y-up.
            // `mesh.pos` НЕ прибавляем: в Java `AssetUtils.loadModel` сразу
            // вызывает `resetSpatial`, который обнуляет localTranslation
            // модели (включая `node.setLocalTranslation(pos)` из KMF-лоадера).
            // Геометрия KMF уже в мировых координатах: пол y=1, верх y=2.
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

            let mut indices = Vec::with_capacity(triangles.len() * 3);
            for tri in triangles {
                for i in 0..3 {
                    let vi = tri.indices[i] as usize;
                    if vi < positions.len() {
                        indices.push(vi as u32);
                    }
                }
            }

            // Группировка по текстуре
            if let Some(group) = groups.iter_mut().find(|g| g.texture == texture) {
                let base = group.positions.len() as u32;
                group.positions.extend(positions);
                group.normals.extend(normals);
                group.uvs.extend(uvs);
                group.indices.extend(indices.iter().map(|i| i + base));
            } else {
                groups.push(MeshGroup {
                    texture,
                    positions,
                    normals,
                    uvs,
                    indices,
                });
            }
        }

        if groups.is_empty() {
            return None;
        }
        Some(MeshData { groups })
    }
}
