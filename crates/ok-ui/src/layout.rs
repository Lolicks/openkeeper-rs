//! Раскладка интерфейса: прямоугольники узлов и список команд отрисовки.
//!
//! Повторяет базовую геометрию Nifty: px/%, `height="*"` (остаток),
//! align/valign, childLayout horizontal/vertical/center/overlay/absolute,
//! padding/margin, childClip, а также imageMode repeat и resize (9-slice).

use std::collections::HashMap;

use crate::model::{DrawCommand, DrawKind, HAlign, Screen, UiNode, VAlign};

/// Ширина виртуального экрана по умолчанию (для `hit` без layout).
pub(crate) const DEFAULT_W: f32 = 1024.0;
/// Высота виртуального экрана по умолчанию.
pub(crate) const DEFAULT_H: f32 = 768.0;

type Rect = [f32; 4];
type Hit = ([f32; 4], String);
type Rects = HashMap<String, Rect>;

pub(crate) fn layout_screen(
    screen: &Screen,
    w: f32,
    h: f32,
) -> (Vec<DrawCommand>, Vec<Hit>, Rects) {
    let w = w.max(0.0);
    let h = h.max(0.0);
    let screen_rect = [0.0, 0.0, w, h];
    let mut commands = Vec::new();
    let mut hits = Vec::new();
    let mut rects = HashMap::new();
    let rect = root_rect(&screen.root, w, h);
    layout_node(
        &screen.root,
        rect,
        screen,
        Some(screen_rect),
        &mut commands,
        &mut hits,
        &mut rects,
    );
    for command in &mut commands {
        command.rect = intersect(command.rect, screen_rect);
    }
    for hit in &mut hits {
        hit.0 = intersect(hit.0, screen_rect);
    }
    commands.retain(|c| c.rect[2] > 0.0 && c.rect[3] > 0.0);
    hits.retain(|h| h.0[2] > 0.0 && h.0[3] > 0.0);
    (commands, hits, rects)
}

/// Пересечение двух прямоугольников; размер не бывает отрицательным.
fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    let x2 = (a[0] + a[2].max(0.0)).min(b[0] + b[2].max(0.0));
    let y2 = (a[1] + a[3].max(0.0)).min(b[1] + b[3].max(0.0));
    [x, y, (x2 - x).max(0.0), (y2 - y).max(0.0)]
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
    clip: Option<Rect>,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
    rects: &mut Rects,
) {
    if !screen.effective_visible(node) {
        return;
    }
    if let Some(id) = &node.id {
        rects.insert(id.clone(), rect);
    }
    draw(node, rect, screen, clip, commands);
    if mouse_visible(node) {
        if let Some(action) = action_of(node) {
            let r = match clip {
                Some(c) => intersect(rect, c),
                None => rect,
            };
            if r[2] > 0.0 && r[3] > 0.0 {
                hits.push((r, action));
            }
        }
    }
    let inner = content_rect(node, rect);
    let child_clip = if attr_true(node, "childClip") {
        let base = clip.unwrap_or(rect);
        Some(intersect(base, rect))
    } else {
        clip
    };
    layout_children(node, rect, inner, screen, child_clip, commands, hits, rects);
}

fn mouse_visible(node: &UiNode) -> bool {
    node.attrs
        .get("visibleToMouse")
        .map(|v| v.trim() != "false")
        .unwrap_or(true)
}

/// Отступ вкладки в ряду: `nifty-tab-button`/`-active` задают `marginLeft`
/// 4 px, а у экземпляров `customTab` в XML своего margin нет.
fn child_margin(node: &UiNode, vertical: bool) -> [f32; 4] {
    let mut margin = sides(node, "margin");
    if !vertical && is_custom_tab(node) && margin[0] == 0.0 {
        margin[0] = 4.0;
    }
    margin
}

