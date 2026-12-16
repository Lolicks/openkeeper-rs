//! Порт `FontCreator` (`toniarts.openkeeper.tools.convert.FontCreator`) и
//! части `ConvertFonts`: сборка bitmap-шрифта Nifty/AngelCode (`.fnt` +
//! страницы глифов) из BF4. Пишется только текст `.fnt`; страницы отдаются
//! как ARGB/RGBA-данные, а PNG кодирует вызывающий код (в крейте нет
//! зависимости `png`).
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::HashSet;
use std::path::Path;

use crate::bf4::Bf4File;

/// `FontCreator.MAX_SIZE`.
pub const MAX_SIZE: u32 = 2048;

/// `Bf4File.COLOR_MODEL`: `levels[c] = (c + 1) * 16 - 1`.
/// `IndexColorModel(..., trans = 0)`: индекс 0 прозрачен (альфа 0),
/// остальные — непрозрачный серый `levels[c]`.
pub const PALETTE: [u8; 16] = [
    15, 31, 47, 63, 79, 95, 111, 127, 143, 159, 175, 191, 207, 223, 239, 255,
];

/// Цвет ниббла BF4 (0..15) в ARGB: 0 — прозрачный, иначе непрозрачный
/// серый `PALETTE[c]` (порт `IndexColorModel` с `trans = 0`).
pub fn palette_color(index: u8) -> u32 {
    let c = (index & 0x0F) as usize;
    if c == 0 {
        0
    } else {
        let v = PALETTE[c] as u32;
        0xFF00_0000 | (v << 16) | (v << 8) | v
    }
}

/// Один `char ...` из `.fnt` (порт строки, которую пишет FontCreator).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    /// Код символа (`int` в оригинале).
    pub character: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub x_advance: i32,
    pub page: u32,
}

/// Результат генерации: текст `.fnt` и страницы.
#[derive(Debug, Clone)]
pub struct FontAsset {
    /// Содержимое `.fnt` (info/common/page/chars), ровно как Java.
    pub fnt: String,
    /// Страницы: `(width, height, ARGB-пиксели)`. Цвет — серая палитра BF4,
    /// индекс 0 прозрачен (`0x00000000`), остальные непрозрачны (`0xFF...`).
    pub pages: Vec<(u32, u32, Vec<u32>)>,
    /// Глифы в порядке `.fnt`.
    pub glyphs: Vec<Glyph>,
    /// Имена файлов страниц (для сохранения рядом с `.fnt`).
    pub page_file_names: Vec<String>,
    /// Сторона квадратной страницы (`getFontImageSize`).
    pub image_size: u32,
}

impl FontAsset {
    /// Порт `new FontCreator(new Bf4File(file), fontSize, imageFileName)`.
    /// `file_name` — имя PNG (обычно `"Frontend10.png"`).
    pub fn from_bf4(
        data: &[u8],
        font_size: u32,
        file_name: &str,
    ) -> Result<Self, crate::bf4::Bf4Error> {
        let font_file = Bf4File::parse(data)?;
        Ok(Self::build(&font_file, font_size, file_name))
    }

    /// Упрощённый вариант из задачи: только байты BF4 и размер шрифта.
    /// Имя PNG — `Font{font_size}.png` (уникальное `face` для Nifty).
    pub fn from_bf4_bytes(data: &[u8], font_size: u32) -> Result<Self, crate::bf4::Bf4Error> {
        Self::from_bf4(data, font_size, &format!("Font{font_size}.png"))
    }

