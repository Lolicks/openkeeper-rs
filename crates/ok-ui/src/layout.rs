//! Раскладка интерфейса: прямоугольники узлов и список команд отрисовки.
//!
//! Повторяет базовую геометрию Nifty: px/%, `height="*"` (остаток),
//! align/valign, childLayout horizontal/vertical/center, padding/margin.

use crate::model::{DrawCommand, DrawKind, HAlign, Screen, UiNode, VAlign};

/// Ширина виртуального экрана по умолчанию (для `hit` без layout).
pub(crate) const DEFAULT_W: f32 = 1024.0;
/// Высота виртуального экрана по умолчанию.
pub(crate) const DEFAULT_H: f32 = 768.0;

type Rect = [f32; 4];
type Hit = ([f32; 4], String);

pub(crate) fn layout_screen(screen: &Screen, w: f32, h: f32) -> (Vec<DrawCommand>, Vec<Hit>) {
    let mut commands = Vec::new();
    let mut hits = Vec::new();
    let w = w.max(0.0);
    let h = h.max(0.0);
    let rect = root_rect(&screen.root, w, h);
    layout_node(&screen.root, rect, screen, &mut commands, &mut hits);
    for command in &mut commands {
        command.rect = clamp_rect(command.rect, w, h);
    }
    for hit in &mut hits {
        hit.0 = clamp_rect(hit.0, w, h);
    }
    (commands, hits)
}

/// Обрезает прямоугольник по границам экрана, сохраняя его начало.
fn clamp_rect(rect: Rect, w: f32, h: f32) -> Rect {
    let x = rect[0].max(0.0).min(w);
    let y = rect[1].max(0.0).min(h);
    let rw = rect[2].max(0.0).min((w - x).max(0.0));
    let rh = rect[3].max(0.0).min((h - y).max(0.0));
    [x, y, rw, rh]
}

/// Прямоугольник корня: экран целиком, либо размер/выравнивание самого узла.
fn root_rect(node: &UiNode, w: f32, h: f32) -> Rect {
    let m = sides(node, "margin");
    let avail_w = (w - m[0] - m[2]).max(0.0);
    let avail_h = (h - m[1] - m[3]).max(0.0);
    let rw = dim(node, "width", w).unwrap_or(avail_w).max(0.0);
    let rh = dim(node, "height", h).unwrap_or(avail_h).max(0.0);
    let x = m[0] + align_offset(avail_w - rw, halign_of(node));
    let y = m[1] + align_offset_v(avail_h - rh, valign_of(node));
    [x, y, rw, rh]
}

fn layout_node(
    node: &UiNode,
    rect: Rect,
    screen: &Screen,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
) {
    if let Some(action) = action_of(node) {
        hits.push((rect, action));
    }
    draw(node, rect, screen, commands);
    let inner = content_rect(node, rect);
    layout_children(node, inner, screen, commands, hits);
}

fn action_of(node: &UiNode) -> Option<String> {
    if let Some((_, action)) = &node.interact {
        if !action.is_empty() {
            return Some(action.clone());
        }
        return node.id.clone();
    }
    node.attrs.get("click").cloned()
}

fn draw(node: &UiNode, rect: Rect, screen: &Screen, out: &mut Vec<DrawCommand>) {
    if let Some(color) = node
        .attrs
        .get("backgroundColor")
        .and_then(|s| parse_color(s))
    {
        out.push(DrawCommand {
            rect,
            kind: DrawKind::Solid { color },
        });
    }
    match node.tag.as_str() {
        "image" => {
            if let Some(filename) = node.attrs.get("filename") {
                let color = node
                    .attrs
                    .get("color")
                    .and_then(|s| parse_color(s))
                    .unwrap_or(0xFFFF_FFFF);
                out.push(DrawCommand {
                    rect,
                    kind: DrawKind::Image {
                        texture: filename.clone(),
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color,
                    },
                });
            }
        }
        "text" | "label" => draw_text(node, rect, screen, out),
        "control" if node.attrs.get("name").map(|s| s.as_str()) == Some("label") => {
            draw_text(node, rect, screen, out)
        }
        _ => {}
    }
}

fn draw_text(node: &UiNode, rect: Rect, screen: &Screen, out: &mut Vec<DrawCommand>) {
    let font = font_of(node);
    let size = size_of(&font, node);
    let color = node
        .attrs
        .get("color")
        .and_then(|s| parse_color(s))
        .unwrap_or(0xFFFF_FFFF);
    out.push(DrawCommand {
        rect,
        kind: DrawKind::Text {
            text: resolve_text(screen, node),
            font,
            size,
            color,
            halign: halign_of(node),
            valign: valign_of(node),
        },
    });
}

