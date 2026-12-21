//! Экранный UI-слой Direct3D 9 (Nifty-подобный): текст из [`FontAsset`] и
//! картинки из EngineTextures.
//!
//! Модуль не зависит от D3D: он только строит батчи вершин с форматом
//! `XYZRHW | DIFFUSE | TEX1` (экранные координаты, цвет, UV). Загрузка
//! оригинальных текстур и `DrawPrimitiveUP` — в `d3d9.rs`.
//!
//! # Граница с `ok-ui`
//!
//! Команды отрисовки берутся напрямую из `ok_ui::DrawCommand`: сплошная
//! заливка, картинка с UV или текст с выравниванием. [`build`] переводит их в
//! батчи вершин; имя шрифта (`font`) сопоставляется с [`FontAsset`] по
//! `info face=`, а `size` задаёт масштаб глифов.
//!
//! # Координаты
//!
//! Начало — левый верхний угол окна, X вправо, Y вниз, как у Nifty и
//! `D3DFVF_XYZRHW`. Шрифты в [`FontAsset`] — тоже с началом в левом верхнем
//! углу страницы (AngelCode `.fnt`), поэтому `glyph.y_offset` прибавляется к
//! верхней границе строки без инверсии.

use std::collections::HashMap;

use ok_assets::font::{FontAsset, Glyph};
pub use ok_ui::{DrawCommand, DrawKind, HAlign, VAlign};

/// `D3DFVF_XYZRHW | D3DFVF_DIFFUSE | D3DFVF_TEX1`.
///
/// Значения D3D: `XYZRHW = 0x004`, `DIFFUSE = 0x040`, `TEX1 = 0x100`.
pub const FVF: u32 = 0x004 | 0x040 | 0x100;

/// Экранная вершина текстурного UI: 28 байт, как `CursorVertex` в `d3d9.rs`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Обратная W; для экранных координат D3D9 ожидает 1.0.
    pub rhw: f32,
    /// 0xAARRGGBB (тинт/цвет текста).
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// Источник, из которого берётся текстура батча.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BatchTexture {
    /// Сплошная заливка цветом: текстура не нужна.
    Solid,
    /// Оригинальная текстура EngineTextures (имя как у `TextureCache::get`).
    Image(String),
    /// Страница атласа шрифта: индекс `FontAsset` и номер страницы.
    FontPage { font: usize, page: u32 },
}

/// Смежные треугольники с одной текстурой. Порядок батчей = порядок команд.
#[derive(Clone, Debug)]
pub struct UiBatch {
    pub texture: BatchTexture,
    pub vertices: Vec<UiVertex>,
}

/// Наличие оригинальной текстуры по имени (без декодирования пикселей).
///
/// Реализуется для [`crate::tex_cache::TextureCache`]; в тестах — заглушкой.
pub trait TexturePresence {
    fn has_texture(&self, name: &str) -> bool;
}

impl TexturePresence for crate::tex_cache::TextureCache {
    fn has_texture(&self, name: &str) -> bool {
        self.has(name)
    }
}

/// Построить батчи вершин для команд [`ok_ui::DrawCommand`].
///
/// `fonts` — шрифты, на которые ссылаются команды текста; `textures` —
/// оригинальные текстуры для команд-картинок. Картинки с отсутствующим именем
/// пропускаются (с предупреждением в лог), текст — с пропуском отсутствующих
/// глифов.
pub fn build<T: TexturePresence + ?Sized>(
    commands: &[DrawCommand],
    fonts: &[FontAsset],
    textures: &T,
) -> Vec<UiBatch> {
    build_cached(commands, fonts, textures, &mut GlyphCache::default())
}

/// Cache glyph indices, not glyph geometry or atlas pixels. Compare the
/// character sequence so replacing a screen's fonts cannot reuse stale indices.
#[derive(Default)]
pub(crate) struct GlyphCache {
    characters: Vec<Vec<u32>>,
    maps: Vec<HashMap<u32, usize>>,
    missing_images: std::collections::HashSet<String>,
}