/// Контрол с именем `name` (`<control name=...>`).
fn control_is(node: &UiNode, name: &str) -> bool {
    node.tag == "control"
        && node
            .attrs
            .get("name")
            .map(|value| value.trim() == name)
            .unwrap_or(false)
}

/// Порт `CustomTabControl`: экземпляр в `GameHUD.xml` не задаёт размеры,
/// их даёт стиль `nifty-tab` (`width/height` 100%). Кнопка вкладки в
/// оригинальном HUD — 64×64.
fn is_custom_tab(node: &UiNode) -> bool {
    control_is(node, "customTab")
}

/// Порт `CustomTabGroupControl`: его дети-вкладки раскладываются в ряд
/// кнопок, а не столбцом по умолчанию.
fn is_custom_tab_group(node: &UiNode) -> bool {
    control_is(node, "customTabGroup")
}

fn attr_true(node: &UiNode, key: &str) -> bool {
    node.attrs
        .get(key)
        .map(|v| v.trim() == "true")
        .unwrap_or(false)
}

fn action_of(node: &UiNode) -> Option<String> {
    // Nifty `customTab` кликабелен по типу контрола, без `interact`.
    if node.attrs.get("name").is_some_and(|name| name == "customTab") {
        return node.id.clone();
    }
    // Ползунки и чекбоксы без `<interact>` всё равно кликабельны: меню
    // получает id контрола и само меняет значение.
    if node.tag == "control"
        && matches!(
            node.attrs.get("name").map(String::as_str),
            Some("horizontalSlider" | "checkbox" | "dropDown")
        )
    {
        return node.id.clone();
    }
    if let Some((_, action)) = &node.interact {
        if !action.is_empty() {
            return Some(action.clone());
        }
        return node.id.clone();
    }
    node.attrs.get("click").cloned()
}

fn draw(
    node: &UiNode,
    rect: Rect,
    screen: &Screen,
    clip: Option<Rect>,
    out: &mut Vec<DrawCommand>,
) {
    let start = out.len();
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
    if node.attrs.contains_key("backgroundImage") {
        push_image(node, "backgroundImage", rect, screen, out);
    }
    match node.tag.as_str() {
        "image" => push_image(node, "filename", rect, screen, out),
        "text" | "label" => draw_text(node, rect, screen, out),
        "control" => draw_control(node, rect, screen, out),
        _ => {}
    }
    if let Some(c) = clip {
        for command in &mut out[start..] {
            command.rect = intersect(command.rect, c);
        }
    }
}

/// Рисует изображение из атрибута `key` (или переопределение по id).
fn push_image(
    node: &UiNode,
    key: &str,
    rect: Rect,
    screen: &Screen,
    out: &mut Vec<DrawCommand>,
) {
    let color = node
        .attrs
        .get("color")
        .and_then(|s| parse_color(s))
        .unwrap_or(0xFFFF_FFFF);
    if let Some(id) = &node.id {
        if let Some((texture, uv)) = screen.image(id) {
            out.push(image_command(texture, uv, color, rect));
            return;
        }
    }
    let Some(texture) = node.attrs.get(key) else {
        return;
    };
    let mode = node.attrs.get("imageMode").map(String::as_str);
    if let Some(params) = mode.and_then(|m| m.strip_prefix("repeat:")) {
        if push_repeat(texture, params, rect, color, out) {
            return;
        }
    }
    if let Some(params) = mode.and_then(|m| m.strip_prefix("resize:")) {
        if push_nine_part(texture, params, rect, color, out) {
            return;
        }
    }
    out.push(image_command(texture, [0.0, 0.0, 1.0, 1.0], color, rect));
}

fn image_command(texture: &str, uv: [f32; 4], color: u32, rect: Rect) -> DrawCommand {
    DrawCommand {
        rect,
        kind: DrawKind::Image {
            texture: texture.to_owned(),
            uv,
            color,
        },
    }
}

fn parse_ints(params: &str) -> Vec<i32> {
    params
        .split(',')
        .filter_map(|t| t.trim().parse::<i32>().ok())
        .collect()
}

