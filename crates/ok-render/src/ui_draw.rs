//! Экранный UI-слой Direct3D 9 (Nifty-подобный): текст из [`FontAsset`] и
//! картинки из EngineTextures.
//!
//! Модуль не зависит от D3D: он только строит батчи вершин с форматом
//! `XYZRHW | DIFFUSE | TEX1` (экранные координаты, цвет, UV). Загрузка
//! оригинальных текстур и `DrawPrimitiveUP` — в `d3d9.rs`.
//!
//! # Граница с `ok-ui`
//!
//! Ожидаемый `ok_ui::DrawCommand` описывает ровно те же две операции — текст и
//! картинку. Пока crate `ok-ui` отсутствует в репозитории, модель команд
//! объявлена здесь ([`DrawCommand`], [`TextDraw`], [`ImageDraw`]); адаптер
//! (`impl From<&ok_ui::DrawCommand> for DrawCommand`) добавляется в одном месте,
//! как только crate появится. `d3d9::Renderer::draw_ui` принимает именно эту
//! модель, поэтому остальной код от переезда не меняется.
//!
//! # Координаты
//!
//! Начало — левый верхний угол окна, X вправо, Y вниз, как у Nifty и
//! `D3DFVF_XYZRHW`. Шрифты в [`FontAsset`] — тоже с началом в левом верхнем
//! углу страницы (AngelCode `.fnt`), поэтому `glyph.y_offset` прибавляется к
//! верхней границе строки без инверсии.

use std::collections::HashMap;

use ok_assets::font::{FontAsset, Glyph};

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

/// Горизонтальное выравнивание строки относительно `x`/`width`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Текстовая команда: рисует строку шрифтом `font` (индекс в `&[FontAsset]`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextDraw {
    /// Индекс в массиве `FontAsset`, переданном в [`build`].
    pub font: usize,
    pub text: String,
    /// Левый верхний угол блока текста (пиксели окна).
    pub x: f32,
    pub y: f32,
    /// Ширина блока для выравнивания; `None` — по самой длинной строке.
    pub width: Option<f32>,
    pub align: Align,
    /// 1.0 — нативный размер шрифта (пиксель глифа = пиксель экрана).
    pub scale: f32,
    /// 0xAARRGGBB.
    pub color: u32,
}

impl TextDraw {
    pub fn new(font: usize, text: impl Into<String>, x: f32, y: f32) -> Self {
        Self {
            font,
            text: text.into(),
            x,
            y,
            width: None,
            align: Align::Left,
            scale: 1.0,
            color: 0xFFFF_FFFF,
        }
    }

    pub fn with_color(mut self, color: u32) -> Self {
        self.color = color;
        self
    }

    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Выравнивание внутри блока шириной `width` (пиксели).
    pub fn with_align(mut self, align: Align, width: f32) -> Self {
        self.align = align;
        self.width = Some(width);
        self
    }
}

/// Команда картинки: квад `w × h` с текстурой `texture` и тинтом `color`.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageDraw {
    /// Имя ресурса в `TextureCache`/EngineTextures (как у `ensure_texture`).
    pub texture: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Нормализованные UV `[u0, v0, u1, v1]`; по умолчанию весь кадр.
    pub uv: [f32; 4],
    /// 0xAARRGGBB; модулирует текстуру (тинт).
    pub color: u32,
}

impl ImageDraw {
    pub fn new(texture: impl Into<String>, x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            texture: texture.into(),
            x,
            y,
            w,
            h,
            uv: [0.0, 0.0, 1.0, 1.0],
            color: 0xFFFF_FFFF,
        }
    }

    pub fn with_uv(mut self, uv: [f32; 4]) -> Self {
        self.uv = uv;
        self
    }

    pub fn with_color(mut self, color: u32) -> Self {
        self.color = color;
        self
    }
}

/// Одна операция экранного UI. Порядок команд — порядок отрисовки
/// (художник: последняя команда поверх предыдущих).
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCommand {
    Text(TextDraw),
    Image(ImageDraw),
}

impl DrawCommand {
    pub fn text(font: usize, text: impl Into<String>, x: f32, y: f32) -> Self {
        Self::Text(TextDraw::new(font, text, x, y))
    }

