//! Рука-курсор DK2: порт `toniarts.openkeeper.gui.CursorFactory` / `Cursor`.
//!
//! PNG-кадры лежат прямо в `Data/Sprite.WAD` (записи `Point.png`,
//! `HoldGold.png`, ...), поэтому файлы установки не нужны: архив открывается
//! лениво, изображение декодируется крейтом `png`.
//!
//! Раскладка кадров повторяет Java:
//! * PNG — вертикальная лента, высота кадра = `imgHeight / frames`;
//! * ширина и высота кадра дополняются до кратности 16 прозрачным полем;
//! * hotspot задаётся от верхнего левого угла кадра (как в `CursorFactory`);
//! * jME хранит hotspot Y от низа: `height - hotspoty` — оставляем оба
//!   представления, рендер в экранных координатах использует верхний.

use std::collections::HashMap;
use std::io::Cursor as IoCursor;
use std::path::{Path, PathBuf};

use ok_assets::wad::WadFile;

/// `Cursor.DELAY`: задержка одного кадра анимации, мс.
pub const DELAY_MS: u32 = 30;

/// `PlayerInteractionState.InteractionState.Type` (состав 1:1 с Java).
///
/// Режим руки выбирается кнопками HUD (`select(type, id)`); по нему
/// проверяются клики, красится рамка и рисуется значок с ценой у курсора
/// (`CursorIcon`, `interaction_modes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InteractionKind {
    #[default]
    None,
    Room,
    Sell,
    Spell,
    Trap,
    Door,
    StuffInHand,
}

/// `CursorIcon.Icon` — значок рядом с рукой.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CursorIconKind {
    PlaceRoom,
    PlaceDoor,
    PlaceTrap,
    Sell,
}

impl InteractionKind {
    /// `CursorIcon.getIcon`: обычная рука (включая копание) без значка.
    pub fn icon(self) -> Option<CursorIconKind> {
        match self {
            Self::Room => Some(CursorIconKind::PlaceRoom),
            Self::Door => Some(CursorIconKind::PlaceDoor),
            Self::Trap => Some(CursorIconKind::PlaceTrap),
            Self::Sell => Some(CursorIconKind::Sell),
            Self::None | Self::Spell | Self::StuffInHand => None,
        }
    }
}

/// `CursorIcon.PriceKind`: как показана цена (цвета оригинала).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PriceKind {
    /// `AFFORDABLE`: хранителю хватает золота.
    Affordable,
    /// `TOO_EXPENSIVE`: не хватает.
    TooExpensive,
    /// `SALE`: выручка от продажи.
    Sale,
}

/// `CursorIcon.Price(int amount, PriceKind kind)` — только число и вид.
///
/// Текст цифр не выдумывается: потребитель рисует `amount` шрифтом игры
/// (U18 закрывает числовую часть; иконки/цифры — отдельный рендер).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Price {
    pub amount: i32,
    pub kind: PriceKind,
}

impl Price {
    /// `CursorIcon.Price.cost(long cost, int gold)`.
    ///
    /// `None`, когда платить нечего (`cost <= 0`). Стоимость обрезается до
    /// `i32::MAX`, как `(int) Math.min(cost, Integer.MAX_VALUE)`.
    pub fn cost(cost: i64, gold: i32) -> Option<Self> {
        if cost <= 0 {
            return None;
        }
        let amount = cost.min(i64::from(i32::MAX)) as i32;
        Some(Self {
            amount,
            kind: if cost <= i64::from(gold) {
                PriceKind::Affordable
            } else {
                PriceKind::TooExpensive
            },
        })
    }

    /// `CursorIcon.Price.sale(int value)`: `None`, когда продавать нечего.
    pub fn sale(value: i32) -> Option<Self> {
        (value > 0).then_some(Self {
            amount: value,
            kind: PriceKind::Sale,
        })
    }
}

