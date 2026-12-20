//! Native top HUD artwork in the original 1024x768 game's physical coordinates.
//!
//! The 1366-wide reference image is pillarboxed; all X positions here are
//! relative to the actual viewport (the first picture column is x=171).

use ok_assets::font::FontAsset;
use ok_ui::{DrawCommand, DrawKind, HAlign, VAlign};

use crate::hud::{HudValues, TooltipTarget, TEX_PAY_DAY, TEX_PAY_DAY_RING};

const RAIL: &str = "Textures/GUI/Windows/Bar-00.png";
const RAIL_END: &str = "Textures/GUI/Windows/Bar-02.png";
const MANA_LEFT: &str = "Textures/GUI/Windows/Mana-Bg-00.png";
const MANA_RIGHT: &str = "Textures/GUI/Windows/Mana-Bg-01.png";
const GOLD_LEFT: &str = "Textures/GUI/Windows/gold-bg-00.png";
const GOLD_RIGHT: &str = "Textures/GUI/Windows/gold-bg-01.png";
const HEART: &str = "Textures/GUI/Windows/heart-bg.png";
const HEART_HP: &str = "Textures/GUI/Windows/heart-hp.png";

const WHITE: u32 = 0xffff_ffff;
const MANA_VALUE: u32 = 0xff00_d997;
const MANA_GAIN: u32 = 0xff28_cd43;
const MANA_COST: u32 = 0xffe5_4032;
const GOLD_VALUE: u32 = 0xffff_cb19;
const FULL_UV: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

#[derive(Clone, Copy, Debug)]
pub(crate) struct OriginalTopHud {
    width: f32,
    scale: f32,
}

impl OriginalTopHud {
    /// All public coordinates (layout, hit test, and commands) are in the
    /// same physical space. Scale 1 means the reference 1024x768 viewport.
    pub(crate) fn new(view_width: f32, reference_scale: f32) -> Self {
        let width = if view_width.is_finite() { view_width.max(0.0) } else { 0.0 };
        let scale = if reference_scale.is_finite() { reference_scale.max(0.0) } else { 1.0 };
        Self { width, scale: scale.min(width / 448.0) }
    }

    fn rect(self, xywh: [f32; 4]) -> [f32; 4] {
        xywh.map(|value| (value * self.scale).round())
    }

    pub(crate) fn mana(self) -> [f32; 4] { self.rect([0.0, 1.0, 194.0, 48.0]) }
    pub(crate) fn gold(self) -> [f32; 4] { self.rect([206.0, 1.0, 196.0, 48.0]) }
    pub(crate) fn heart(self) -> [f32; 4] { self.rect([0.0, 3.0, 64.0, 64.0]) }
    fn pay_day(self) -> [f32; 4] { self.rect([206.0, 3.0, 64.0, 64.0]) }

    fn rail_end(self) -> [f32; 4] {
        let width = (32.0 * self.scale).round();
        [self.width - width, 0.0, width, (49.0 * self.scale).round()]
    }

    fn tooltip(self) -> [f32; 4] {
        let mut rect = self.rect([407.0, 5.0, 0.0, 37.0]);
        rect[2] = (self.rail_end()[0] - (7.0 * self.scale).round() - rect[0]).max(0.0);
        rect
    }

    /// Medal hit takes precedence over the larger backing plate.
    pub(crate) fn target_at(self, x: f32, y: f32) -> Option<TooltipTarget> {
        if self.heart_click_at(x, y) {
            Some(TooltipTarget::Heart)
        } else if contains(self.pay_day(), x, y) {
            Some(TooltipTarget::PayDay)
        } else if contains(self.mana(), x, y) {
            Some(TooltipTarget::Mana)
        } else if self.gold_click_at(x, y) {
            Some(TooltipTarget::Gold)
        } else {
            None
        }
    }

    pub(crate) fn blocks_world_at(self, x: f32, y: f32) -> bool {
        self.target_at(x, y).is_some()
            || contains([0.0, 0.0, self.width, self.rail_end()[3]], x, y)
    }

    pub(crate) fn gold_click_at(self, x: f32, y: f32) -> bool {
        contains(self.gold(), x, y)
    }

    pub(crate) fn heart_click_at(self, x: f32, y: f32) -> bool {
        contains(self.heart(), x, y)
    }