    pub fn image(texture: impl Into<String>, x: f32, y: f32, w: f32, h: f32) -> Self {
        Self::Image(ImageDraw::new(texture, x, y, w, h))
    }
}

/// Источник, из которого берётся текстура батча.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BatchTexture {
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

/// Построить батчи вершин для команд.
///
/// `fonts` — шрифты, на которые ссылаются [`TextDraw::font`]; `textures` —
/// оригинальные текстуры для [`ImageDraw`]. Картинки с отсутствующим именем
/// пропускаются (с предупреждением в лог), текст — с пропуском отсутствующих
/// глифов.
pub fn build<T: TexturePresence + ?Sized>(
    commands: &[DrawCommand],
    fonts: &[FontAsset],
    textures: &T,
) -> Vec<UiBatch> {
    // Код символа → индекс глифа, по одному словарю на шрифт.
    let glyph_maps: Vec<HashMap<u32, usize>> = fonts
        .iter()
        .map(|font| {
            font.glyphs
                .iter()
                .enumerate()
                .map(|(index, glyph)| (glyph.character, index))
                .collect()
        })
        .collect();
    let line_heights: Vec<f32> = fonts.iter().map(line_height).collect();

    let mut batches: Vec<UiBatch> = Vec::new();
    for command in commands {
        match command {
            DrawCommand::Text(text) => {
                build_text(&mut batches, text, fonts, &glyph_maps, &line_heights)
            }
            DrawCommand::Image(image) => {
                if textures.has_texture(&image.texture) {
                    build_image(&mut batches, image);
                } else {
                    log::warn!("UI: нет оригинальной текстуры {:?}", image.texture);
                }
            }
        }
    }
    batches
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

fn build_image(batches: &mut Vec<UiBatch>, image: &ImageDraw) {
    if !(image.w > 0.0 && image.h > 0.0) {
        return;
    }
    let [u0, v0, u1, v1] = image.uv;
    let vertices = quad(
        image.x,
        image.y,
        image.x + image.w,
        image.y + image.h,
        u0,
        v0,
        u1,
        v1,
        image.color,
    );
    push_quad(
        batches,
        BatchTexture::Image(image.texture.clone()),
        vertices,
    );
}

fn build_text(
    batches: &mut Vec<UiBatch>,
    text: &TextDraw,
    fonts: &[FontAsset],
    glyph_maps: &[HashMap<u32, usize>],
    line_heights: &[f32],
) {
    let Some(font) = fonts.get(text.font) else {
        log::warn!("UI: нет шрифта с индексом {}", text.font);
        return;
    };
    let Some(glyph_map) = glyph_maps.get(text.font) else {
        return;
    };
    if !(text.scale.is_finite() && text.scale > 0.0) || text.text.is_empty() {
        return;
    }
    let scale = text.scale;
    let line_step = line_heights.get(text.font).copied().unwrap_or(0.0) * scale;
    let lines: Vec<&str> = text.text.split('\n').collect();
    let advances: Vec<f32> = lines
        .iter()
        .map(|line| line_advance(line, font, glyph_map, scale))
        .collect();
    let widest = advances.iter().copied().fold(0.0f32, f32::max);
    let box_width = text.width.unwrap_or(widest);

    for (line_index, line) in lines.iter().enumerate() {
        let line_total = advances[line_index];
        let mut pen_x = match text.align {
            Align::Left => text.x,
            Align::Center => text.x + (box_width - line_total) * 0.5,
            Align::Right => text.x + box_width - line_total,
        };
        let line_y = text.y + line_index as f32 * line_step;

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
                        let vertices = quad(x0, y0, x1, y1, u0, v0, u1, v1, text.color);
                        push_quad(
                            batches,
                            BatchTexture::FontPage {
                                font: text.font,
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

    fn font_with(glyphs: Vec<Glyph>) -> FontAsset {
        FontAsset {
            fnt: "common lineHeight=2 base=1 scaleW=4 scaleH=4 pages=1 packed=0 \n"
                .to_string(),
            pages: vec![(4, 4, vec![0u32; 16])],
            glyphs,
            page_file_names: vec!["Test10.png".to_string()],
            image_size: 4,
        }
    }

    struct FakeTextures(Vec<&'static str>);

    impl TexturePresence for FakeTextures {
        fn has_texture(&self, name: &str) -> bool {
            self.0.contains(&name)
        }
    }

    #[test]
    fn vertex_layout_matches_d3d_screen_format() {
        assert_eq!(FVF, 0x144);
        assert_eq!(std::mem::size_of::<UiVertex>(), 28);
        assert_eq!(std::mem::align_of::<UiVertex>(), 4);
    }

    #[test]
    fn text_builds_glyph_quads_with_atlas_uv_and_advance() {
        // 'A': 2×2 в левом верхнем углу страницы 4×4, продвижение 3.
        let font = font_with(vec![glyph('A', 0, 0, 2, 2, 3)]);
        let fonts = [font];
        let textures = FakeTextures(Vec::new());
        let commands = vec![DrawCommand::Text(
            TextDraw::new(0, "AA", 10.0, 20.0).with_color(0xFF00_FF00),
        )];

        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].texture, BatchTexture::FontPage { font: 0, page: 0 });
        assert_eq!(batches[0].vertices.len(), 12);

        let first = batches[0].vertices[0];
        assert_eq!((first.x, first.y), (10.0, 20.0));
        assert_eq!((first.u, first.v), (0.0, 0.0));
        assert_eq!(first.color, 0xFF00_FF00);
        assert_eq!(first.rhw, 1.0);

        // Квад: (10,20)-(12,22), UV (0,0)-(0.5,0.5).
        let right = batches[0].vertices[1];
        assert_eq!((right.x, right.y), (12.0, 20.0));
        assert_eq!((right.u, right.v), (0.5, 0.0));
        let bottom = batches[0].vertices[2];
        assert_eq!((bottom.x, bottom.y), (10.0, 22.0));
        assert_eq!((bottom.u, bottom.v), (0.0, 0.5));

        // Второй глиф начинается после продвижения 3.
        let second = batches[0].vertices[6];
        assert_eq!((second.x, second.y), (13.0, 20.0));
    }

    #[test]
    fn center_alignment_uses_box_width() {
        let font = font_with(vec![glyph('A', 0, 0, 2, 2, 3)]);
        let fonts = [font];
        let textures = FakeTextures(Vec::new());
        let commands = vec![DrawCommand::Text(
            TextDraw::new(0, "AA", 0.0, 0.0).with_align(Align::Center, 20.0),
        )];

        let batches = build(&commands, &fonts, &textures);
        // Ширина строки 6, блок 20 → отступ (20-6)/2 = 7.
        assert_eq!(batches[0].vertices[0].x, 7.0);

        // Right: 20 - 6 = 14.
        let commands = vec![DrawCommand::Text(
            TextDraw::new(0, "AA", 0.0, 0.0).with_align(Align::Right, 20.0),
        )];
        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches[0].vertices[0].x, 14.0);
    }

    #[test]
    fn scale_multiplies_quad_and_advance() {
        let font = font_with(vec![glyph('A', 0, 0, 2, 2, 3)]);
        let fonts = [font];
        let textures = FakeTextures(Vec::new());
        let commands = vec![DrawCommand::Text(
            TextDraw::new(0, "AA", 0.0, 0.0).with_scale(2.0),
        )];

        let batches = build(&commands, &fonts, &textures);
        let first = batches[0].vertices[0];
        let right = batches[0].vertices[1];
        let second = batches[0].vertices[6];
        assert_eq!((first.x, first.y), (0.0, 0.0));
        assert_eq!((right.x, right.y), (4.0, 0.0)); // 2 px * 2
        assert_eq!(second.x, 6.0); // продвижение 3 * 2
    }

    #[test]
    fn missing_glyph_advances_by_zero_and_empty_glyph_emits_nothing() {
        // Пробел без картинки, но с продвижением 4.
        let font = font_with(vec![
            glyph(' ', 0, 0, 0, 0, 4),
            glyph('A', 0, 0, 2, 2, 3),
        ]);
        let fonts = [font];
        let textures = FakeTextures(Vec::new());
        let commands = vec![DrawCommand::Text(TextDraw::new(0, " A", 10.0, 0.0))];

        let batches = build(&commands, &fonts, &textures);
        // Рисуется только 'A', сдвинутая на 4.
        assert_eq!(batches[0].vertices.len(), 6);
        assert_eq!(batches[0].vertices[0].x, 14.0);
    }

    #[test]
    fn image_quad_uses_requested_uv_tint_and_size() {
        let fonts: [FontAsset; 0] = [];
        let textures = FakeTextures(vec!["icon"]);
        let commands = vec![DrawCommand::Image(
            ImageDraw::new("icon", 5.0, 6.0, 10.0, 20.0)
                .with_uv([0.25, 0.5, 0.75, 1.0])
                .with_color(0x80FF_FF00),
        )];

        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].texture, BatchTexture::Image("icon".to_string()));
        let v = &batches[0].vertices;
        assert_eq!(v.len(), 6);

        assert_eq!((v[0].x, v[0].y), (5.0, 6.0));
        assert_eq!((v[0].u, v[0].v), (0.25, 0.5));
        assert_eq!((v[1].x, v[1].y), (15.0, 6.0));
        assert_eq!((v[1].u, v[1].v), (0.75, 0.5));
        assert_eq!((v[2].x, v[2].y), (5.0, 26.0));
        assert_eq!((v[2].u, v[2].v), (0.25, 1.0));
        let last = v[5];
        assert_eq!((last.x, last.y), (15.0, 26.0));
        assert_eq!((last.u, last.v), (0.75, 1.0));
        assert!(v.iter().all(|vertex| vertex.color == 0x80FF_FF00));
    }

    #[test]
    fn missing_texture_is_skipped() {
        let fonts: [FontAsset; 0] = [];
        let textures = FakeTextures(Vec::new());
        let commands = vec![DrawCommand::Image(ImageDraw::new("absent", 0.0, 0.0, 4.0, 4.0))];

        assert!(build(&commands, &fonts, &textures).is_empty());
    }

    #[test]
    fn consecutive_images_share_a_batch_but_commands_keep_order() {
        let fonts: [FontAsset; 0] = [];
        let textures = FakeTextures(vec!["a", "b"]);
        let commands = vec![
            DrawCommand::Image(ImageDraw::new("a", 0.0, 0.0, 1.0, 1.0)),
            DrawCommand::Image(ImageDraw::new("a", 1.0, 0.0, 1.0, 1.0)),
            DrawCommand::Image(ImageDraw::new("b", 2.0, 0.0, 1.0, 1.0)),
            DrawCommand::Image(ImageDraw::new("a", 3.0, 0.0, 1.0, 1.0)),
        ];

        let batches = build(&commands, &fonts, &textures);
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0].texture, BatchTexture::Image("a".to_string()));
        assert_eq!(batches[0].vertices.len(), 12);
        assert_eq!(batches[1].texture, BatchTexture::Image("b".to_string()));
        assert_eq!(batches[2].texture, BatchTexture::Image("a".to_string()));
    }

    #[test]
    fn multiline_advances_by_font_line_height() {
        let font = font_with(vec![glyph('A', 0, 0, 2, 2, 3)]);
        let fonts = [font];
        let textures = FakeTextures(Vec::new());
        let commands = vec![DrawCommand::Text(TextDraw::new(0, "A\nA", 0.0, 10.0))];

        let batches = build(&commands, &fonts, &textures);
        // Первая строка начинается в y=10, вторая — y=12 (lineHeight=2).
        assert_eq!(batches[0].vertices[0].y, 10.0);
        assert_eq!(batches[0].vertices[6].y, 12.0);
    }

    #[test]
    fn invalid_scale_and_zero_size_are_ignored() {
        let font = font_with(vec![glyph('A', 0, 0, 2, 2, 3)]);
        let fonts = [font];
        let textures = FakeTextures(vec!["icon"]);
        let commands = vec![
            DrawCommand::Text(TextDraw::new(0, "A", 0.0, 0.0).with_scale(0.0)),
            DrawCommand::Image(ImageDraw::new("icon", 0.0, 0.0, 0.0, 4.0)),
            DrawCommand::Text(TextDraw::new(9, "A", 0.0, 0.0)),
        ];

        assert!(build(&commands, &fonts, &textures).is_empty());
    }
}