/// `CursorFactory.CursorType` (порядок и состав 1:1 с Java).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CursorKind {
    Idle,
    Pointer,
    HoldSpell,
    HoldThing,
    HoldGold,
    HoldPickaxe,
    HoldPickaxeTagging,
    Slap,
    DropGold,
    DropThing,
    PickaxeTag,
    SpellPossess,
    NoSpellPossess,
    SpellCast,
}

/// DK2 defines targeting and action artwork in addition to the ordinary
/// pointer that the Java client uses when a spell is selected.
pub(crate) fn aimed_spell_cursor(spell: Option<&ok_assets::kwd::catalog2::KeeperSpell>, castable: bool) -> CursorKind {
    use ok_assets::kwd::catalog2::KeeperSpellTargetRule;
    if spell.is_some_and(|s| s.parsed_target_rule() == Some(KeeperSpellTargetRule::Posession)) {
        if castable { CursorKind::SpellPossess } else { CursorKind::NoSpellPossess }
    } else {
        CursorKind::HoldSpell
    }
}

pub(crate) fn gesture_for_feedback(feedback: ok_game::player_hand_input::HandFeedback) -> Option<CursorKind> {
    use ok_game::player_hand_input::HandFeedback;
    Some(match feedback {
        HandFeedback::Cast => CursorKind::SpellCast,
        HandFeedback::Tagged => CursorKind::PickaxeTag,
        HandFeedback::Dropped { gold: true } => CursorKind::DropGold,
        HandFeedback::Dropped { gold: false } => CursorKind::DropThing,
        HandFeedback::Slapped { .. } => CursorKind::Slap,
        HandFeedback::Picked | HandFeedback::UpdatedWorld => return None,
    })
}

/// A modal pointer is never a world action. Over the ordinary HUD, Java's
/// updateCursor plays a pending reaction first, then reverts to its GUI pointer.
pub(crate) fn display_kind(modal: Option<CursorKind>, reaction: Option<CursorKind>, base: CursorKind) -> CursorKind {
    modal.or(reaction).unwrap_or(base)
}

/// The clock starts when drawing, not when the worker acknowledges an action:
/// on a slow frame a short one-shot must not expire without being shown.
#[derive(Default)]
pub(crate) struct ReactionCursor {
    active: Option<(CursorKind, Option<std::time::Instant>)>,
    displayed: Option<(CursorKind, std::time::Instant)>,
}

impl ReactionCursor {
    pub fn play(&mut self, kind: CursorKind) { self.active = Some((kind, None)); }

    /// Native animated cursors start at their first frame when selected;
    /// a new pose must not inherit the application's global animation phase.
    pub fn displayed_elapsed(&mut self, kind: CursorKind, now: std::time::Instant,
        reaction: Option<(CursorKind, std::time::Duration)>) -> std::time::Duration {
        let (last, start) = self.displayed.get_or_insert((kind, now));
        if *last != kind { *last = kind; *start = now; }
        reaction.filter(|(active, _)| *active == kind)
            .map_or_else(|| now.saturating_duration_since(*start), |(_, elapsed)| elapsed)
    }

    pub fn sample(&mut self, now: std::time::Instant) -> Option<(CursorKind, std::time::Duration)> {
        let (kind, start) = self.active.as_mut()?;
        let elapsed = now.saturating_duration_since(*start.get_or_insert(now));
        if elapsed.as_millis() < u128::from(spec(*kind).frames) * u128::from(DELAY_MS) {
            Some((*kind, elapsed))
        } else {
            self.active = None;
            None
        }
    }
}

/// Описание курсора: имя PNG, hotspot и число кадров (`populateCursors`).
#[derive(Debug, Clone, Copy)]
pub struct CursorSpec {
    pub kind: CursorKind,
    pub file: &'static str,
    /// X hotspot от левого края кадра.
    pub hotspot_x: i32,
    /// Y hotspot от верхнего края кадра.
    pub hotspot_y: i32,
    /// Число кадров ленты; 1 — статичный курсор.
    pub frames: u32,
}