impl GlyphCache {
    fn refresh(&mut self, fonts: &[FontAsset]) {
        if self.characters.len() == fonts.len()
            && self.characters.iter().zip(fonts).all(|(codes, font)|
                codes.iter().copied().eq(font.glyphs.iter().map(|glyph| glyph.character)))
        {
            return;
        }
        self.characters = fonts.iter().map(|font| {
            font.glyphs.iter().map(|glyph| glyph.character).collect()
        }).collect();
        self.maps = fonts.iter().map(|font| {
            let mut map: HashMap<u32, usize> = font.glyphs
                .iter()
                .enumerate()
                .map(|(index, glyph)| (glyph.character, index))
                .collect();
            // Russian BF4 fonts can store Cyrillic at Windows-1251 byte positions.
            // Keep native Unicode entries and the original STR codes intact.
            if !map.contains_key(&0x410) && map.contains_key(&0xc0) {
                for (code, slot) in (0x410..=0x44f).zip(0xc0..=0xff)
                    .chain([(0x401, 0xa8), (0x451, 0xb8)]) {
                    if let Some(&index) = map.get(&slot) {
                        map.entry(code).or_insert(index);
                    }
                }
            }
            map
        }).collect();
    }
}

pub(crate) fn build_cached<T: TexturePresence + ?Sized>(
    commands: &[DrawCommand],
    fonts: &[FontAsset],
    textures: &T,
    cache: &mut GlyphCache,
) -> Vec<UiBatch> {
    if commands.iter().any(|cmd| matches!(&cmd.kind, DrawKind::Text { .. })) {
        cache.refresh(fonts);
    }
    let glyph_maps = &cache.maps;
    let line_heights: Vec<f32> = fonts.iter().map(line_height).collect();

    let mut batches: Vec<UiBatch> = Vec::new();
    for command in commands {
        let rect = command.rect;
        match &command.kind {
            DrawKind::Solid { color } => build_solid(&mut batches, rect, *color),
            DrawKind::Image { texture, uv, color } => {
                if textures.has_texture(texture) {
                    build_image(&mut batches, rect, texture, *uv, *color);
                } else if !cache.missing_images.contains(texture) {
                    log::warn!("UI: нет оригинальной текстуры {:?}", texture);
                    cache.missing_images.insert(texture.clone());
                }
            }
            DrawKind::ProgressSector { fraction, texture, color } => {
                let source = match texture {
                    Some(name) if textures.has_texture(name) => BatchTexture::Image(name.clone()),
                    Some(_) => continue,
                    None => BatchTexture::Solid,
                };
                build_progress_sector(&mut batches, rect, *fraction, source, *color);
            }
            DrawKind::Text {
                text,
                font,
                size,
                color,
                halign,
                valign,
            } => match resolve_font(fonts, font, *size) {
                Some(index) => build_text(
                    &mut batches,
                    rect,
                    text,
                    font.starts_with("speechText/"),
                    index,
                    *size,
                    *color,
                    *halign,
                    *valign,
                    fonts,
                    glyph_maps,
                    &line_heights,
                ),
                None => log::warn!("UI: нет шрифта {:?} размера {}", font, size),
            },
        }
    }
    batches
}

/// Имя `info face=` из `.fnt` (например, `Frontend14`).
fn face_of(fnt: &str) -> Option<&str> {
    let rest = &fnt[fnt.find("face=\"")? + 6..];
    Some(&rest[..rest.find('"')?])
}