fn resolve_text(screen: &Screen, node: &UiNode) -> String {
    let raw = node.text.as_deref().unwrap_or("");
    let mut out = String::new();
    let mut rest = raw;
    let mut matched = false;
    while let Some(open) = rest.find('{') {
        let (head, tail) = rest.split_at(open);
        let dollar = head.ends_with('$');
        if dollar {
            out.push_str(&head[..head.len() - 1]);
        } else {
            out.push_str(head);
        }
        let Some(close) = tail.find('}') else {
            if dollar {
                out.push('$');
            }
            out.push_str(tail);
            rest = "";
            break;
        };
        let key = tail[1..close].trim();
        match screen.texts.get(key) {
            Some(value) => {
                out.push_str(value);
                matched = true;
            }
            None => {
                if dollar {
                    out.push('$');
                }
                out.push_str(&tail[..=close]);
            }
        }
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    if !matched {
        if let Some(id) = &node.id {
            if let Some(value) = screen.texts.get(id) {
                return value.clone();
            }
        }
    }
    out
}

fn font_of(node: &UiNode) -> String {
    node.attrs
        .get("font")
        .cloned()
        .or_else(|| {
            node.attrs
                .get("style")
                .filter(|s| s.to_ascii_lowercase().contains("frontend"))
                .cloned()
        })
        .unwrap_or_else(|| "Frontend14".to_owned())
}

fn size_of(font: &str, node: &UiNode) -> u32 {
    if let Some(size) = node.attrs.get("size").and_then(|s| s.trim().parse().ok()) {
        return size;
    }
    let lower = font.to_ascii_lowercase();
    if let Some(pos) = lower.find("frontend") {
        let digits: String = font[pos + 8..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse() {
            return n;
        }
    }
    14
}

fn halign_of(node: &UiNode) -> HAlign {
    match node
        .attrs
        .get("textHAlign")
        .or_else(|| node.attrs.get("align"))
        .map(|s| s.as_str())
    {
        Some("center") => HAlign::Center,
        Some("right") => HAlign::Right,
        _ => HAlign::Left,
    }
}

fn valign_of(node: &UiNode) -> VAlign {
    match node
        .attrs
        .get("textVAlign")
        .or_else(|| node.attrs.get("valign"))
        .map(|s| s.as_str())
    {
        Some("center") => VAlign::Center,
        Some("bottom") => VAlign::Bottom,
        _ => VAlign::Top,
    }
}

fn content_rect(node: &UiNode, rect: Rect) -> Rect {
    let p = sides(node, "padding");
    [
        rect[0] + p[0],
        rect[1] + p[1],
        (rect[2] - p[0] - p[2]).max(0.0),
        (rect[3] - p[1] - p[3]).max(0.0),
    ]
}

fn layout_children(
    parent: &UiNode,
    inner: Rect,
    screen: &Screen,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
) {
    if parent.children.is_empty() {
        return;
    }
    match parent.attrs.get("childLayout").map(|s| s.as_str()) {
        Some("horizontal") => axis(parent, inner, false, screen, commands, hits),
        Some("center") => centered(parent, inner, screen, commands, hits),
        _ => axis(parent, inner, true, screen, commands, hits),
    }
}

fn axis(
    parent: &UiNode,
    inner: Rect,
    vertical: bool,
    screen: &Screen,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
) {
    let main_base = if vertical { inner[3] } else { inner[2] };
    let mut fixed = 0.0;
    let mut stars = 0usize;
    for child in &parent.children {
        let m = sides(child, "margin");
        match main_size(child, vertical, main_base) {
            Some(size) => {
                fixed += size + if vertical { m[1] + m[3] } else { m[0] + m[2] }
            }
            None => stars += 1,
        }
    }
    let per = if stars > 0 {
        ((main_base - fixed) / stars as f32).max(0.0)
    } else {
        0.0
    };
    let mut cursor = if vertical { inner[1] } else { inner[0] };
    for child in &parent.children {
        let m = sides(child, "margin");
        let size = main_size(child, vertical, main_base).unwrap_or(per);
        let rect = if vertical {
            let cross = (inner[2] - m[0] - m[2]).max(0.0);
            let w = dim(child, "width", inner[2]).unwrap_or(cross).max(0.0);
            let x = inner[0] + m[0] + align_offset(cross - w, halign_of(child));
            let r = [x, cursor + m[1], w, size];
            cursor += m[1] + size + m[3];
            r
        } else {
            let cross = (inner[3] - m[1] - m[3]).max(0.0);
            let h = dim(child, "height", inner[3]).unwrap_or(cross).max(0.0);
            let y = inner[1] + m[1] + align_offset_v(cross - h, valign_of(child));
            let r = [cursor + m[0], y, size, h];
            cursor += m[0] + size + m[2];
            r
        };
        layout_node(child, rect, screen, commands, hits);
    }
}

fn centered(
    parent: &UiNode,
    inner: Rect,
    screen: &Screen,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
) {
    for child in &parent.children {
        let m = sides(child, "margin");
        let cross_w = (inner[2] - m[0] - m[2]).max(0.0);
        let cross_h = (inner[3] - m[1] - m[3]).max(0.0);
        let w = dim(child, "width", inner[2]).unwrap_or(cross_w).max(0.0);
        let h = match child.attrs.get("height").map(|s| s.as_str()) {
            Some("*") => cross_h,
            Some(_) => dim(child, "height", inner[3]).unwrap_or(cross_h),
            None if child.tag == "layer" => cross_h,
            None => auto_size(child, cross_h),
        };
        let x = inner[0] + m[0] + align_offset(cross_w - w, halign_of(child));
        let y = inner[1] + m[1] + align_offset_v(cross_h - h, valign_of(child));
        layout_node(child, [x, y, w, h], screen, commands, hits);
    }
}

fn main_size(child: &UiNode, vertical: bool, base: f32) -> Option<f32> {
    let key = if vertical { "height" } else { "width" };
    if let Some(value) = child.attrs.get(key) {
        if value.trim() == "*" {
            return None;
        }
        return Some(parse_dim(value, base).unwrap_or(0.0));
    }
    if vertical {
        // Слой всегда растягивается на всю доступную высоту, панель без
        // явной высоты — по содержимому.
        if child.tag == "layer" {
            return None;
        }
        return Some(auto_size(child, base));
    }
    None
}

/// Высота узла, если она не задана явно: текст — по шрифту, панель — по содержимому.
fn auto_size(node: &UiNode, base: f32) -> f32 {
    if is_text_like(node) {
        return auto_height(node);
    }
    match node.tag.as_str() {
        "panel" | "layer" | "popup" => content_height(node, base),
        _ => 0.0,
    }
}

/// Высота содержимого панели с учётом padding, margin и вложенных детей.
fn content_height(node: &UiNode, base: f32) -> f32 {
    let padding = sides(node, "padding");
    let mut total = padding[1] + padding[3];
    for child in &node.children {
        let margin = sides(child, "margin");
        total += margin[1] + margin[3] + main_size(child, true, base).unwrap_or(0.0);
    }
    total
}

fn auto_height(node: &UiNode) -> f32 {
    size_of(&font_of(node), node) as f32
}

fn is_text(node: &UiNode) -> bool {
    matches!(node.tag.as_str(), "text" | "label")
}

fn is_text_like(node: &UiNode) -> bool {
    is_text(node)
        || (node.tag == "control" && node.attrs.get("name").map(|s| s.as_str()) == Some("label"))
}

fn dim(node: &UiNode, key: &str, base: f32) -> Option<f32> {
    node.attrs.get(key).and_then(|v| parse_dim(v, base))
}

fn parse_dim(value: &str, base: f32) -> Option<f32> {
    let t = value.trim();
    if t == "*" {
        return None;
    }
    if let Some(pct) = t.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().map(|n| base * n / 100.0);
    }
    parse_px(t)
}

fn parse_px(value: &str) -> Option<f32> {
    let t = value.trim().trim_end_matches('%');
    let t = t.strip_suffix("px").unwrap_or(t);
    t.trim().parse::<f32>().ok()
}

fn align_offset(free: f32, align: HAlign) -> f32 {
    match align {
        HAlign::Left => 0.0,
        HAlign::Center => free.max(0.0) / 2.0,
        HAlign::Right => free.max(0.0),
    }
}

fn align_offset_v(free: f32, align: VAlign) -> f32 {
    match align {
        VAlign::Top => 0.0,
        VAlign::Center => free.max(0.0) / 2.0,
        VAlign::Bottom => free.max(0.0),
    }
}

fn sides(node: &UiNode, prefix: &str) -> [f32; 4] {
    let mut out = node
        .attrs
        .get(prefix)
        .map(|s| parse_sides(s))
        .unwrap_or([0.0; 4]);
    for (suffix, index) in [("Left", 0usize), ("Top", 1), ("Right", 2), ("Bottom", 3)] {
        let key = format!("{}{}", prefix, suffix);
        if let Some(value) = node.attrs.get(&key).and_then(|s| parse_px(s)) {
            out[index] = value;
        }
    }
    out
}

fn parse_sides(value: &str) -> [f32; 4] {
    let vals: Vec<f32> = value
        .split(|c| c == ',' || c == ' ')
        .filter(|t| !t.trim().is_empty())
        .filter_map(|t| parse_px(t))
        .collect();
    match vals.as_slice() {
        [] => [0.0; 4],
        [v] => [*v; 4],
        [h, v] => [*h, *v, *h, *v],
        [t, h, b] => [*h, *t, *h, *b],
        [t, r, b, l] => [*l, *t, *r, *b],
        _ => [0.0; 4],
    }
}

fn parse_color(value: &str) -> Option<u32> {
    let hex = value.trim().strip_prefix('#')?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        3 => {
            let r = (v >> 8) & 0xF;
            let g = (v >> 4) & 0xF;
            let b = v & 0xF;
            Some(0xFF00_0000 | (r * 0x11) << 16 | (g * 0x11) << 8 | (b * 0x11))
        }
        4 => {
            let a = (v >> 12) & 0xF;
            let r = (v >> 8) & 0xF;
            let g = (v >> 4) & 0xF;
            let b = v & 0xF;
            Some((a * 0x11) << 24 | (r * 0x11) << 16 | (g * 0x11) << 8 | (b * 0x11))
        }
        6 => Some(0xFF00_0000 | v),
        8 => Some(v),
        _ => None,
    }
}