    pub(crate) fn append(self, out: &mut Vec<DrawCommand>, values: &HudValues, fonts: &[FontAsset]) {
        if self.scale <= 0.0 {
            return;
        }

        // Tile the narrow wood rail without stretching its grain across
        // widescreen. Its right cap is anchored to the physical viewport.
        let cap = self.rail_end();
        let rail_height = (44.0 * self.scale).round();
        let rail_tile = (128.0 * self.scale).round().max(1.0);
        let mut x = 0.0;
        while x < cap[0] {
            let width = rail_tile.min(cap[0] - x);
            image(out, RAIL, [x, 0.0, width, rail_height], [0.0, 0.0, width / rail_tile, 1.0]);
            x += width;
        }
        image(out, RAIL_END, cap, [0.0, 0.0, 0.5, 1.0]);

        plates(out, self.mana(), MANA_LEFT, MANA_RIGHT);
        plates(out, self.gold(), GOLD_LEFT, GOLD_RIGHT);

        let heart = self.heart();
        let hp = values.heart_health_percent.clamp(0, 100) as f32 * 0.01;
        if hp > 0.0 {
            // Crop the same fraction of geometry and UV, rather than
            // squeezing the full artwork into the remaining health area.
            let cut = 1.0 - hp;
            image(out, HEART_HP, [heart[0], heart[1] + heart[3] * cut, heart[2], heart[3] * hp],
                [0.0, cut, 1.0, 1.0]);
        }
        image(out, HEART, heart, FULL_UV);

        let pay_day = self.pay_day();
        if let Some(clock) = values.pay_day_clock {
            pay_day_ring(out, pay_day, clock.time_left_fraction());
        }
        image(out, TEX_PAY_DAY, pay_day, FULL_UV);

        self.value(out, fonts, [73.0, 5.0, 107.0, 30.0], values.mana.to_string(),
            "Ingame18", 18, MANA_VALUE, HAlign::Right);
        self.value(out, fonts, [73.0, 32.0, 49.0, 13.0], format!("{:+}", values.mana_gain),
            "Ingame10", 10, MANA_GAIN, HAlign::Left);
        self.value(out, fonts, [126.0, 32.0, 48.0, 13.0], format!("-{}", values.mana_loose.saturating_abs()),
            "Ingame10", 10, MANA_COST, HAlign::Right);
        self.value(out, fonts, [279.0, 8.0, 107.0, 34.0], values.gold.to_string(),
            "Ingame18", 18, GOLD_VALUE, HAlign::Right);

        if let Some(tooltip) = values.tooltip_text.as_deref().filter(|value| !value.trim().is_empty()) {
            let rect = self.tooltip();
            let size = self.font_size(16);
            // Nifty's element clips horizontally. DrawCommand has no
            // per-command scissor, so truncate at an actual BF4 glyph boundary.
            let tooltip = single_line(tooltip, "Ingame16", 16, size, rect[2], fonts);
            if !tooltip.is_empty() {
                out.push(text(rect, tooltip, "Ingame16", size, WHITE, HAlign::Left));
            }
        }
    }

    fn font_size(self, native: u32) -> u32 {
        (native as f32 * self.scale).round().max(1.0) as u32
    }

    #[allow(clippy::too_many_arguments)]
    fn value(
        self,
        out: &mut Vec<DrawCommand>,
        fonts: &[FontAsset],
        rect: [f32; 4],
        value: String,
        face: &str,
        native: u32,
        color: u32,
        align: HAlign,
    ) {
        let rect = self.rect(rect);
        if rect[2] < 2.0 || rect[3] <= 0.0 {
            return;
        }
        let measured = measure(&value, face, native, fonts);
        let fit = ((rect[2] - 2.0) * native as f32 / measured.max(1.0)).floor().max(1.0) as u32;
        out.push(text(rect, value, face, self.font_size(native).min(fit), color, align));
    }
}

/// Remove the old top row immediately after XML layout and before layering
/// the replacement. Larger overlays that merely begin in the top row are
/// preserved (including the pause dimmer). Supply source-layout pixels.
pub(crate) fn strip_xml_top(commands: &mut Vec<DrawCommand>, old_top_height: f32) {
    commands.retain(|command| {
        let [_, y, _, height] = command.rect;
        y < 0.0 || y >= old_top_height || y + height > old_top_height + 0.5
    });
}

fn contains([left, top, width, height]: [f32; 4], x: f32, y: f32) -> bool {
    x >= left && x < left + width && y >= top && y < top + height
}

fn image(out: &mut Vec<DrawCommand>, texture: &str, rect: [f32; 4], uv: [f32; 4]) {
    if rect[2] > 0.0 && rect[3] > 0.0 {
        out.push(DrawCommand {
            rect,
            kind: DrawKind::Image { texture: texture.to_owned(), uv, color: WHITE },
        });
    }
}

fn plates(out: &mut Vec<DrawCommand>, [x, y, width, height]: [f32; 4], left: &str, right: &str) {
    let half = (width * 0.5).round();
    image(out, left, [x, y, half, height], FULL_UV);
    image(out, right, [x + half, y, width - half, height], FULL_UV);
}

