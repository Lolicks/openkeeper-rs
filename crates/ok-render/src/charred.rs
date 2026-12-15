//! Порт `CharredOverlay`: обожжённая текстура поверх diffuse мёртвого тела.
//!
//! Шейдер материала не умеет второй слой текстуры, поэтому наложение
//! запекается в копию каждой diffuse-текстуры (один раз на источник) и
//! геометрия получает свою текстуру; общие оригиналы не трогаются.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use crate::mesh_cache::MeshData;
use crate::tex_cache::TextureCache;

/// Имя наложенной текстуры в EngineTextures (`AssetsConverter.
/// TEXTURES_FOLDER + "/CharredTexture.png"`).
pub const CHARRED_TEXTURE: &str = "Textures/CharredTexture.png";

/// Суффикс запечённой копии в кеше текстур.
const BAKED_SUFFIX: &str = "#charred";

/// Порт `CharredOverlay.createBakedTexture` без I/O: альфа-блендинг наложения
/// поверх источника, альфа источника сохраняется, наложение растянуто на
/// весь источник (ближайший пиксель).
///
/// Пиксели 0xAARRGGBB, как в `TextureCache`.
pub fn blend_charred(
    source: &[u32],
    (width, height): (u32, u32),
    overlay: &[u32],
    (overlay_width, overlay_height): (u32, u32),
) -> Option<Vec<u32>> {
    if width == 0 || height == 0 || overlay_width == 0 || overlay_height == 0 {
        return None;
    }
    let source_len = width as usize * height as usize;
    let overlay_len = overlay_width as usize * overlay_height as usize;
    if source.len() < source_len || overlay.len() < overlay_len {
        return None;
    }
    let channel = |pixel: u32, shift: u32| ((pixel >> shift) & 0xFF) as f32;
    let mut result = Vec::with_capacity(source_len);
    for y in 0..height {
        let overlay_y = (y * overlay_height / height) as usize;
        for x in 0..width {
            let source_pixel = source[y as usize * width as usize + x as usize];
            let overlay_x = (x * overlay_width / width) as usize;
            let overlay_pixel = overlay[overlay_y * overlay_width as usize + overlay_x];
            let a = channel(overlay_pixel, 24) / 255.0;
            let blend = |shift: u32| {
                (channel(source_pixel, shift) * (1.0 - a) + channel(overlay_pixel, shift) * a)
                    .round() as u32
            };
            // Альфа источника остаётся своей (`pixel.a` в Java).
            let alpha = source_pixel & 0xFF00_0000;
            result.push(alpha | (blend(16) << 16) | (blend(8) << 8) | blend(0));
        }
    }
    Some(result)
}

/// Порт `CharredOverlay.apply` для меша: каждая группа получает запечённую
/// текстуру (если источник и наложение есть в кеше). `None` в кеше текстур
/// оставляет меш как есть.
pub fn charred_mesh(mesh: &MeshData, textures: Option<&TextureCache>) -> MeshData {
    let Some(textures) = textures else {
        return mesh.clone();
    };
    // Все группы обожжены одинаково: ключ меша в кеше уже свой у каждого
    // кадра анимации, а запечённая текстура одна на источник.
    let mut mesh = mesh.clone();
    for group in &mut mesh.groups {
        if let Some(name) = group.texture.as_deref() {
            group.texture = Some(charred_texture(textures, name));
        }
        group.alternative_textures = group
            .alternative_textures
            .iter()
            .map(|name| charred_texture(textures, name))
            .collect();
    }
    mesh
}

/// Запечённая копия текстуры `diffuse` с наложением `CharredTexture`;
/// запекается один раз и кладётся в кеш под именем с суффиксом. При ошибке
/// возвращается исходное имя (Java тоже оставляет оригинал).
pub fn charred_texture(textures: &TextureCache, diffuse: &str) -> String {
    let baked = format!("{diffuse}{BAKED_SUFFIX}");
    if textures.has(&baked) {
        return baked;
    }
    let (Some((width, height, source)), Some((overlay_width, overlay_height, overlay))) =
        (textures.get(diffuse), textures.get(CHARRED_TEXTURE))
    else {
        return diffuse.to_string();
    };
    match blend_charred(
        &source,
        (width, height),
        &overlay,
        (overlay_width, overlay_height),
    ) {
        Some(pixels) => {
            textures.put(&baked, width, height, pixels);
            baked
        }
        None => diffuse.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Альфа наложения смешивает RGB, альфа источника сохраняется.
    #[test]
    fn blends_overlay_and_keeps_source_alpha() {
        let source = [0xFF00_0000u32, 0x8000_FF00];
        // Полупрозрачное белое наложение.
        let overlay = [0x80FF_FFFFu32];
        let blended = blend_charred(&source, (2, 1), &overlay, (1, 1)).unwrap();
        // Чёрный + 50% белого = 0x80 (128).
        assert_eq!(blended[0], 0xFF80_8080);
        // Альфа источника 0x80 остаётся, зелёный уходит к белому.
        assert_eq!(blended[1] >> 24, 0x80);
        let green = (blended[1] >> 8) & 0xFF;
        assert!(green > 0x80, "{green:#x}");
    }

    /// Нулевой размер или короткий буфер — запекания нет.
    #[test]
    fn rejects_empty_sizes() {
        assert_eq!(blend_charred(&[], (0, 1), &[0], (1, 1)), None);
        assert_eq!(blend_charred(&[0], (1, 1), &[], (0, 1)), None);
        assert_eq!(blend_charred(&[], (1, 1), &[0], (1, 1)), None);
    }

    /// Наложение растягивается на источник ближайшим пикселем.
    #[test]
    fn overlay_is_stretched_to_source() {
        // Overlay 2x1: [чёрный, белый] на источник 4x1.
        let overlay = [0xFF00_0000u32, 0xFFFF_FFFF];
        let source = [0xFF12_3456u32; 4];
        let blended = blend_charred(&source, (4, 1), &overlay, (2, 1)).unwrap();
        // x=0,1 -> overlay x=(0*2/4,1*2/4)=0; x=2,3 -> 1.
        assert_eq!(blended[0], 0xFF00_0000);
        assert_eq!(blended[1], 0xFF00_0000);
        assert_eq!(blended[2], 0xFFFF_FFFF);
        assert_eq!(blended[3], 0xFFFF_FFFF);
    }
}