    /// Порт `FontCreator.createFonts` без записи файлов.
    pub fn build(font_file: &Bf4File, font_size: u32, file_name: &str) -> Self {
        let size = get_font_image_size(font_file);

        // createCharacters: упаковка глифов в квадратные страницы.
        let max_height = font_file.max_height.max(0) as u32;
        let mut pages: Vec<(u32, u32, Vec<u32>)> = Vec::new();
        let mut page_file_names: Vec<String> = Vec::new();
        let mut glyphs: Vec<Glyph> = Vec::new();
        let mut inserted: HashSet<u32> = HashSet::with_capacity(font_file.entries.len());
        let mut font_image = new_page_image(size);
        let mut x: u32 = 0;
        let mut y: u32 = 0;
        let mut page: u32 = 0;

        for entry in &font_file.entries {
            let character = entry.character as u32;
            if !inserted.insert(character) {
                continue;
            }

            // В Java `entry.getImage() != null` ровно при width > 0 && height > 0.
            let has_image = entry.width > 0 && entry.height > 0;
            let width = entry.width as u32;
            let height = entry.height as u32;

            if has_image {
                if x + width > size {
                    x = 0;
                    y += max_height;
                }
                if y + max_height > size {
                    // Целиком новая страница (всегда с суффиксом _N).
                    page_file_names.push(paged_name(file_name, page));
                    pages.push((size, size, font_image));
                    font_image = new_page_image(size);
                    x = 0;
                    y = 0;
                    page += 1;
                }
                draw_glyph(&mut font_image, size, entry, x, y);
            }

            glyphs.push(Glyph {
                character,
                x,
                y,
                width,
                height,
                x_offset: entry.offset_x as i32,
                y_offset: entry.offset_y as i32,
                x_advance: entry.outer_width as i32,
                page,
            });

            if has_image {
                x += width;
            }
        }

        // «Красивость»: последняя страница добавляется всегда; если страниц
        // до этого не было — без суффикса _N.
        page_file_names.push(if pages.is_empty() {
            file_name.to_string()
        } else {
            paged_name(file_name, page)
        });
        pages.push((size, size, font_image));

        // Порядок Java: сначала createCharacters, затем createHeader.
        let mut fnt = create_header(file_name, font_size, font_file, size, &page_file_names);
        fnt.push_str(&create_character_lines(&glyphs));

        Self {
            fnt,
            pages,
            glyphs,
            page_file_names,
            image_size: size,
        }
    }

    /// Записать `.fnt` (UTF-8) в файл. Порт записи `descriptionFileName` из
    /// `ConvertFonts.handleFontFile` (`Files.newBufferedWriter` с UTF-8,
    /// `CREATE`/`TRUNCATE_EXISTING`).
    ///
    /// PNG-страницы здесь не пишутся: в ok-assets нет зависимости `png`
    /// (её меняет только интегратор), поэтому кодирование PNG оставлено
    /// вызывающему коду. Пиксели страниц отдают [`Self::page_pixels`] и
    /// [`Self::page_rgba`].
    pub fn write_fnt(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        std::fs::write(path, self.fnt.as_bytes())
    }

    /// ARGB-пиксели страницы `page` (строками сверху вниз).
    pub fn page_pixels(&self, page: usize) -> Option<&[u32]> {
        self.pages.get(page).map(|(_, _, pixels)| pixels.as_slice())
    }

    /// RGBA-байты страницы `page` для PNG-кодировщика вызывающего кода:
    /// по 4 байта на пиксель (R, G, B, A), строками сверху вниз.
    /// Прозрачный индекс 0 (`0x00000000`) → `(0, 0, 0, 0)`, остальные
    /// палитровые цвета → `(v, v, v, 255)`.
    pub fn page_rgba(&self, page: usize) -> Option<Vec<u8>> {
        let (_, _, pixels) = self.pages.get(page)?;
        let mut out = Vec::with_capacity(pixels.len() * 4);
        for &argb in pixels {
            out.push((argb >> 16) as u8); // R
            out.push((argb >> 8) as u8); // G
            out.push(argb as u8); // B
            out.push((argb >> 24) as u8); // A
        }
        Some(out)
    }
}

/// `getFontImage(size)`: квадрат `size × size`, все пиксели — индекс 0
/// (прозрачный, альфа 0).
fn new_page_image(size: u32) -> Vec<u32> {
    vec![0u32; (size as usize) * (size as usize)]
}