/// Нативный размер `info ... size=` из `.fnt`.
fn native_size(fnt: &str) -> Option<u32> {
    let rest = &fnt[fnt.find("size=")? + 5..];
    rest.chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

/// Число в конце имени (`Frontend28` → 28).
fn trailing_number(text: &str) -> Option<u32> {
    let digits = text.chars().rev().take_while(|c| c.is_ascii_digit()).count();
    text[text.len() - digits..].parse().ok()
}

/// Найти шрифт по имени, затем по размеру; иначе — первый доступный.
fn resolve_font(fonts: &[FontAsset], name: &str, size: u32) -> Option<usize> {
    let wanted = trailing_number(name).unwrap_or(size);
    let mut by_size = None;
    for (index, font) in fonts.iter().enumerate() {
        if let Some(face) = face_of(&font.fnt) {
            // В разметке Nifty имя шрифта может быть путём
            // (`Interface/Fonts/Frontend14.fnt`), а face — `Frontend14`.
            if face == name || name.contains(face) {
                return Some(index);
            }
        }
        if by_size.is_none() && native_size(&font.fnt) == Some(wanted) {
            by_size = Some(index);
        }
    }
    by_size.or_else(|| (!fonts.is_empty()).then_some(0))
}

/// Добавить квад, склеивая его с последним батчем при той же текстуре.
fn push_quad(batches: &mut Vec<UiBatch>, texture: BatchTexture, vertices: [UiVertex; 6]) {
    if let Some(last) = batches.last_mut() {
        if last.texture == texture {
            last.vertices.extend_from_slice(&vertices);
            return;
        }
    }
    batches.push(UiBatch {
        texture,
        vertices: vertices.to_vec(),
    });
}

/// `[x0,y0] → [x1,y0] → [x0,y1]` и второй треугольник, по часовой в экранных
/// координатах (Y вниз); cull при отрисовке UI отключён.
#[allow(clippy::too_many_arguments)]
fn quad(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    color: u32,
) -> [UiVertex; 6] {
    let v = |x: f32, y: f32, u: f32, v: f32| UiVertex {
        x,
        y,
        z: 0.0,
        rhw: 1.0,
        color,
        u,
        v,
    };
    [
        v(x0, y0, u0, v0),
        v(x1, y0, u1, v0),
        v(x0, y1, u0, v1),
        v(x0, y1, u0, v1),
        v(x1, y0, u1, v0),
        v(x1, y1, u1, v1),
    ]
}

fn build_solid(batches: &mut Vec<UiBatch>, rect: [f32; 4], color: u32) {
    if !(rect[2] > 0.0 && rect[3] > 0.0) {
        return;
    }
    let vertices = quad(
        rect[0],
        rect[1],
        rect[0] + rect[2],
        rect[1] + rect[3],
        0.0,
        0.0,
        0.0,
        0.0,
        color,
    );
    push_quad(batches, BatchTexture::Solid, vertices);
}

/// Angular UV threshold in the Java shader, clipped to the actual icon rectangle.
fn build_progress_sector(
    batches: &mut Vec<UiBatch>, rect: [f32; 4], fraction: f32, texture: BatchTexture, color: u32,
) {
    if !(fraction > 0.0 && rect[2] > 0.0 && rect[3] > 0.0) { return; }
    let vertex = |u: f32, v: f32| UiVertex {
        x: rect[0] + rect[2] * u, y: rect[1] + rect[3] * v,
        z: 0.0, rhw: 1.0, color, u, v,
    };
    if fraction >= 1.0 {
        push_quad(batches, texture, quad(rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3],
            0.0, 0.0, 1.0, 1.0, color));
        return;
    }
    if !batches.last().is_some_and(|b| b.texture == texture) {
        batches.push(UiBatch { texture, vertices: Vec::new() });
    }
    let verts = &mut batches.last_mut().unwrap().vertices;
    let centre = vertex(0.5, 0.5);
    let mut prev = vertex(0.5, 0.0);
    for (turn, u, v) in [(0.125, 1.0, 0.0), (0.375, 1.0, 1.0),
                          (0.625, 0.0, 1.0), (0.875, 0.0, 0.0)] {
        if fraction <= turn { break; }
        let corner = vertex(u, v);
        verts.extend([centre, prev, corner]);
        prev = corner;
    }
    let (dx, cos) = (fraction * std::f32::consts::TAU).sin_cos();
    let dy = -cos;
    let r = 0.5 / dx.abs().max(dy.abs());
    verts.extend([centre, prev, vertex(0.5 + r * dx, 0.5 + r * dy)]);
}

fn build_image(
    batches: &mut Vec<UiBatch>,
    rect: [f32; 4],
    texture: &str,
    uv: [f32; 4],
    color: u32,
) {
    if !(rect[2] > 0.0 && rect[3] > 0.0) {
        return;
    }
    let [u0, v0, u1, v1] = uv;
    let vertices = quad(
        rect[0],
        rect[1],
        rect[0] + rect[2],
        rect[1] + rect[3],
        u0,
        v0,
        u1,
        v1,
        color,
    );
    push_quad(batches, BatchTexture::Image(texture.to_owned()), vertices);
}

/// Measure and wrap at the native text size. Briefing's Nifty labels relayout
/// around the text height, rather than squeezing a paragraph into one row.
pub(crate) fn wrap_to_natural_height(
    text: &str, font_name: &str, size: u32, width: f32, fonts: &[FontAsset],
) -> Option<(String, u32)> {
    let font = &fonts[resolve_font(fonts, font_name, size)?];
    if width <= 0.0 || size == 0 { return None; }
    let scale = size as f32 / native_size(&font.fnt).unwrap_or(size).max(1) as f32;
    let advances: HashMap<u32, f32> = font.glyphs.iter().map(|glyph| {
        (glyph.character, glyph_advance(glyph) * scale)
    }).collect();
    let lines = wrap_lines(text, width, |ch| advances.get(&(ch as u32)).copied().unwrap_or_default());
    let height = line_height(font) * scale * lines.len() as f32;
    Some((lines.join("\n"), height.ceil() as u32))
}