/// `repeat:x,y,w,h`: повторяет исходный прямоугольник w x h по всей области.
fn push_repeat(
    texture: &str,
    params: &str,
    rect: Rect,
    color: u32,
    out: &mut Vec<DrawCommand>,
) -> bool {
    let nums = parse_ints(params);
    if nums.len() < 4 || rect[2] <= 0.0 || rect[3] <= 0.0 {
        return false;
    }
    let tw = nums[2].max(1) as f32;
    let th = nums[3].max(1) as f32;
    let cols = ((rect[2] / tw).ceil() as i32).clamp(1, 256);
    let rows = ((rect[3] / th).ceil() as i32).clamp(1, 256);
    let mut count = 0;
    'rows: for row in 0..rows {
        for col in 0..cols {
            if count >= 4096 {
                break 'rows;
            }
            let x = rect[0] + col as f32 * tw;
            let y = rect[1] + row as f32 * th;
            let w = (rect[0] + rect[2] - x).min(tw);
            let h = (rect[1] + rect[3] - y).min(th);
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let uv = [0.0, 0.0, (w / tw).min(1.0), (h / th).min(1.0)];
            out.push(image_command(texture, uv, color, [x, y, w, h]));
            count += 1;
        }
    }
    count > 0
}

/// `resize:w1,w2,w3,h1, w4,w5,w6,h2, w7,w8,w9,h3` — девять частей.
fn push_nine_part(
    texture: &str,
    params: &str,
    rect: Rect,
    color: u32,
    out: &mut Vec<DrawCommand>,
) -> bool {
    let mut n = parse_ints(params);
    if n.len() == 4 {
        // resize:l,t,r,b — средняя часть в один пиксель исходника.
        let (l, t, r, b) = (n[0].max(0), n[1].max(0), n[2].max(0), n[3].max(0));
        n = vec![l, 1, r, t, l, 1, r, 1, l, 1, r, b];
    }
    if n.len() < 12 || rect[2] <= 0.0 || rect[3] <= 0.0 {
        return false;
    }
    let rows = [
        (n[0].max(0), n[1].max(0), n[2].max(0), n[3].max(0)),
        (n[4].max(0), n[5].max(0), n[6].max(0), n[7].max(0)),
        (n[8].max(0), n[9].max(0), n[10].max(0), n[11].max(0)),
    ];
    let native_w = rows
        .iter()
        .map(|r| r.0 + r.1 + r.2)
        .max()
        .unwrap_or(0);
    let native_h = rows[0].3 + rows[1].3 + rows[2].3;
    if native_w <= 0 || native_h <= 0 {
        return false;
    }
    let top_h = rows[0].3 as f32;
    let bottom_h = (rows[2].3 as f32).min((rect[3] - top_h).max(0.0));
    let middle_h = (rect[3] - top_h - bottom_h).max(0.0);
    let dest_h = [top_h.min(rect[3]), middle_h, bottom_h];
    let dest_y = [rect[1], rect[1] + dest_h[0], rect[1] + dest_h[0] + dest_h[1]];
    let src_y = [0, rows[0].3, rows[0].3 + rows[1].3];
    let start = out.len();
    for i in 0..3 {
        let (left, middle, right, src_h) = rows[i];
        if dest_h[i] <= 0.0 || src_h <= 0 {
            continue;
        }
        let src_cols = [left, middle, right];
        let left_w = (left as f32).min(rect[2]);
        let right_w = (right as f32).min((rect[2] - left_w).max(0.0));
        let dest_cols = [
            left_w,
            (rect[2] - left_w - right_w).max(0.0),
            right_w,
        ];
        let mut dx = rect[0];
        let mut sx = 0;
        for c in 0..3 {
            if dest_cols[c] > 0.0 && src_cols[c] > 0 {
                let u0 = sx as f32 / native_w as f32;
                let u1 = (sx + src_cols[c]) as f32 / native_w as f32;
                let v0 = src_y[i] as f32 / native_h as f32;
                let v1 = (src_y[i] + src_h) as f32 / native_h as f32;
                out.push(image_command(
                    texture,
                    [u0, v0, u1.min(1.0), v1.min(1.0)],
                    color,
                    [dx, dest_y[i], dest_cols[c], dest_h[i]],
                ));
            }
            dx += dest_cols[c];
            sx += src_cols[c];
        }
    }
    out.len() > start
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

/// Контролы как узлы: label — текст, guiIcon/customTab/iconText — картинка.
fn draw_control(node: &UiNode, rect: Rect, screen: &Screen, out: &mut Vec<DrawCommand>) {
    let name = node.attrs.get("name").map(String::as_str).unwrap_or("");
    match name {
        "label" => draw_text(node, rect, screen, out),
        n if n.starts_with("guiIcon") || n == "customTab" => {
            push_image(node, "image", rect, screen, out)
        }
        "iconText" => push_image(node, "icon", rect, screen, out),
        "horizontalSlider" => draw_slider(node, rect, screen, out),
        "checkbox" => draw_checkbox(node, rect, screen, out),
        "dropDown" => draw_drop_down(node, rect, screen, out),
        _ => {}
    }
}

/// Ползунок: тёмная дорожка, заливка до значения и светлая ручка.
fn draw_slider(node: &UiNode, rect: Rect, screen: &Screen, out: &mut Vec<DrawCommand>) {
    let Some(id) = &node.id else { return };
    let fraction = screen.slider_value(id).unwrap_or(0.0);
    let track_h = rect[3].clamp(2.0, 6.0);
    let track_y = rect[1] + (rect[3] - track_h) * 0.5;
    out.push(DrawCommand {
        rect: [rect[0], track_y, rect[2], track_h],
        kind: DrawKind::Solid { color: 0xFF33_3333 },
    });
    if fraction > 0.0 {
        out.push(DrawCommand {
            rect: [rect[0], track_y, rect[2] * fraction, track_h],
            kind: DrawKind::Solid { color: 0xFFCC_BB11 },
        });
    }
    let knob_w = 10.0_f32.min(rect[2]);
    let knob_h = rect[3].min(18.0).max(track_h);
    let knob_x = (rect[0] + rect[2] * fraction - knob_w * 0.5)
        .clamp(rect[0], (rect[0] + rect[2] - knob_w).max(rect[0]));
    out.push(DrawCommand {
        rect: [knob_x, rect[1] + (rect[3] - knob_h) * 0.5, knob_w, knob_h],
        kind: DrawKind::Solid { color: 0xFFEE_EEEE },
    });
}

/// Чекбокс: квадрат с рамкой и отметкой внутри.
fn draw_checkbox(node: &UiNode, rect: Rect, screen: &Screen, out: &mut Vec<DrawCommand>) {
    let Some(id) = &node.id else { return };
    let side = rect[2].min(rect[3]).clamp(2.0, 20.0);
    let x = rect[0] + (rect[2] - side) * 0.5;
    let y = rect[1] + (rect[3] - side) * 0.5;
    out.push(DrawCommand {
        rect: [x, y, side, side],
        kind: DrawKind::Solid { color: 0xFF22_2222 },
    });
    if screen.is_checked(id) {
        let inset = (side * 0.25).max(2.0);
        out.push(DrawCommand {
            rect: [x + inset, y + inset, side - inset * 2.0, side - inset * 2.0],
            kind: DrawKind::Solid { color: 0xFFCC_BB11 },
        });
    }
}

/// Выпадающий список без раскрытия: рамка и выбранный текст.
fn draw_drop_down(node: &UiNode, rect: Rect, screen: &Screen, out: &mut Vec<DrawCommand>) {
    out.push(DrawCommand {
        rect,
        kind: DrawKind::Solid { color: 0xFF22_2222 },
    });
    let text = node
        .id
        .as_deref()
        .and_then(|id| screen.drop_down_value(id))
        .or_else(|| node.attrs.get("text").cloned())
        .unwrap_or_default();
    out.push(DrawCommand {
        rect,
        kind: DrawKind::Text {
            text,
            font: "Interface/Fonts/Frontend20.fnt".to_owned(),
            size: 20,
            color: 0xFFBB_BCBB,
            halign: HAlign::Center,
            valign: VAlign::Center,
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

/// Кегль по имени шрифта: Frontend28.fnt, Ingame10.fnt, ...28.fnt.
fn size_of(font: &str, node: &UiNode) -> u32 {
    if let Some(size) = node.attrs.get("size").and_then(|s| s.trim().parse().ok()) {
        return size;
    }
    let file = font.rsplit(['/', '\\']).next().unwrap_or(font);
    let stem = file.strip_suffix(".fnt").unwrap_or(file);
    let digits: String = stem
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().unwrap_or(14)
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

fn main_size(child: &UiNode, vertical: bool, base: f32) -> Option<f32> {
    let key = if vertical { "height" } else { "width" };
    // `nifty-tab` в Java даёт вкладке размер, даже если экземпляр в XML его
    // не задаёт: без этого высота `customTab` была 0 и кнопки не рисовались.
    if is_custom_tab(child) {
        return Some(dim(child, key, base).unwrap_or(64.0));
    }
    if let Some(value) = child.attrs.get(key) {
        if value.trim() == "*" {
            return None;
        }
        return Some(parse_dim(value, base).unwrap_or(0.0));
    }
    if vertical {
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
/// Зависит от `childLayout`: вертикальный ряд суммирует детей, а
/// горизонтальный ряд и overlay/center — берут максимум (дети в ряд не
/// складываются по высоте). Суммирование для всех направлений раздувало
/// высоту панелей HUD (сердце/золото/миникарта уезжали вниз).
fn content_height(node: &UiNode, base: f32) -> f32 {
    let padding = sides(node, "padding");
    let vertical = !matches!(
        node.attrs.get("childLayout").map(|s| s.trim()),
        Some("horizontal" | "center" | "overlay")
    );
    let mut inner = 0.0f32;
    for child in &node.children {
        let margin = sides(child, "margin");
        let h = margin[1] + margin[3] + main_size(child, true, base).unwrap_or(0.0);
        if vertical {
            inner += h;
        } else {
            inner = inner.max(h);
        }
    }
    padding[1] + padding[3] + inner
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
        .split([',', ' '])
        .filter(|t| !t.trim().is_empty())
        .filter_map(parse_px)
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

#[allow(clippy::too_many_arguments)]
fn layout_children(
    parent: &UiNode,
    rect: Rect,
    inner: Rect,
    screen: &Screen,
    clip: Option<Rect>,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
    rects: &mut Rects,
) {
    let children: Vec<&UiNode> = parent
        .children
        .iter()
        .filter(|c| screen.effective_visible(c))
        .collect();
    if children.is_empty() {
        return;
    }
    // `CustomTabGroupControl` перекладывает вкладки в ряд кнопок 64 px.
    if is_custom_tab_group(parent) {
        return axis(&children, inner, false, screen, clip, commands, hits, rects);
    }
    match parent.attrs.get("childLayout").map(|s| s.trim()) {
        Some("horizontal") => axis(&children, inner, false, screen, clip, commands, hits, rects),
        Some("vertical") => axis(&children, inner, true, screen, clip, commands, hits, rects),
        Some("center") => centered(&children, inner, screen, clip, commands, hits, rects),
        Some("overlay") => overlay(&children, inner, screen, clip, commands, hits, rects),
        Some("absolute") => {
            absolute(rect, inner, false, &children, screen, clip, commands, hits, rects)
        }
        Some("absolute-inside") => {
            absolute(inner, inner, true, &children, screen, clip, commands, hits, rects)
        }
        None if parent.tag == "screen"
            && children.len() > 1
            && children.iter().all(|c| c.tag == "layer") =>
        {
            overlay(&children, inner, screen, clip, commands, hits, rects)
        }
        _ => axis(&children, inner, true, screen, clip, commands, hits, rects),
    }
}

#[allow(clippy::too_many_arguments)]
fn axis(
    children: &[&UiNode],
    inner: Rect,
    vertical: bool,
    screen: &Screen,
    clip: Option<Rect>,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
    rects: &mut Rects,
) {
    let main_base = if vertical { inner[3] } else { inner[2] };
    let mut fixed = 0.0;
    let mut stars = 0usize;
    for child in children {
        let m = child_margin(child, vertical);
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
    for child in children {
        let m = child_margin(child, vertical);
        let size = main_size(child, vertical, main_base).unwrap_or(per);
        let child_rect = if vertical {
            let cross = (inner[2] - m[0] - m[2]).max(0.0);
            let w = dim(child, "width", inner[2]).unwrap_or(cross).max(0.0);
            let x = inner[0] + m[0] + align_offset(cross - w, halign_of(child));
            let r = [x, cursor + m[1], w, size];
            cursor += m[1] + size + m[3];
            r
        } else {
            let cross = (inner[3] - m[1] - m[3]).max(0.0);
            let h = dim(child, "height", inner[3])
                .unwrap_or_else(|| if is_custom_tab(child) { cross.min(64.0) } else { cross })
                .max(0.0);
            let y = inner[1] + m[1] + align_offset_v(cross - h, valign_of(child));
            let r = [cursor + m[0], y, size, h];
            cursor += m[0] + size + m[2];
            r
        };
        layout_node(child, child_rect, screen, clip, commands, hits, rects);
    }
}

fn centered(
    children: &[&UiNode],
    inner: Rect,
    screen: &Screen,
    clip: Option<Rect>,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
    rects: &mut Rects,
) {
    for child in children {
        let m = sides(child, "margin");
        let cross_w = (inner[2] - m[0] - m[2]).max(0.0);
        let cross_h = (inner[3] - m[1] - m[3]).max(0.0);
        let w = dim(child, "width", inner[2]).unwrap_or(cross_w).max(0.0);
        let h = match child.attrs.get("height").map(|s| s.trim()) {
            Some("*") => cross_h,
            Some(_) => dim(child, "height", inner[3]).unwrap_or(cross_h),
            None if child.tag == "layer" => cross_h,
            None => auto_size(child, cross_h),
        };
        let x = inner[0] + m[0] + align_offset(cross_w - w, halign_of(child));
        let y = inner[1] + m[1] + align_offset_v(cross_h - h, valign_of(child));
        layout_node(child, [x, y, w, h], screen, clip, commands, hits, rects);
    }
}

/// childLayout="overlay": все дети занимают одну и ту же область.
fn overlay(
    children: &[&UiNode],
    inner: Rect,
    screen: &Screen,
    clip: Option<Rect>,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
    rects: &mut Rects,
) {
    for child in children {
        let m = sides(child, "margin");
        let cross_w = (inner[2] - m[0] - m[2]).max(0.0);
        let cross_h = (inner[3] - m[1] - m[3]).max(0.0);
        let w = dim(child, "width", inner[2]).unwrap_or(cross_w).max(0.0);
        let h = match child.attrs.get("height").map(|s| s.trim()) {
            Some("*") => cross_h,
            Some(_) => dim(child, "height", inner[3]).unwrap_or(cross_h),
            None if child.tag == "layer" => cross_h,
            None if is_text_like(child) => auto_height(child),
            None => cross_h,
        };
        let x = inner[0] + m[0] + align_offset(cross_w - w, halign_of(child));
        let y = inner[1] + m[1] + align_offset_v(cross_h - h, valign_of(child));
        layout_node(child, [x, y, w, h], screen, clip, commands, hits, rects);
    }
}

/// childLayout="absolute"/"absolute-inside": координаты x/y из атрибутов.
#[allow(clippy::too_many_arguments)]
fn absolute(
    base: Rect,
    inner: Rect,
    keep_inside: bool,
    children: &[&UiNode],
    screen: &Screen,
    clip: Option<Rect>,
    commands: &mut Vec<DrawCommand>,
    hits: &mut Vec<Hit>,
    rects: &mut Rects,
) {
    for child in children {
        let m = sides(child, "margin");
        let w = dim(child, "width", inner[2]).unwrap_or(inner[2]).max(0.0);
        let h = match child.attrs.get("height").map(|s| s.trim()) {
            Some("*") => (inner[3] - m[1] - m[3]).max(0.0),
            Some(_) => dim(child, "height", inner[3]).unwrap_or(inner[3]).max(0.0),
            None if is_text_like(child) => auto_height(child),
            None => 0.0,
        };
        let free_w = (base[2] - m[0] - m[2] - w).max(0.0);
        let free_h = (base[3] - m[1] - m[3] - h).max(0.0);
        let mut x = match dim(child, "x", base[2]) {
            Some(value) => base[0] + value,
            None => base[0] + m[0] + align_offset(free_w, halign_of(child)),
        };
        let mut y = match dim(child, "y", base[3]) {
            Some(value) => base[1] + value,
            None => base[1] + m[1] + align_offset_v(free_h, valign_of(child)),
        };
        // `absolute-inside` = `AbsolutePositionLayout.KeepInsidePostProcess`:
        // `x/y="100%"` — правый/нижний край, а не вылет за родителя.
        if keep_inside {
            let max_x = (base[0] + base[2] - w).max(base[0]);
            let max_y = (base[1] + base[3] - h).max(base[1]);
            x = x.max(base[0]).min(max_x);
            y = y.max(base[1]).min(max_y);
        }
        layout_node(child, [x, y, w, h], screen, clip, commands, hits, rects);
    }
}

#[cfg(test)]
mod tests {
    
    use crate::UiDocument;

    fn hud_screen() -> crate::Screen {
        let document = UiDocument::parse(include_str!(
            "../../../vendor/OpenKeeper/assets/Interface/GameHUD.xml"
        ))
        .expect("GameHUD.xml");
        let screen = document.screen("hud").expect("hud screen").clone();
        let _ = screen.layout(1280.0, 720.0);
        screen
    }

    /// `customTab` получает 64 px из стиля `nifty-tab`, вкладки идут в ряд,
    /// а `Screen::hit` возвращает id вкладки.
    #[test]
    fn custom_tabs_have_64px_rects_and_hit_ids() {
        let screen = hud_screen();
        let ids = ["tab-creature", "tab-room", "tab-spell", "tab-workshop"];
        let mut previous_x = -1.0;
        for id in ids {
            let rect = screen.rect(id).expect("tab rect");
            assert_eq!(rect[2], 64.0, "{id} width");
            assert_eq!(rect[3], 64.0, "{id} height");
            assert!(rect[0] > previous_x, "{id} laid out in a row");
            previous_x = rect[0];
            let center = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
            assert_eq!(screen.hit(center.0, center.1).as_deref(), Some(id));
        }
    }

    /// Кнопки миникарты берут действие из `interact` в `GameHUD.xml`.
    #[test]
    fn minimap_buttons_return_hud_actions() {
        let screen = hud_screen();
        let menu = screen.rect("menuButton").expect("menu button");
        assert_eq!(
            screen.hit(menu[0] + 32.0, menu[1] + 8.0).as_deref(),
            Some("pauseMenu()")
        );
        let zoom = screen.rect("zoomButton").expect("zoom button");
        assert_eq!(
            screen.hit(zoom[0] + 32.0, zoom[1] + 8.0).as_deref(),
            Some("resizeMap()")
        );
    }
}