fn text(rect: [f32; 4], text: String, font: &str, size: u32, color: u32, halign: HAlign) -> DrawCommand {
    DrawCommand {
        rect,
        kind: DrawKind::Text { text, font: font.to_owned(), size, color, halign, valign: VAlign::Center },
    }
}

fn find_face<'a>(fonts: &'a [FontAsset], face: &str) -> Option<&'a FontAsset> {
    fonts.iter().find(|font| {
        font.fnt.split_once("face=\"").and_then(|(_, tail)| tail.split_once('"'))
            .is_some_and(|(name, _)| name == face)
    })
}

fn advance(font: Option<&FontAsset>, character: char, native: u32) -> f32 {
    font.and_then(|font| font.glyphs.iter().find(|glyph| glyph.character == u32::from(character)))
        .map_or(native as f32 * 0.65, |glyph|
            if glyph.x_advance > 0 { glyph.x_advance as f32 } else { glyph.width as f32 })
}

fn measure(value: &str, face: &str, native: u32, fonts: &[FontAsset]) -> f32 {
    let font = find_face(fonts, face);
    value.chars().map(|character| advance(font, character, native)).sum()
}

fn single_line(value: &str, face: &str, native: u32, size: u32, max_width: f32, fonts: &[FontAsset]) -> String {
    let clean = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let font = find_face(fonts, face);
    let limit = (max_width - 2.0).max(0.0) * native as f32 / size.max(1) as f32;
    if clean.chars().map(|character| advance(font, character, native)).sum::<f32>() <= limit {
        return clean;
    }
    let end = "...";
    let end_width = advance(font, '.', native) * 3.0;
    if end_width > limit {
        return String::new();
    }
    let mut admitted = 0.0;
    let prefix: String = clean.chars().take_while(|&character| {
        admitted += advance(font, character, native);
        admitted + end_width <= limit
    }).collect();
    format!("{}{end}", prefix.trim_end())
}

fn pay_day_ring(out: &mut Vec<DrawCommand>, rect: [f32; 4], fraction: f32) {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction == 0.0 {
        return;
    }
    if fraction == 1.0 {
        image(out, TEX_PAY_DAY_RING, rect, FULL_UV);
        return;
    }
    let [x, y, width, height] = rect;
    let columns = width.ceil() as usize;
    let rows = height.ceil() as usize;
    let covered = |col: usize, row: usize| {
        let u = (col as f32 + 0.5) / width - 0.5;
        let v = (row as f32 + 0.5) / height - 0.5;
        // Java ProgressIndicator's texture-space angle with screen Y down.
        (std::f32::consts::PI - u.atan2(v)) / std::f32::consts::TAU < fraction
    };
    for row in 0..rows {
        let mut run = None;
        for col in 0..=columns {
            if col < columns && covered(col, row) {
                run.get_or_insert(col);
            } else if let Some(left) = run.take() {
                let y0 = row as f32;
                let y1 = (y0 + 1.0).min(height);
                let l = left as f32;
                let r = (col as f32).min(width);
                image(out, TEX_PAY_DAY_RING, [x + l, y + y0, r - l, y1 - y0],
                    [l / width, y0 / height, r / width, y1 / height]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_hit_targets_and_cap_are_in_viewport_space() {
        let hud = OriginalTopHud::new(1024.0, 1.0);
        assert_eq!(hud.target_at(32.0, 50.0), Some(TooltipTarget::Heart));
        assert_eq!(hud.target_at(120.0, 20.0), Some(TooltipTarget::Mana));
        assert_eq!(hud.target_at(237.0, 50.0), Some(TooltipTarget::PayDay));
        assert_eq!(hud.target_at(380.0, 20.0), Some(TooltipTarget::Gold));
        assert_eq!(hud.target_at(403.0, 20.0), None);
        assert!(hud.blocks_world_at(800.0, 20.0));
        assert!(!hud.blocks_world_at(800.0, 70.0));
        assert_eq!(hud.rail_end(), [992.0, 0.0, 32.0, 49.0]);
        assert_eq!(hud.tooltip()[0], 407.0);
    }

    #[test]
    fn long_tooltip_does_not_cross_the_end_cap() {
        let value = "The Dungeon Heart ".repeat(24);
        let text = single_line(&value, "Ingame16", 16, 16, 170.0, &[]);
        assert!(text.ends_with("..."));
        assert!(measure(&text, "Ingame16", 16, &[]) <= 168.0);
    }

    #[test]
    fn replaced_top_does_not_strip_a_full_overlay() {
        let mut commands = [
            DrawCommand { rect: [0.0, 4.0, 128.0, 64.0], kind: DrawKind::Solid { color: WHITE } },
            DrawCommand { rect: [0.0, 0.0, 1024.0, 768.0], kind: DrawKind::Solid { color: WHITE } },
        ].to_vec();
        strip_xml_top(&mut commands, 72.0);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].rect[3], 768.0);
    }
}