fn wrap_lines(text: &str, width: f32, advance: impl Fn(char) -> f32) -> Vec<&str> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut rest = paragraph.trim();
        loop {
            let mut used = 0.0;
            let mut space = None;
            let mut end = rest.len();
            for (i, ch) in rest.char_indices() {
                if ch.is_whitespace() { space = Some(i); }
                used += advance(ch);
                if i > 0 && used > width {
                    end = space.unwrap_or(i);
                    break;
                }
            }
            lines.push(rest[..end].trim_end());
            rest = rest[end..].trim_start();
            if rest.is_empty() { break; }
        }
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn build_text(
    batches: &mut Vec<UiBatch>,
    rect: [f32; 4],
    text: &str,
    wrap: bool,
    font_index: usize,
    size: u32,
    color: u32,
    halign: HAlign,
    valign: VAlign,
    fonts: &[FontAsset],
    glyph_maps: &[HashMap<u32, usize>],
    line_heights: &[f32],
) {
    let Some(font) = fonts.get(font_index) else {
        log::warn!("UI: нет шрифта с индексом {}", font_index);
        return;
    };
    let Some(glyph_map) = glyph_maps.get(font_index) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    let native = native_size(&font.fnt).unwrap_or(size).max(1);
    let mut scale = size as f32 / native as f32;
    if !(scale.is_finite() && scale > 0.0) {
        return;
    }
    let height = line_heights.get(font_index).copied().unwrap_or(0.0);
    let lines = if wrap && rect[2] > 0.0 && rect[3] > 0.0 {
        let lines = wrap_lines(text, rect[2], |ch| {
            glyph_map.get(&(ch as u32)).map_or(0.0, |&i| glyph_advance(&font.glyphs[i]) * scale)
        });
        if height > 0.0 {
            scale = scale.min(rect[3] / (height * lines.len() as f32));
        }
        lines
    } else {
        text.split('\n').collect()
    };
    let line_step = height * scale;
    let advances: Vec<f32> = lines
        .iter()
        .map(|line| line_advance(line, font, glyph_map, scale))
        .collect();
    let widest = advances.iter().copied().fold(0.0f32, f32::max);
    let box_width = if rect[2] > 0.0 { rect[2] } else { widest };
    let total_height = line_step * lines.len() as f32;
    let top = match valign {
        VAlign::Top => rect[1],
        VAlign::Center => rect[1] + (rect[3] - total_height) * 0.5,
        VAlign::Bottom => rect[1] + rect[3] - total_height,
    };

    for (line_index, line) in lines.iter().enumerate() {
        let line_total = advances[line_index];
        let mut pen_x = match halign {
            HAlign::Left => rect[0],
            HAlign::Center => rect[0] + (box_width - line_total) * 0.5,
            HAlign::Right => rect[0] + box_width - line_total,
        };
        let line_y = top + line_index as f32 * line_step;

        for character in line.chars() {
            let Some(&glyph_index) = glyph_map.get(&(character as u32)) else {
                continue;
            };
            let glyph = &font.glyphs[glyph_index];

            if glyph.width > 0 && glyph.height > 0 {
                if let Some((page_width, page_height, _)) = font.pages.get(glyph.page as usize) {
                    if *page_width > 0 && *page_height > 0 {
                        let x0 = pen_x + glyph.x_offset as f32 * scale;
                        let y0 = line_y + glyph.y_offset as f32 * scale;
                        let x1 = x0 + glyph.width as f32 * scale;
                        let y1 = y0 + glyph.height as f32 * scale;
                        let u0 = glyph.x as f32 / *page_width as f32;
                        let v0 = glyph.y as f32 / *page_height as f32;
                        let u1 = (glyph.x + glyph.width) as f32 / *page_width as f32;
                        let v1 = (glyph.y + glyph.height) as f32 / *page_height as f32;
                        let vertices = quad(x0, y0, x1, y1, u0, v0, u1, v1, color);
                        push_quad(
                            batches,
                            BatchTexture::FontPage {
                                font: font_index,
                                page: glyph.page,
                            },
                            vertices,
                        );
                    }
                }
            }

            pen_x += glyph_advance(glyph) * scale;
        }
    }
}