/// Спецификации из `CursorFactory.populateCursors` (1:1).
pub const CURSORS: &[CursorSpec] = &[
    // Анимированные.
    CursorSpec { kind: CursorKind::Idle, file: "Point.png", hotspot_x: 14, hotspot_y: 32, frames: 41 },
    CursorSpec { kind: CursorKind::SpellCast, file: "SpellCast.png", hotspot_x: 5, hotspot_y: 65, frames: 12 },
    CursorSpec { kind: CursorKind::SpellPossess, file: "SpellPossess.png", hotspot_x: 2, hotspot_y: 2, frames: 6 },
    CursorSpec { kind: CursorKind::DropGold, file: "DropGold.png", hotspot_x: 10, hotspot_y: 40, frames: 16 },
    CursorSpec { kind: CursorKind::DropThing, file: "DropThing.png", hotspot_x: 5, hotspot_y: 40, frames: 14 },
    CursorSpec { kind: CursorKind::Slap, file: "Slap.png", hotspot_x: 5, hotspot_y: 40, frames: 15 },
    // Статичные.
    CursorSpec { kind: CursorKind::Pointer, file: "Idle.png", hotspot_x: 2, hotspot_y: 14, frames: 1 },
    CursorSpec { kind: CursorKind::PickaxeTag, file: "PickAxeTag.png", hotspot_x: 10, hotspot_y: 65, frames: 1 },
    CursorSpec { kind: CursorKind::HoldPickaxe, file: "PickAxeHold.png", hotspot_x: 3, hotspot_y: 40, frames: 1 },
    CursorSpec { kind: CursorKind::HoldPickaxeTagging, file: "PickAxeHoldTagging.png", hotspot_x: 10, hotspot_y: 65, frames: 1 },
    CursorSpec { kind: CursorKind::HoldSpell, file: "SpellHold.png", hotspot_x: 30, hotspot_y: 50, frames: 1 },
    CursorSpec { kind: CursorKind::HoldGold, file: "HoldGold.png", hotspot_x: 5, hotspot_y: 5, frames: 1 },
    CursorSpec { kind: CursorKind::HoldThing, file: "HoldThing.png", hotspot_x: 5, hotspot_y: 40, frames: 1 },
    CursorSpec { kind: CursorKind::NoSpellPossess, file: "SpellPossessNoGo.png", hotspot_x: 32, hotspot_y: 32, frames: 1 },
];

/// Спецификация по типу. Таблица статична, поэтому нехватка — ошибка кода.
pub fn spec(kind: CursorKind) -> &'static CursorSpec {
    CURSORS
        .iter()
        .find(|s| s.kind == kind)
        .expect("cursor spec table is complete")
}

/// Дополнить до кратности 16 (Java: `x % 16 == 0 ? x : x - x % 16 + 16`).
fn pad16(value: u32) -> u32 {
    if value.is_multiple_of(16) {
        value
    } else {
        value - value % 16 + 16
    }
}

/// Геометрия одного кадра после разметки ленты.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLayout {
    /// Ширина кадра с прозрачным дополнением до кратности 16.
    pub frame_width: u32,
    /// Высота кадра с прозрачным дополнением до кратности 16.
    pub frame_height: u32,
    pub frames: u32,
    /// X hotspot от левого края (как в CursorFactory).
    pub hotspot_x: i32,
    /// Y hotspot от верхнего края (как в CursorFactory).
    pub hotspot_y: i32,
    /// Y hotspot от нижнего края — `Cursor.setyHotSpot(height - hotspoty)`.
    pub hotspot_y_from_bottom: i32,
}