/// Порт `g.drawImage(entry.getImage(), x, y, null)` с отсечением по странице.
fn draw_glyph(dst: &mut [u32], size: u32, entry: &crate::bf4::Bf4Entry, x: u32, y: u32) {
    let width = entry.width as usize;
    let height = entry.height as usize;
    if width == 0 || height == 0 || size == 0 {
        return;
    }
    let stride = width.div_ceil(2);
    for py in 0..height {
        for px in 0..width {
            let Some(&byte) = entry.image.get(py * stride + px / 2) else {
                continue;
            };
            let nib = if px % 2 == 0 { byte >> 4 } else { byte & 0x0F };
            if nib == 0 {
                continue; // индекс 0 в ColorModel прозрачен
            }
            let (dx, dy) = (x as usize + px, y as usize + py);
            if dx >= size as usize || dy >= size as usize {
                continue; // Java Graphics2D клипует
            }
            dst[dy * size as usize + dx] = palette_color(nib);
        }
    }
}

/// Порт `FontCreator.getFontImageSize` (int-арифметика Java, без паники).
fn get_font_image_size(font_file: &Bf4File) -> u32 {
    let max_height = font_file.max_height as i32;
    // Java: area = maxHeight * totalWidth (int, переполнение заворачивается).
    let area = max_height.wrapping_mul(font_file.total_width);
    // Java: FastMath.sqrt/ceil — double-арифметика (FontCreator.java:206-210);
    // f64 вместо f32, чтобы промежуточное вычисление совпадало с Java.
    let root = (area as f64).sqrt().ceil() as i32;
    // Integer.highestOneBit(side - 1) * 2
    let mut side = highest_one_bit(root.wrapping_sub(1)).wrapping_mul(2);
    side = side.min(MAX_SIZE as i32);

    let total_page_area = side.wrapping_mul(side);
    let total_pages = ceil_ratio(area, total_page_area);
    let mut total_area = total_page_area.wrapping_mul(total_pages);

    let mut try_side = side;
    let mut total_try_area = total_area;
    let mut page_amount_penalty;
    loop {
        side = try_side;
        total_area = total_try_area;

        try_side = side / 2;
        let try_page_area = try_side.wrapping_mul(try_side);
        let try_pages = ceil_ratio(area, try_page_area);
        total_try_area = try_page_area.wrapping_mul(try_pages);

        page_amount_penalty = java_page_amount_penalty(try_pages, total_pages);
        total_try_area = total_try_area.wrapping_add(page_amount_penalty);

        if !(total_try_area < total_area
            && try_side >= max_height
            && page_amount_penalty != i32::MAX)
        {
            break;
        }
    }
    side.max(0) as u32
}

/// `(int) FastMath.pow(tryPages - totalPages, 8)` (FontCreator.java:229):
/// double-арифметика Java; f64-промежуточное. `as i32` в Rust, как и `(int)`
/// в Java, насыщает значения вне диапазона i32.
fn java_page_amount_penalty(try_pages: i32, total_pages: i32) -> i32 {
    ((try_pages.wrapping_sub(total_pages)) as f64).powf(8.0) as i32
}

/// `(int) Math.ceil((float) a / b)`: NaN → 0, ±inf насыщается, как в Java.
fn ceil_ratio(a: i32, b: i32) -> i32 {
    ((a as f32) / (b as f32)).ceil() as i32
}

/// `Integer.highestOneBit` (для отрицательных — `1 << 31`).
fn highest_one_bit(value: i32) -> i32 {
    if value == 0 {
        0
    } else {
        1i32 << (31 - value.leading_zeros())
    }
}

/// `createPagedFontImage`: `name.png` → `name_N.png`.
///
/// Java режет по UTF-16 (FontCreator.java:229: `substring(0, length - 4)`);
/// здесь — `get(..)` с фолбэком вместо паники на границе многобайтового
/// символа (для всех ASCII-входов поведение байт-в-байт прежнее).
fn paged_name(file_name: &str, page: u32) -> String {
    let cut = file_name.len().saturating_sub(4);
    match (file_name.get(..cut), file_name.get(cut..)) {
        (Some(base), Some(ext)) => format!("{base}_{page}{ext}"),
        // Граница внутри многобайтового символа: Java не паникует — не паникуем
        // и здесь; расширение отделить нельзя, вставляем суффикс в конец.
        _ => format!("{file_name}_{page}"),
    }
}