/// Ширина продвижения глифа в пикселях шрифта.
///
/// `x_advance` из `.fnt` — `outerWidth` BF4; у пробельных/пустых глифов он
/// может быть 0, тогда берём ширину (чтобы текст не «слипался»).
fn glyph_advance(glyph: &Glyph) -> f32 {
    if glyph.x_advance > 0 {
        glyph.x_advance as f32
    } else {
        glyph.width as f32
    }
}

fn line_advance(
    line: &str,
    font: &FontAsset,
    glyph_map: &HashMap<u32, usize>,
    scale: f32,
) -> f32 {
    line.chars()
        .filter_map(|character| glyph_map.get(&(character as u32)))
        .map(|&index| glyph_advance(&font.glyphs[index]) * scale)
        .sum()
}

/// `common lineHeight=` из `.fnt`; запасной вариант — максимальная высота
/// глифа, затем сторона страницы.
fn line_height(font: &FontAsset) -> f32 {
    const KEY: &str = "common lineHeight=";
    if let Some(start) = font.fnt.find(KEY) {
        let rest = &font.fnt[start + KEY.len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(value) = digits.parse::<f32>() {
            if value > 0.0 {
                return value;
            }
        }
    }
    font.glyphs
        .iter()
        .map(|glyph| glyph.height)
        .max()
        .filter(|height| *height > 0)
        .map(|height| height as f32)
        .unwrap_or(font.image_size as f32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn research_sector_reveals_square_corners_clockwise_without_stretching_uvs() {
        let rect = [20.0, 30.0, 80.0, 40.0];
        let tex = BatchTexture::Image("frame".into());
        let mut batches = Vec::new();
        for empty in [0.0, -1.0, f32::NAN] {
            build_progress_sector(&mut batches, rect, empty, tex.clone(), 0);
        }
        assert!(batches.is_empty());
        build_progress_sector(&mut batches, rect, 0.25, tex.clone(), 123);
        let v = &batches[0].vertices;
        assert_eq!(v.len(), 6);
        assert_eq!((v[1].u, v[1].v), (0.5, 0.0));
        assert_eq!((v[2].u, v[2].v), (1.0, 0.0));
        assert!((v[5].u - 1.0).abs() < 1e-5 && (v[5].v - 0.5).abs() < 1e-5);
        for point in v {
            assert_eq!(point.x, rect[0] + point.u * rect[2]);
            assert_eq!(point.y, rect[1] + point.v * rect[3]);
        }
        build_progress_sector(&mut batches, rect, 1.5, tex, 123);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].vertices.len(), 12);
    }

    #[test]
    fn speech_wraps_unicode_words_and_respects_explicit_breaks() {
        let lines = super::wrap_lines("Сердце Подземелья\nА Б", 6.0, |_| 1.0);
        assert_eq!(lines, ["Сердце", "Подзем", "елья", "А Б"]);
        assert_eq!(super::wrap_lines("ЯЯ", 0.1, |_| 1.0), ["Я", "Я"]);
    }
    use super::*;

    fn glyph(character: char, x: u32, y: u32, w: u32, h: u32, xa: i32) -> Glyph {
        Glyph {
            character: character as u32,
            x,
            y,
            width: w,
            height: h,
            x_offset: 0,
            y_offset: 0,
            x_advance: xa,
            page: 0,
        }
    }

    fn font_with(face: &str, size: u32, glyphs: Vec<Glyph>) -> FontAsset {
        FontAsset {
            fnt: format!(
                "info face=\"{face}\" size={size} bold=0 \n\
                 common lineHeight=2 base=1 scaleW=4 scaleH=4 pages=1 packed=0 \n"
            ),
            pages: vec![(4, 4, vec![0u32; 16])],
            glyphs,
            page_file_names: vec!["Test10.png".to_string()],
            image_size: 4,
        }
    }

    fn text_cmd(
        rect: [f32; 4],
        text: &str,
        font: &str,
        size: u32,
        color: u32,
        halign: HAlign,
        valign: VAlign,
    ) -> DrawCommand {
        DrawCommand {
            rect,
            kind: DrawKind::Text {
                text: text.to_string(),
                font: font.to_string(),
                size,
                color,
                halign,
                valign,
            },
        }
    }

    fn image_cmd(rect: [f32; 4], texture: &str, uv: [f32; 4], color: u32) -> DrawCommand {
        DrawCommand {
            rect,
            kind: DrawKind::Image {
                texture: texture.to_string(),
                uv,
                color,
            },
        }
    }

    struct FakeTextures(Vec<&'static str>);

    impl TexturePresence for FakeTextures {
        fn has_texture(&self, name: &str) -> bool {
            self.0.contains(&name)
        }
    }

    #[test]
    fn cached_glyphs_match_uncached_output_after_a_font_reorder() {
        let textures = FakeTextures(Vec::new());
        let commands = [text_cmd(
            [10.0, 20.0, 30.0, 25.0], "AБ", "Frontend10", 10,
            u32::MAX, HAlign::Left, VAlign::Top,
        )];
        let mut cache = GlyphCache::default();
        let mut fonts = [font_with("Frontend10", 10,
            vec![glyph('A', 0, 0, 2, 2, 3), glyph('Б', 2, 0, 2, 2, 3)])];
        let compare = |fonts: &[FontAsset], cache: &mut GlyphCache| {
            let expected = build(&commands, fonts, &textures);
            let cached = build_cached(&commands, fonts, &textures, cache);
            assert_eq!(expected.len(), cached.len());
            assert_eq!(cached[0].vertices.len(), 12);
            for (expected, actual) in expected.iter().zip(&cached) {
                assert_eq!(expected.texture, actual.texture);
                assert_eq!(expected.vertices, actual.vertices);
            }
        };
        compare(&fonts, &mut cache);
        compare(&fonts, &mut cache);
        fonts[0].glyphs.swap(0, 1);
        compare(&fonts, &mut cache);
    }

    #[test]
    fn vertex_layout_matches_d3d_screen_format() {
        assert_eq!(FVF, 0x144);
        assert_eq!(std::mem::size_of::<UiVertex>(), 28);
        assert_eq!(std::mem::align_of::<UiVertex>(), 4);
    }

    #[test]
    fn text_builds_glyph_quads_with_atlas_uv_and_advance() {
        let fonts = [font_with("Frontend10", 10, vec![glyph('A', 0, 0, 2, 2, 3)])];
        let textures = FakeTextures(Vec::new());
        let commands = [text_cmd(
            [10.0, 20.0, 0.0, 10.0],
            "AA",
            "Frontend10",
            10,
            0xFF00_FF00,
            HAlign::Left,
            VAlign::Top,
        )];

        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].texture, BatchTexture::FontPage { font: 0, page: 0 });
        assert_eq!(batches[0].vertices.len(), 12);

        let first = batches[0].vertices[0];
        assert_eq!((first.x, first.y), (10.0, 20.0));
        assert_eq!((first.u, first.v), (0.0, 0.0));
        assert_eq!(first.color, 0xFF00_FF00);
        assert_eq!(batches[0].vertices[6].x, 13.0);
    }

    #[test]
    fn alignment_is_relative_to_command_rect() {
        let fonts = [font_with("Frontend10", 10, vec![glyph('A', 0, 0, 2, 2, 3)])];
        let textures = FakeTextures(Vec::new());
        // Строка "AA" шириной 6 в блоке 20 → центр 7, право 14.
        let commands = [text_cmd(
            [100.0, 0.0, 20.0, 10.0],
            "AA",
            "Frontend10",
            10,
            0xFFFF_FFFF,
            HAlign::Center,
            VAlign::Top,
        )];
        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches[0].vertices[0].x, 107.0);

        let commands = [text_cmd(
            [100.0, 0.0, 20.0, 10.0],
            "AA",
            "Frontend10",
            10,
            0xFFFF_FFFF,
            HAlign::Right,
            VAlign::Top,
        )];
        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches[0].vertices[0].x, 114.0);
    }

    #[test]
    fn valign_centers_single_line_in_rect() {
        let fonts = [font_with("Frontend10", 10, vec![glyph('A', 0, 0, 2, 2, 3)])];
        let textures = FakeTextures(Vec::new());
        // Высота строки 2, блок 10 → верх 20 + (10 - 2) / 2 = 24.
        let commands = [text_cmd(
            [0.0, 20.0, 10.0, 10.0],
            "A",
            "Frontend10",
            10,
            0xFFFF_FFFF,
            HAlign::Left,
            VAlign::Center,
        )];
        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches[0].vertices[0].y, 24.0);
    }

    #[test]
    fn image_quad_uses_requested_uv_tint_and_size() {
        let fonts: [FontAsset; 0] = [];
        let textures = FakeTextures(vec!["icon"]);
        let commands = [image_cmd(
            [5.0, 6.0, 10.0, 20.0],
            "icon",
            [0.25, 0.5, 0.75, 1.0],
            0x80FF_FF00,
        )];

        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].texture, BatchTexture::Image("icon".to_string()));
        let v = &batches[0].vertices;
        assert_eq!(v.len(), 6);
        assert_eq!((v[0].x, v[0].y), (5.0, 6.0));
        assert_eq!((v[0].u, v[0].v), (0.25, 0.5));
        assert_eq!((v[5].x, v[5].y), (15.0, 26.0));
        assert_eq!((v[5].u, v[5].v), (0.75, 1.0));
        assert!(v.iter().all(|vertex| vertex.color == 0x80FF_FF00));
    }

    #[test]
    fn solid_fill_has_no_texture_and_keeps_order() {
        let fonts: [FontAsset; 0] = [];
        let textures = FakeTextures(vec!["a"]);
        let commands = [
            image_cmd([0.0, 0.0, 1.0, 1.0], "a", [0.0, 0.0, 1.0, 1.0], 0xFFFF_FFFF),
            DrawCommand {
                rect: [2.0, 0.0, 4.0, 4.0],
                kind: DrawKind::Solid { color: 0xFF00_00FF },
            },
            image_cmd([6.0, 0.0, 1.0, 1.0], "a", [0.0, 0.0, 1.0, 1.0], 0xFFFF_FFFF),
        ];
        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[1].texture, BatchTexture::Solid);
        assert_eq!(batches[1].vertices.len(), 6);
        assert!(batches[1].vertices.iter().all(|v| v.color == 0xFF00_00FF));
    }

    #[test]
    fn missing_texture_is_skipped() {
        let fonts: [FontAsset; 0] = [];
        let textures = FakeTextures(Vec::new());
        let commands = [image_cmd(
            [0.0, 0.0, 4.0, 4.0],
            "absent",
            [0.0, 0.0, 1.0, 1.0],
            0xFFFF_FFFF,
        )];
        assert!(build(&commands, &fonts, &textures).is_empty());
    }

    #[test]
    fn russian_bf4_buttons_accept_unicode_labels() {
        let fonts = [font_with("Frontend20", 20, vec![glyph('À', 0, 0, 4, 4, 5)])];
        let commands = [text_cmd([0., 0., 100., 28.], "А", "Frontend20", 20,
            0xffff_ffff, HAlign::Left, VAlign::Top)];
        assert_eq!(build(&commands, &fonts, &FakeTextures(Vec::new()))[0].vertices.len(), 6);
    }

    #[test]
    fn font_resolves_by_face_name() {
        let fonts = [
            font_with("Frontend10", 10, vec![glyph('A', 0, 0, 2, 2, 3)]),
            font_with("Frontend28", 28, vec![glyph('A', 0, 0, 4, 4, 5)]),
        ];
        let textures = FakeTextures(Vec::new());
        let commands = [text_cmd(
            [0.0, 0.0, 100.0, 28.0],
            "A",
            "Frontend28",
            28,
            0xFFFF_FFFF,
            HAlign::Left,
            VAlign::Top,
        )];
        let batches = build(&commands, &fonts, &textures);
        assert_eq!(
            batches[0].texture,
            BatchTexture::FontPage { font: 1, page: 0 }
        );
        // Масштаб 28 / 28 = 1: глиф 4×4.
        assert_eq!(batches[0].vertices[1].x, 4.0);
    }

    #[test]
    fn empty_text_and_zero_rects_are_ignored() {
        let fonts = [font_with("Frontend10", 10, vec![glyph('A', 0, 0, 2, 2, 3)])];
        let textures = FakeTextures(vec!["icon"]);
        let commands = [
            text_cmd(
                [0.0, 0.0, 10.0, 10.0],
                "",
                "Frontend10",
                10,
                0xFFFF_FFFF,
                HAlign::Left,
                VAlign::Top,
            ),
            image_cmd([0.0, 0.0, 0.0, 4.0], "icon", [0.0, 0.0, 1.0, 1.0], 0xFFFF_FFFF),
        ];
        assert!(build(&commands, &fonts, &textures).is_empty());
    }
}