impl FrameLayout {
    /// Разметка ленты: `heightFrame = source_height / frames`, затем padding.
    pub fn new(
        source_width: u32,
        source_height: u32,
        frames: u32,
        hotspot_x: i32,
        hotspot_y: i32,
    ) -> Option<Self> {
        if source_width == 0 || frames == 0 {
            return None;
        }
        let frame_height = source_height / frames;
        if frame_height == 0 {
            return None;
        }
        let frame_width = pad16(source_width);
        let frame_height = pad16(frame_height);
        Some(Self {
            frame_width,
            frame_height,
            frames,
            hotspot_x,
            hotspot_y,
            hotspot_y_from_bottom: frame_height as i32 - hotspot_y,
        })
    }

    /// Высота всей ленты в текстуре (кадры стоят друг под другом).
    pub fn texture_height(&self) -> u32 {
        self.frame_height * self.frames
    }
}

/// Декодированное и разложенное изображение курсора.
#[derive(Debug, Clone)]
pub struct CursorImage {
    /// Имя записи PNG в Sprite.WAD (уникальный ключ D3D-текстуры).
    pub file: &'static str,
    pub layout: FrameLayout,
    /// `layout.frame_width × layout.texture_height()`, 0xAARRGGBB.
    pub pixels: std::sync::Arc<[u32]>,
}

impl CursorImage {
    /// UV кадра в вертикальной ленте: `([u0, u1], [v0, v1])`.
    pub fn uv(&self, frame: u32) -> ([f32; 2], [f32; 2]) {
        let frames = self.layout.frames.max(1) as f32;
        let frame = frame.min(self.layout.frames.saturating_sub(1)) as f32;
        ([0.0, 1.0], [frame / frames, (frame + 1.0) / frames])
    }

    /// Индекс кадра по времени (`Cursor.DELAY` на кадр, по кругу).
    pub fn frame_index(&self, elapsed_secs: f32) -> u32 {
        frame_index(self.layout.frames, elapsed_secs)
    }
}

/// Индекс кадра для анимации: 30 мс на кадр, циклически.
pub fn frame_index(frames: u32, elapsed_secs: f32) -> u32 {
    if frames <= 1 {
        return 0;
    }
    let elapsed_ms = (elapsed_secs.max(0.0) * 1000.0) as u64;
    ((elapsed_ms / DELAY_MS as u64) % frames as u64) as u32
}

/// Разложить вертикальную ленту `source` по дополненным кадрам.
fn compose_frames(source: &[u32], source_width: u32, source_height: u32, layout: &FrameLayout) -> Vec<u32> {
    let source_frame_height = source_height / layout.frames;
    let stride = layout.frame_width as usize;
    let frame_height = layout.frame_height as usize;
    let mut out = vec![0u32; stride * frame_height * layout.frames as usize];
    for frame in 0..layout.frames as usize {
        let dst_base = frame * frame_height;
        for y in 0..frame_height {
            if y as u32 >= source_frame_height {
                break;
            }
            let src_row = (frame * source_frame_height as usize + y) * source_width as usize;
            let dst_row = (dst_base + y) * stride;
            for x in 0..stride {
                if (x as u32) < source_width {
                    if let Some(&pixel) = source.get(src_row + x) {
                        out[dst_row + x] = pixel;
                    }
                }
            }
        }
    }
    out
}