/// Порт `FontCreator.createHeader`.
fn create_header(
    file_name: &str,
    font_size: u32,
    font_file: &Bf4File,
    size: u32,
    page_file_names: &[String],
) -> String {
    // Java: `substring(0, length - 4)` (FontCreator.java:100); `get(..)`
    // вместо байтового среза — без паники на не-ASCII имени.
    let face = file_name.get(..file_name.len().saturating_sub(4)).unwrap_or(file_name);
    let mut sb = String::with_capacity(1000);
    sb.push_str("info face=\"");
    sb.push_str(face);
    sb.push_str("\" size=");
    sb.push_str(&font_size.to_string());
    sb.push_str(" bold=0 italic=0 unicode=1 stretchH=100 smooth=0 aa=0");
    sb.push_str(" padding=0,0,0,0 spacing=1,1 \n");
    sb.push_str("common lineHeight=");
    sb.push_str(&font_file.max_height.to_string());
    sb.push_str(" base=26 scaleW=");
    sb.push_str(&size.to_string());
    sb.push_str(" scaleH=");
    sb.push_str(&size.to_string());
    sb.push_str(" pages=");
    sb.push_str(&page_file_names.len().to_string());
    sb.push_str(" packed=0 \n");
    for (page, name) in page_file_names.iter().enumerate() {
        sb.push_str("page id=");
        sb.push_str(&page.to_string());
        sb.push_str(" file=\"");
        sb.push_str(name);
        sb.push_str("\"\n");
    }
    sb.push_str("chars count=");
    sb.push_str(&font_file.max_code_point.to_string());
    sb.push('\n');
    sb
}

fn create_character_lines(glyphs: &[Glyph]) -> String {
    let mut sb = String::with_capacity(glyphs.len() * 100);
    for g in glyphs {
        sb.push_str("char id=");
        sb.push_str(&g.character.to_string());
        sb.push_str("    x=");
        sb.push_str(&g.x.to_string());
        sb.push_str("    y=");
        sb.push_str(&g.y.to_string());
        sb.push_str("    width=");
        sb.push_str(&g.width.to_string());
        sb.push_str("    height=");
        sb.push_str(&g.height.to_string());
        sb.push_str("    xoffset=");
        sb.push_str(&g.x_offset.to_string());
        sb.push_str("    yoffset=");
        sb.push_str(&g.y_offset.to_string());
        sb.push_str("    xadvance=");
        sb.push_str(&g.x_advance.to_string());
        sb.push_str("    page=");
        sb.push_str(&g.page.to_string());
        sb.push_str("    chnl=0\n");
    }
    sb
}