/// Декодировать PNG в `(width, height, 0xAARRGGBB)`.
///
/// Формат как в `Cursor.getARGB`: RGBA берётся как есть, у RGB чистый зелёный
/// (`0xFF00FF00`) — прозрачный ключ. `EXPAND` разворачивает палитру и tRNS,
/// поэтому такие файлы приходят уже RGBA/RGB.
fn decode_png(bytes: &[u8], file: &str) -> Result<(u32, u32, Vec<u32>), String> {
    let mut decoder = png::Decoder::new(IoCursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| format!("{file}: {e}"))?;
    let mut buffer = vec![
        0u8;
        reader
            .output_buffer_size()
            .ok_or_else(|| format!("{file}: недопустимый размер PNG"))?
    ];
    let info = reader.next_frame(&mut buffer).map_err(|e| format!("{file}: {e}"))?;
    let (color, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight {
        return Err(format!("{file}: неподдерживаемая битность {depth:?}"));
    }
    let (width, height) = (info.width, info.height);
    let data = &buffer[..info.buffer_size()];
    let pixels = match color {
        png::ColorType::Rgba => data
            .as_chunks::<4>().0
            .iter()
            .map(|p| (u32::from(p[3]) << 24) | (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]))
            .collect(),
        png::ColorType::Rgb => data
            .as_chunks::<3>().0
            .iter()
            .map(|p| {
                if *p == [0, 255, 0] {
                    0
                } else {
                    0xFF00_0000 | (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2])
                }
            })
            .collect(),
        png::ColorType::Grayscale => data
            .iter()
            .map(|&v| 0xFF00_0000 | (u32::from(v) << 16) | (u32::from(v) << 8) | u32::from(v))
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>().0
            .iter()
            .map(|p| {
                let (v, a) = (u32::from(p[0]), u32::from(p[1]));
                (a << 24) | (v << 16) | (v << 8) | v
            })
            .collect(),
        png::ColorType::Indexed => {
            return Err(format!("{file}: палитра не развёрнута"));
        }
    };
    Ok((width, height, pixels))
}

/// Ленивый загрузчик курсоров из `Data/Sprite.WAD`.
pub struct CursorManager {
    wad_path: PathBuf,
    wad: Option<WadFile>,
    wad_failed: bool,
    cache: HashMap<CursorKind, Option<CursorImage>>,
}

impl CursorManager {
    /// `dk2_root` — корень установки DK2.
    pub fn new(dk2_root: impl AsRef<Path>) -> Self {
        Self {
            wad_path: dk2_root.as_ref().join("Data").join("Sprite.WAD"),
            wad: None,
            wad_failed: false,
            cache: HashMap::new(),
        }
    }

    /// Загружен ли уже Sprite.WAD (для диагностики).
    pub fn wad_available(&self) -> bool {
        self.wad.is_some()
    }

    /// Ленивая загрузка курсора; `None` — файла нет/ошибка (без паники).
    pub fn load(&mut self, kind: CursorKind) -> Option<&CursorImage> {
        if !self.cache.contains_key(&kind) {
            let image = self.load_uncached(kind);
            self.cache.insert(kind, image);
        }
        self.cache.get(&kind).and_then(Option::as_ref)
    }

    /// IDLE, а если `Point.png` недоступен — статичный POINTER (`Idle.png`).
    pub fn load_with_fallback(&mut self, kind: CursorKind) -> Option<&CursorImage> {
        if self.load(kind).is_some() {
            return self.load(kind);
        }
        if kind == CursorKind::Idle {
            return self.load(CursorKind::Pointer);
        }
        None
    }

    fn load_uncached(&mut self, kind: CursorKind) -> Option<CursorImage> {
        let spec = spec(kind);
        let wad = self.wad()?;
        let bytes = match wad.get_file_data(spec.file) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("курсор {}: нет в Sprite.WAD ({e})", spec.file);
                return None;
            }
        };
        let (width, height, source) = match decode_png(&bytes, spec.file) {
            Ok(decoded) => decoded,
            Err(e) => {
                log::warn!("курсор {}: {e}", spec.file);
                return None;
            }
        };
        let layout = FrameLayout::new(width, height, spec.frames, spec.hotspot_x, spec.hotspot_y)?;
        let pixels = compose_frames(&source, width, height, &layout);
        log::warn!(
            "курсор {}: {}x{} кадр, {} кадр(ов), hotspot ({}, {})",
            spec.file,
            layout.frame_width,
            layout.frame_height,
            layout.frames,
            layout.hotspot_x,
            layout.hotspot_y
        );
        Some(CursorImage {
            file: spec.file,
            layout,
            pixels: pixels.into(),
        })
    }

    fn wad(&mut self) -> Option<&WadFile> {
        if self.wad.is_none() && !self.wad_failed {
            match WadFile::open(&self.wad_path) {
                Ok(wad) => self.wad = Some(wad),
                Err(e) => {
                    log::warn!("Sprite.WAD недоступен ({}): {e}", self.wad_path.display());
                    self.wad_failed = true;
                }
            }
        }
        self.wad.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn building_and_selling_have_their_icons() {
        // Порт `CursorIconTest.buildingAndSellingHaveTheirIcons`.
        assert_eq!(
            InteractionKind::Room.icon(),
            Some(CursorIconKind::PlaceRoom)
        );
        assert_eq!(
            InteractionKind::Door.icon(),
            Some(CursorIconKind::PlaceDoor)
        );
        assert_eq!(
            InteractionKind::Trap.icon(),
            Some(CursorIconKind::PlaceTrap)
        );
        assert_eq!(InteractionKind::Sell.icon(), Some(CursorIconKind::Sell));
        // `thePlainHandHasNoIcon`: NONE/STUFF_IN_HAND/SPELL без значка.
        assert_eq!(InteractionKind::None.icon(), None);
        assert_eq!(InteractionKind::StuffInHand.icon(), None);
        assert_eq!(InteractionKind::Spell.icon(), None);
    }

    #[test]
    fn price_matches_java_cost_and_sale() {
        // `costIsLightRedIfTheKeeperCanAffordIt`.
        assert_eq!(
            Price::cost(900, 900),
            Some(Price {
                amount: 900,
                kind: PriceKind::Affordable
            })
        );
        assert_eq!(
            Price::cost(900, 899),
            Some(Price {
                amount: 900,
                kind: PriceKind::TooExpensive
            })
        );
        // `nothingToPayOrToSellShowsNoPrice`.
        assert_eq!(Price::cost(0, 1000), None);
        assert_eq!(Price::cost(-5, 1000), None);
        assert_eq!(Price::sale(0), None);
        assert_eq!(Price::sale(-1), None);
        // `saleShowsWhatSellingGivesBack`.
        assert_eq!(
            Price::sale(375),
            Some(Price {
                amount: 375,
                kind: PriceKind::Sale
            })
        );
    }

    #[test]
    fn price_cost_clamps_to_i32_max() {
        let price = Price::cost(i64::from(i32::MAX) + 10, 1).unwrap();
        assert_eq!(price.amount, i32::MAX);
        assert_eq!(price.kind, PriceKind::TooExpensive);
    }

    #[test]
    fn keeper_hand_spell_poses_and_confirmed_gestures_cover_catalog() {
        use ok_assets::kwd::catalog2::{KeeperSpell, KeeperSpellTargetRule};
        use ok_game::player_hand_input::HandFeedback;
        use CursorKind::*;
        let fields = |rule: KeeperSpellTargetRule| KeeperSpell { target_rule: rule.value(), ..Default::default() };
        let possess = fields(KeeperSpellTargetRule::Posession);
        let lightning = fields(KeeperSpellTargetRule::All);
        assert_eq!(aimed_spell_cursor(Some(&lightning), true), HoldSpell);
        assert_eq!(aimed_spell_cursor(Some(&lightning), false), HoldSpell);
        assert_eq!(aimed_spell_cursor(Some(&possess), true), SpellPossess);
        assert_eq!(aimed_spell_cursor(Some(&possess), false), NoSpellPossess);
        for (feedback, expected) in [
            (HandFeedback::Cast, Some(SpellCast)),
            (HandFeedback::Tagged, Some(PickaxeTag)),
            (HandFeedback::Dropped { gold: false }, Some(DropThing)),
            (HandFeedback::Dropped { gold: true }, Some(DropGold)),
            (HandFeedback::Slapped { effect: None }, Some(Slap)),
            (HandFeedback::Picked, None), (HandFeedback::UpdatedWorld, None),
        ] {
            assert_eq!(gesture_for_feedback(feedback), expected);
        }
    }

    #[test]
    fn keeper_hand_modal_and_normal_hud_gesture_priorities() {
        use CursorKind::{Idle, Pointer, SpellCast};
        assert_eq!(display_kind(None, Some(SpellCast), Pointer), SpellCast);
        assert_eq!(display_kind(None, None, Pointer), Pointer);
        for modal in [Idle, Pointer] {
            assert_eq!(display_kind(Some(modal), Some(SpellCast), Pointer), modal);
        }
    }

    #[test]
    fn animated_aim_begins_at_frame_zero_on_each_pose_transition() {
        use std::time::{Duration, Instant};
        use CursorKind::{Idle, SpellPossess};
        let mut cursor = ReactionCursor::default();
        let now = Instant::now();
        let later = now + Duration::from_millis(95);
        assert_eq!(cursor.displayed_elapsed(Idle, now, None), Duration::ZERO);
        let elapsed = cursor.displayed_elapsed(Idle, later, None);
        assert_eq!(frame_index(spec(Idle).frames, elapsed.as_secs_f32()), 3);
        assert_eq!(cursor.displayed_elapsed(SpellPossess, later, None), Duration::ZERO);
        assert_eq!(cursor.displayed_elapsed(Idle, later, None), Duration::ZERO);
    }

    #[test]
    fn keeper_hand_gesture_starts_at_frame_zero_then_finishes_once_or_restarts() {
        use std::time::{Duration, Instant};
        let at = Instant::now();
        let mut reaction = ReactionCursor::default();
        reaction.play(CursorKind::SpellCast);
        let first_render = at + Duration::from_secs(1);
        assert_eq!(reaction.sample(first_render), Some((CursorKind::SpellCast, Duration::ZERO)));
        let frame = reaction.sample(first_render + Duration::from_millis(335)).unwrap();
        assert_eq!(frame_index(spec(frame.0).frames, frame.1.as_secs_f32()), 11);
        assert_eq!(reaction.sample(first_render + Duration::from_millis(360)), None);
        assert_eq!(reaction.sample(first_render + Duration::from_secs(2)), None);
        reaction.play(CursorKind::DropGold);
        reaction.sample(first_render);
        reaction.play(CursorKind::DropThing);
        assert_eq!(reaction.sample(first_render + Duration::from_millis(120)), Some((CursorKind::DropThing, Duration::ZERO)));
    }

    /// Sprite.WAD source dimensions, measured from an original installation.
    /// No copyrighted image bytes are required for this strip-layout check.
    #[test]
    fn keeper_hand_all_fourteen_original_strips_have_whole_frames_and_hotspots() {
        use CursorKind::*;
        let sheets = [
            (Idle,82,2173),(Pointer,83,39),(SpellCast,87,1248),(SpellPossess,64,384),
            (DropGold,87,1520),(DropThing,88,1442),(Slap,126,1485),(PickaxeTag,88,65),
            (HoldPickaxe,84,86),(HoldPickaxeTagging,88,65),(HoldSpell,63,100),
            (HoldGold,63,43),(HoldThing,74,70),(NoSpellPossess,64,64),
        ];
        assert_eq!(sheets.len(), CURSORS.len());
        for (kind,w,h) in sheets {
            let s = spec(kind);
            assert_eq!(h % s.frames, 0, "{}", s.file);
            let layout = FrameLayout::new(w,h,s.frames,s.hotspot_x,s.hotspot_y).unwrap();
            assert!((0..layout.frame_width as i32).contains(&s.hotspot_x));
            assert!((0..layout.frame_height as i32).contains(&s.hotspot_y));
        }
    }

    #[test]
    fn point_idle_layout_matches_java() {
        // Point.png 82x2173, frames = 41 -> кадр 82x53, padding 96x64.
        let layout = FrameLayout::new(82, 2173, 41, 14, 32).unwrap();
        assert_eq!(layout.frames, 41);
        assert_eq!(layout.frame_width, 96);
        assert_eq!(layout.frame_height, 64);
        assert_eq!(layout.hotspot_x, 14);
        assert_eq!(layout.hotspot_y, 32);
        // Cursor.setyHotSpot(height - hotspoty)
        assert_eq!(layout.hotspot_y_from_bottom, 32);
        assert_eq!(layout.texture_height(), 64 * 41);
    }

    #[test]
    fn hold_gold_layout_matches_java() {
        // HoldGold.png 63x43, static -> 64x48.
        let layout = FrameLayout::new(63, 43, 1, 5, 5).unwrap();
        assert_eq!(layout.frame_width, 64);
        assert_eq!(layout.frame_height, 48);
        assert_eq!(layout.hotspot_y_from_bottom, 43);
        assert_eq!(layout.texture_height(), 48);
    }

    #[test]
    fn dimensions_are_padded_to_multiple_of_16() {
        for (w, h, frames) in [(1, 1, 1), (17, 17, 1), (82, 2173, 41), (87, 1520, 16), (126, 1485, 15)] {
            let layout = FrameLayout::new(w, h, frames, 0, 0).unwrap();
            assert_eq!(layout.frame_width % 16, 0);
            assert_eq!(layout.frame_height % 16, 0);
            assert_eq!(layout.frame_height, {
                let raw = h / frames;
                pad16(raw)
            });
        }
    }

    #[test]
    fn frame_index_cycles_by_30_ms() {
        assert_eq!(frame_index(41, 0.0), 0);
        assert_eq!(frame_index(41, 0.029), 0);
        assert_eq!(frame_index(41, 0.030), 1);
        assert_eq!(frame_index(41, 0.060), 2);
        // 41 * 30 мс = 1.23 с — полный круг.
        assert_eq!(frame_index(41, 1.23), 0);
        assert_eq!(frame_index(1, 5.0), 0);
    }

    #[test]
    fn compose_places_frames_vertically_and_pads_with_transparent() {
        // 17x2, frames=1 -> кадр 32x16: две строки данных + прозрачный padding.
        let source: Vec<u32> = (1..=34).collect();
        let layout = FrameLayout::new(17, 2, 1, 0, 0).unwrap();
        let out = compose_frames(&source, 17, 2, &layout);
        assert_eq!(out.len(), 32 * 16);
        assert_eq!(&out[..17], &source[..17]);
        assert_eq!(out[17], 0);
        assert_eq!(out[31], 0);
        assert_eq!(&out[32..32 + 17], &source[17..34]);
        assert_eq!(out[32 + 17], 0);
        // Ниже исходных двух строк — прозрачное дополнение.
        assert_eq!(out[64], 0);
        assert_eq!(out[32 * 16 - 1], 0);
    }

    #[test]
    fn compose_stacks_two_frames() {
        // 16x4, frames=2 -> каждый кадр 16x16; источник — две ленты по 2 строки.
        let source: Vec<u32> = (0..64).collect();
        let layout = FrameLayout::new(16, 4, 2, 0, 0).unwrap();
        let out = compose_frames(&source, 16, 4, &layout);
        assert_eq!(out.len(), 16 * 16 * 2);
        // Кадр 0, строка 0.
        assert_eq!(&out[..16], &source[..16]);
        // Кадр 0, строка 1.
        assert_eq!(&out[16..32], &source[16..32]);
        // Кадр 1 начинается с высоты 16 и берёт source[32..48].
        assert_eq!(&out[16 * 16..16 * 16 + 16], &source[32..48]);
    }

    #[test]
    fn rejects_empty_source() {
        assert!(FrameLayout::new(0, 10, 1, 0, 0).is_none());
        assert!(FrameLayout::new(10, 0, 1, 0, 0).is_none());
        assert!(FrameLayout::new(10, 5, 0, 0, 0).is_none());
        assert!(FrameLayout::new(10, 3, 5, 0, 0).is_none());
    }
}