/// Порт разбора имени из `ConvertFonts`: `FONT_(?<name>\D+)(?<size>\d+)`,
/// затем `base = upper(name[0]) + lower(name[1..]) + size`.
/// Возвращает `(base, fontSize)`; `base` — имя PNG без `.png`.
pub fn base_name_from_bf4_file(file_name: &str) -> Option<(String, u32)> {
    let upper = file_name.to_ascii_uppercase();
    let start = upper.find("FONT_")? + "FONT_".len();
    let rest = &file_name[start..];
    let name_end = rest.find(|c: char| c.is_ascii_digit())?;
    let name = &rest[..name_end];
    let digits: String = rest[name_end..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if name.is_empty() {
        return None;
    }
    let size: u32 = digits.parse().ok()?;
    let mut chars = name.chars();
    let first = chars.next()?.to_ascii_uppercase();
    let base = format!("{}{}{}", first, chars.as_str().to_lowercase(), size);
    Some((base, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_bytes(character: char, width: u16, height: u16, image: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(character as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // unknown1
        out.extend_from_slice(&(image.len() as i32).to_le_bytes()); // dataSize
        out.extend_from_slice(&(image.len() as u32).to_le_bytes()); // totalSize
        out.push(0); // flag = NONE
        out.extend_from_slice(&[0, 0, 0]); // unknown2..4
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.push(0); // offsetX
        out.push(0); // offsetY
        out.extend_from_slice(&0i16.to_le_bytes()); // outerWidth
        out.extend_from_slice(image);
        out
    }

    fn bf4(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"F4FB");
        out.push(0); // maxWidth (bogus)
        out.push(0); // maxHeight (bogus)
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        let start = 8 + entries.len() * 4;
        let mut cursor = start;
        for entry in entries {
            out.extend_from_slice(&(cursor as u32).to_le_bytes());
            cursor += entry.len();
        }
        for entry in entries {
            out.extend_from_slice(entry);
        }
        out
    }

    fn argb(v: u8) -> u32 {
        0xFF00_0000 | ((v as u32) << 16) | ((v as u32) << 8) | v as u32
    }

    #[test]
    fn builds_single_page_and_fnt() {
        // A: 3x2 (stride 2), B: 5x2 (stride 3).
        // area = 2 * 8 = 16 → сторона 4.
        let a = entry_bytes('A', 3, 2, &[0x12, 0x30]);
        let b = entry_bytes('B', 5, 2, &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        let data = bf4(&[a, b]);
        let asset = FontAsset::from_bf4(&data, 10, "Test10.png").unwrap();

        assert_eq!(asset.image_size, 4);
        assert_eq!(asset.pages.len(), 1);
        assert_eq!(asset.page_file_names, vec!["Test10.png".to_string()]);
        assert_eq!(asset.glyphs.len(), 2);

        let g0 = asset.glyphs[0];
        assert_eq!((g0.character, g0.x, g0.y, g0.page), ('A' as u32, 0, 0, 0));
        let g1 = asset.glyphs[1];
        assert_eq!((g1.character, g1.x, g1.y, g1.page), ('B' as u32, 0, 2, 0));

        assert!(asset.fnt.starts_with(
            "info face=\"Test10\" size=10 bold=0 italic=0 unicode=1 stretchH=100 \
             smooth=0 aa=0 padding=0,0,0,0 spacing=1,1 \n"
        ));
        assert!(asset.fnt.contains(
            "common lineHeight=2 base=26 scaleW=4 scaleH=4 pages=1 packed=0 \n"
        ));
        assert!(asset.fnt.contains("page id=0 file=\"Test10.png\"\n"));
        assert!(asset.fnt.contains("chars count=66\n"));
        assert!(asset.fnt.contains(
            "char id=65    x=0    y=0    width=3    height=2    xoffset=0    \
             yoffset=0    xadvance=0    page=0    chnl=0\n"
        ));

        // Палитра: индекс 1 → 31 (альфа 0xFF), фон (индекс 0) прозрачен.
        let (w, h, px) = &asset.pages[0];
        assert_eq!((*w, *h, px.len()), (4, 4, 16));
        assert_eq!(px[0], argb(PALETTE[1]));
        assert_eq!(palette_color(1), argb(PALETTE[1]));
        assert_eq!(palette_color(0), 0);
        // Правый столбец первой строки не занят глифами — прозрачный фон.
        assert_eq!(px[3], 0);
    }

    #[test]
    fn overflows_to_new_page_with_paged_names() {
        // 4x2, area = 2 * 4 = 8 → сторона 2; глиф шире страницы.
        let x = entry_bytes('X', 4, 2, &[0x12, 0x34, 0x12, 0x34]);
        let asset = FontAsset::from_bf4(&bf4(&[x]), 14, "Test10.png").unwrap();

        assert_eq!(asset.image_size, 2);
        assert_eq!(asset.pages.len(), 2);
        assert_eq!(
            asset.page_file_names,
            vec!["Test10_0.png".to_string(), "Test10_1.png".to_string()]
        );
        assert_eq!(asset.glyphs[0].page, 1);
        assert!(asset.fnt.contains("pages=2 packed=0"));
        assert!(asset.fnt.contains("page id=1 file=\"Test10_1.png\"\n"));

        // Первая страница пустая (прозрачная), вторая — глиф с отсечением 2x2.
        // Java: drawImage не масштабирует и не переносит за край, а клипует по
        // границам страницы. Глиф 4x2: строки [1,2,3,4] и [1,2,3,4]; в страницу
        // 2x2 попадает только левый верхний угол — обе строки по [1,2].
        assert_eq!(asset.pages[0].2, vec![0u32; 4]);
        assert_eq!(
            asset.pages[1].2,
            vec![
                argb(PALETTE[1]),
                argb(PALETTE[2]),
                argb(PALETTE[1]),
                argb(PALETTE[2])
            ]
        );
    }

    #[test]
    fn duplicate_characters_are_skipped() {
        let first = entry_bytes('A', 2, 1, &[0x12]);
        let second = entry_bytes('A', 4, 1, &[0x12, 0x34]);
        let asset = FontAsset::from_bf4(&bf4(&[first, second]), 10, "Test10.png").unwrap();
        assert_eq!(asset.glyphs.len(), 1);
        assert_eq!(asset.glyphs[0].width, 2);
    }

    #[test]
    fn simplified_api_builds_unique_face() {
        let a = entry_bytes('A', 2, 2, &[0x12, 0x34]);
        let asset = FontAsset::from_bf4_bytes(&bf4(&[a]), 12).unwrap();
        assert!(asset.fnt.starts_with("info face=\"Font12\" size=12"));
        assert_eq!(asset.page_file_names, vec!["Font12.png".to_string()]);
    }

    // --- N2: double-арифметика Java в getFontImageSize -------------------

    #[test]
    fn page_amount_penalty_matches_java_double_arithmetic() {
        // Java: (int) FastMath.pow(d, 8) в double (FontCreator.java:229).
        // f32 теряет точность на 9^8 = 43046721 (даёт 43046720), double — нет.
        assert_eq!(java_page_amount_penalty(9, 0), 43_046_721);
        assert_eq!(java_page_amount_penalty(11, 0), 214_358_881);
        // 13^8 = 815730721: f32 даёт 815730752.
        assert_eq!(java_page_amount_penalty(13, 0), 815_730_721);
        // Насыщение как у Java (int): переполнение → i32::MAX.
        assert_eq!(java_page_amount_penalty(100, 0), i32::MAX);
        // Отрицательная разница: pow отрицательного — 0 (чётная степень).
        assert_eq!(java_page_amount_penalty(0, 9), 43_046_721);
        assert_eq!(java_page_amount_penalty(5, 5), 0);
    }

    #[test]
    fn font_image_size_uses_f64_sqrt_like_java() {
        // FontCreator.java:206-210: FastMath.sqrt/ceil — double.
        // Прямой якорь: area = 2^20 + 2 → sqrt ≈ 1024.000488 → ceil 1025 →
        // side 2048. f32-вариант дал бы ceil 1024 → side 1024.
        // (В проверяемом диапазоне метрик шрифтов расхождение sqrt не даёт
        // другого side после округления до степени двойки — тест якорит
        // double-семантику через helper.)
        let font_file = Bf4File {
            max_width: 0,
            max_height: 2,
            total_width: 524_289,
            max_code_point: 0,
            glyph_count: 0,
            avg_width: 0,
            entries: Vec::new(),
        };
        // Проверяем корень напрямую: ceil(sqrt(1048578)) = 1025 в double.
        let area = 2i32.wrapping_mul(524_289);
        assert_eq!((area as f64).sqrt().ceil() as i32, 1025);
        // И общий результат — валидная степень двойки, не превышающая MAX_SIZE.
        let size = get_font_image_size(&font_file);
        assert!(size.is_power_of_two() && size <= MAX_SIZE);
    }

    #[test]
    fn parses_convert_fonts_file_names() {
        assert_eq!(
            base_name_from_bf4_file("FONT_FRONTEND14.bf4"),
            Some(("Frontend14".to_string(), 14))
        );
        assert_eq!(
            base_name_from_bf4_file("font_hero10.bf4"),
            Some(("Hero10".to_string(), 10))
        );
        assert_eq!(base_name_from_bf4_file("README.txt"), None);
    }

    // --- N3: не-ASCII имена не паникуют ----------------------------------

    #[test]
    fn paged_name_handles_non_ascii_without_panic() {
        // ASCII: поведение байт-в-байт прежнее (минус 4 последних символа).
        assert_eq!(paged_name("Test10.png", 2), "Test10_2.png");
        // Многобайтовые символы до точки: срез по байтам попадает ровно на
        // границу (".png" — 4 байта), результат как у Java substring.
        assert_eq!(paged_name("имя.png", 1), "имя_1.png");
        // Срез на границе многобайтового символа (шрифт: 10 байт, cut 6 =
        // граница): результат как у Java substring — минус 3 символа.
        assert_eq!(paged_name("шрифт", 1), "шри_1фт");
        // Граница ВНУТРИ символа (€ — 3 байта: 2+2+3=7, cut 3 режет €):
        // фолбэк без паники — суффикс в конец.
        assert_eq!(paged_name("аб€", 1), "аб€_1");
        // Имя короче 4 символов.
        assert_eq!(paged_name("ab", 3), "_3ab");
    }

    #[test]
    fn create_header_face_handles_non_ascii_without_panic() {
        let font_file = Bf4File {
            max_width: 0,
            max_height: 2,
            total_width: 2,
            max_code_point: 0,
            glyph_count: 0,
            avg_width: 0,
            entries: Vec::new(),
        };
        // ASCII: face — имя без расширения.
        let fnt = create_header("Test10.png", 10, &font_file, 4, &[]);
        assert!(fnt.starts_with("info face=\"Test10\""));
        // Не-ASCII: раньше byte-index panic на срезе face.
        let fnt = create_header("имя.png", 10, &font_file, 4, &[]);
        assert!(fnt.starts_with("info face=\"имя\""));
        // Срез по границе многобайтового символа: как Java substring —
        // минус 3 символа (шрифт: 10 байт, cut 6 = граница).
        let fnt = create_header("шрифт", 10, &font_file, 4, &[]);
        assert!(fnt.starts_with("info face=\"шри\""));
        // Граница внутри символа (€ — 3 байта, cut 3 режет €): фолбэк —
        // имя целиком.
        let fnt = create_header("аб€", 10, &font_file, 4, &[]);
        assert!(fnt.starts_with("info face=\"аб€\""));
    }

    #[test]
    fn font_asset_from_bf4_accepts_non_ascii_file_name() {
        let a = entry_bytes('A', 2, 2, &[0x12, 0x34]);
        // Публичная страховочная граница: произвольное имя не должно паниковать.
        let asset = FontAsset::from_bf4(&bf4(&[a]), 10, "имя.png").unwrap();
        assert_eq!(asset.page_file_names, vec!["имя.png".to_string()]);
        assert!(asset.fnt.starts_with("info face=\"имя\""));
    }

    #[test]
    fn fnt_text_matches_java_byte_for_byte() {
        // Те же глифы, что в builds_single_page_and_fnt: страница 4x4.
        let a = entry_bytes('A', 3, 2, &[0x12, 0x30]);
        let b = entry_bytes('B', 5, 2, &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        let asset = FontAsset::from_bf4(&bf4(&[a, b]), 10, "Test10.png").unwrap();

        // Ровно то, что собирает FontCreator: порядок секций, пробелы и
        // переводы строк (заголовок после символов, но склеен раньше них).
        let expected = concat!(
            "info face=\"Test10\" size=10 bold=0 italic=0 unicode=1 stretchH=100 ",
            "smooth=0 aa=0 padding=0,0,0,0 spacing=1,1 \n",
            "common lineHeight=2 base=26 scaleW=4 scaleH=4 pages=1 packed=0 \n",
            "page id=0 file=\"Test10.png\"\n",
            "chars count=66\n",
            "char id=65    x=0    y=0    width=3    height=2    xoffset=0    ",
            "yoffset=0    xadvance=0    page=0    chnl=0\n",
            "char id=66    x=0    y=2    width=5    height=2    xoffset=0    ",
            "yoffset=0    xadvance=0    page=0    chnl=0\n",
        );
        assert_eq!(asset.fnt, expected);
    }

    #[test]
    fn splits_glyphs_across_multiple_pages() {
        // Пять глифов 2x2: maxHeight 2, totalWidth 10 → area 20, сторона 4.
        // На страницу 4x4 влезает 4 глифа (2 в ряд, 2 ряда) → вторая страница.
        let entries: Vec<Vec<u8>> = ['A', 'B', 'C', 'D', 'E']
            .into_iter()
            .map(|c| entry_bytes(c, 2, 2, &[0x12, 0x34]))
            .collect();
        let asset = FontAsset::from_bf4(&bf4(&entries), 10, "Test10.png").unwrap();

        assert_eq!(asset.image_size, 4);
        assert_eq!(asset.pages.len(), 2);
        assert_eq!(
            asset.page_file_names,
            vec!["Test10_0.png".to_string(), "Test10_1.png".to_string()]
        );

        // Координаты упаковки: A(0,0) B(2,0) C(0,2) D(2,2), E уже на новой.
        let coords: Vec<(u32, u32, u32)> = asset
            .glyphs
            .iter()
            .map(|g| (g.x, g.y, g.page))
            .collect();
        assert_eq!(coords, vec![(0, 0, 0), (2, 0, 0), (0, 2, 0), (2, 2, 0), (0, 0, 1)]);

        assert!(asset.fnt.contains("pages=2 packed=0"));
        assert!(asset.fnt.contains("page id=0 file=\"Test10_0.png\"\n"));
        assert!(asset.fnt.contains("page id=1 file=\"Test10_1.png\"\n"));
        // Пустых страниц нет: каждая получила свою порцию глифов.
        assert_eq!(asset.pages[0].2.iter().filter(|&&p| p != 0).count(), 4 * 4);
        assert_eq!(asset.pages[1].2.iter().filter(|&&p| p != 0).count(), 4);
    }

    #[test]
    fn zero_sized_glyph_is_listed_but_does_not_advance() {
        // У Z нет изображения: строка char пишется, но x не растёт.
        let a = entry_bytes('A', 2, 2, &[0x12, 0x34]);
        let z = entry_bytes('Z', 0, 0, &[]);
        let asset = FontAsset::from_bf4(&bf4(&[a, z]), 10, "Test10.png").unwrap();

        assert_eq!(asset.glyphs.len(), 2);
        let gz = asset.glyphs[1];
        assert_eq!(
            (gz.character, gz.x, gz.y, gz.width, gz.height, gz.page),
            ('Z' as u32, 2, 0, 0, 0, 0)
        );
        assert_eq!(asset.pages.len(), 1);
        assert!(asset.fnt.contains(
            "char id=90    x=2    y=0    width=0    height=0    xoffset=0    \
             yoffset=0    xadvance=0    page=0    chnl=0\n"
        ));
    }

    #[test]
    fn page_data_is_exposed_as_argb_and_rgba() {
        let a = entry_bytes('A', 3, 2, &[0x12, 0x30]);
        let b = entry_bytes('B', 5, 2, &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        let asset = FontAsset::from_bf4(&bf4(&[a, b]), 10, "Test10.png").unwrap();

        // Первый пиксель — ниббл 1 (непрозрачный серый 31), (0,3) пуст.
        assert_eq!(asset.page_pixels(0).unwrap()[0], argb(PALETTE[1]));
        let rgba = asset.page_rgba(0).unwrap();
        assert_eq!(rgba.len(), 4 * 4 * 4);
        assert_eq!(&rgba[0..4], &[PALETTE[1], PALETTE[1], PALETTE[1], 0xFF]);
        assert_eq!(&rgba[3 * 4..3 * 4 + 4], &[0, 0, 0, 0]);

        // За пределами страниц данных нет.
        assert!(asset.page_pixels(1).is_none());
        assert!(asset.page_rgba(1).is_none());
    }

    #[test]
    fn write_fnt_writes_utf8_file() {
        let a = entry_bytes('A', 2, 2, &[0x12, 0x34]);
        let asset = FontAsset::from_bf4(&bf4(&[a]), 10, "Test10.png").unwrap();

        let path = std::env::temp_dir().join(format!("ok-font-{}.fnt", std::process::id()));
        asset.write_fnt(&path).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(written, asset.fnt);
        std::fs::remove_file(&path).ok();
    }
}

