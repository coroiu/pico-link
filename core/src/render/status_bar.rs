//! The status bar's ink, shared by [`super::screen::Screen`]'s title bar and
//! (design `.planning/design/2026-12-08-split-meter-impl.md` section 6) the
//! idle views. The background is the caller's: fill the rect first.

use alloc::string::String;
use core::convert::Infallible;

use embedded_graphics::{
    draw_target::DrawTargetExt,
    pixelcolor::{IntoStorage, Rgb565},
    prelude::{Point, Primitive, Size},
    primitives::{Circle, PrimitiveStyle, Rectangle, RoundedRectangle},
    Drawable,
};
use u8g2_fonts::types::{FontColor, HorizontalAlignment, VerticalPosition};
use u8g2_fonts::FontRenderer;

use super::framebuffer::FrameBuffer565;
use super::paint_key::PaintKey;
use super::theme::{font, icon, palette};
use super::widget::{BatteryChrome, BatteryTier, ChromeStatus, LinkGlyph, VolumeChrome};

/// Margin (px) from the title bar's left/right edges to its content —
/// now the same left rule `L = 12` the body content uses (design doc
/// `.planning/design/2026-09-01-home-alignment-grid.md` section 3), so
/// the title text and the device name directly beneath it finally stack
/// on one shared edge.
const TITLE_SIDE_MARGIN: i32 = 12;
/// Gap (px) between adjacent title-bar elements (readout -> status dot,
/// status dot -> link glyph).
const TITLE_ELEMENT_GAP: i32 = 6;

/// Gap between the volume text and the battery gauge (design section 4):
/// wider than [`TITLE_ELEMENT_GAP`] so the gauge doesn't read as a label of
/// the volume number.
const BATTERY_VOLUME_GAP: i32 = 10;
/// MIC chip footprint.
const MIC_CHIP_WIDTH: i32 = 33;
const MIC_CHIP_HEIGHT: i32 = 12;
/// Battery gauge footprint: 14x8 body plus a 1 px nub.
const BATTERY_WIDTH: i32 = 15;
/// Diameter (px) of the title bar's sync-status dot.
const STATUS_DOT_DIAMETER: u32 = 6;

/// Everything the status bar draws. Each `None` draws nothing and reserves
/// no width.
pub(crate) struct StatusBarContent<'a> {
    /// Left-aligned text, clipped short of the right-hand elements.
    pub left: Option<&'a str>,
    pub left_color: Rgb565,
    pub readout: Option<&'a str>,
    pub volume: Option<VolumeChrome>,
    pub battery: Option<BatteryChrome>,
    pub status: Option<ChromeStatus>,
    pub link: Option<LinkGlyph>,
    pub mic_live: bool,
}

impl StatusBarContent<'_> {
    /// `MUTE` when muted, otherwise the percent.
    fn volume_text(&self) -> Option<String> {
        self.volume.map(|v| if v.muted { String::from("MUTE") } else { alloc::format!("{}%", v.percent) })
    }

    /// Whether the volume draws in the warning colour: muted or exactly 0%.
    fn volume_warns(&self) -> bool {
        self.volume.is_some_and(|v| v.muted || v.percent == 0)
    }
}

const STATUS_BAR_PAINT_KEY_SEED: u64 = 1;

/// The horizontal pixel footprint `u8g2-fonts`' `render_aligned` would give
/// `text` in `font` — used to right-align/clip chrome elements without
/// hardcoding a per-character pixel width, so a later `u8g2-fonts` font
/// swap doesn't require recomputing these layouts by hand.
fn text_width(font: &FontRenderer, text: &str) -> u32 {
    font.get_rendered_dimensions_aligned(text, Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None)
        .map_or(0, |bbox| bbox.size.width)
}

/// Draws the A2DP/Bluetooth link glyph immediately left of
/// `right_cursor`, in a
/// color derived from `link_glyph`, and returns the updated `right_cursor`
/// after reserving this glyph's width plus [`TITLE_ELEMENT_GAP`] -- the
/// same "each title-bar element returns the next available cursor" shape
/// [`draw_status_bar`]'s status-dot/readout blocks use inline. Split out of
/// it (rather than inlined alongside those) purely to keep
/// that function's line count in check; there is nothing else this helper
/// needs to be independently reusable for.
fn draw_link_glyph(link_glyph: LinkGlyph, right_cursor: i32, ink_mid_y: i32, target: &mut FrameBuffer565) -> i32 {
    let link_color = match link_glyph {
        LinkGlyph::Live => palette::BRAND_BRIGHT,
        LinkGlyph::Busy => palette::STATUS_WARNING,
        LinkGlyph::Idle => palette::TEXT_SECONDARY,
    };

    // `icon_1x`, not `icon_2x` -- fits the fixed `TITLE_BAR_HEIGHT`-px bar
    // with room to spare. Centered on its own *ink* bounding box, not
    // `VerticalPosition::Center` (which centers on the font's line
    // metrics/ascent-descent budget, not this specific glyph's ink) --
    // the same mismatch `theme::draw_chip`'s doc comment describes for
    // the chip-letter fix.
    let link_font = font::icon_1x();
    let mut link_buf = [0_u8; 4];
    let link_str: &str = icon::BLUETOOTH.encode_utf8(&mut link_buf);
    let link_width = text_width(&link_font, link_str) as i32;
    let link_x = right_cursor - link_width;
    let link_ink = link_font
        .get_rendered_dimensions_aligned(link_str, Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None);
    let link_y = link_ink.map_or(ink_mid_y, |ink| ink_mid_y - (ink.top_left.y + ink.size.height as i32 / 2));
    let _ = link_font.render_aligned(
        link_str,
        Point::new(link_x, link_y),
        VerticalPosition::Top,
        HorizontalAlignment::Left,
        FontColor::Transparent(link_color),
        target,
    );

    right_cursor - link_width - TITLE_ELEMENT_GAP
}

/// Draws the red `MIC` chip (33x12, mic glyph in primitives) with its right
/// edge at `right_cursor`; returns the cursor left of it.
fn draw_mic_chip(right_cursor: i32, ink_mid_y: i32, target: &mut FrameBuffer565) -> Result<i32, Infallible> {
    let left = right_cursor - MIC_CHIP_WIDTH;
    let top = ink_mid_y - MIC_CHIP_HEIGHT / 2;
    let chip = Rectangle::new(Point::new(left, top), Size::new(MIC_CHIP_WIDTH as u32, MIC_CHIP_HEIGHT as u32));
    RoundedRectangle::with_equal_corners(chip, Size::new(3, 3)).into_styled(PrimitiveStyle::with_fill(palette::STATUS_ERROR)).draw(target)?;
    let ink = PrimitiveStyle::with_fill(palette::BACKGROUND);
    // Capsule, cradle, stem.
    let x = left + 3;
    for (dx, dy, w, h) in [(1, 2, 3, 5), (0, 5, 1, 2), (4, 5, 1, 2), (1, 7, 3, 1), (2, 8, 1, 2), (1, 10, 3, 1)] {
        Rectangle::new(Point::new(x + dx, top + dy), Size::new(w, h)).into_styled(ink).draw(target)?;
    }
    let _ = font::label().render_aligned(
        "MIC",
        Point::new(left + MIC_CHIP_WIDTH - 2, ink_mid_y),
        VerticalPosition::Center,
        HorizontalAlignment::Right,
        FontColor::Transparent(palette::BACKGROUND),
        target,
    );
    Ok(left - TITLE_ELEMENT_GAP)
}

/// Draws the battery gauge (15x8, primitives) with its right edge at
/// `right_cursor - gap`, vertically centred on `ink_mid_y`, and returns
/// the next cursor (gauge width + [`TITLE_ELEMENT_GAP`] consumed).
fn draw_battery_glyph(battery: BatteryChrome, right_cursor: i32, gap: i32, ink_mid_y: i32, target: &mut FrameBuffer565) -> Result<i32, Infallible> {
    let color = match battery.tier {
        BatteryTier::Normal => palette::TEXT_SECONDARY,
        BatteryTier::Low => palette::STATUS_WARNING,
        BatteryTier::Critical => palette::STATUS_ERROR,
    };
    let x0 = right_cursor - gap - BATTERY_WIDTH;
    let top = ink_mid_y - 4;
    // Body 14x8 outline.
    Rectangle::new(Point::new(x0, top), Size::new(14, 8)).into_styled(PrimitiveStyle::with_stroke(color, 1)).draw(target)?;
    // Nub 1x4 at x0+14.
    Rectangle::new(Point::new(x0 + 14, ink_mid_y - 2), Size::new(1, 4)).into_styled(PrimitiveStyle::with_fill(color)).draw(target)?;
    // Inner well 10x4 at (x0+2, top+2); fill is the drawn px count.
    if battery.fill_px > 0 {
        Rectangle::new(Point::new(x0 + 2, top + 2), Size::new(u32::from(battery.fill_px), 4)).into_styled(PrimitiveStyle::with_fill(color)).draw(target)?;
    }
    Ok(x0 - TITLE_ELEMENT_GAP)
}

/// Folds `text` into `key` if present, or a distinguishable "absent" tag if
/// not -- so `Some("")` (an empty but present string) can never collide
/// with `None`.
fn fold_opt_str(key: PaintKey, text: Option<&str>) -> PaintKey {
    match text {
        None => key.fold(0),
        Some(text) => key.fold(1).fold_str(text),
    }
}

/// The status bar's own paint key -- everything [`draw_status_bar`]
/// actually reads: the left text and its colour, the volume text, the
/// readout, the battery, the status dot, the link glyph and the MIC chip.
/// See the damage design's section 3.5: chrome is not exempt from paint
/// keys just because it isn't a [`Widget`].
///
/// The warning colour (muted or 0%) needs no fold of its own: it follows
/// from the volume text, which is `MUTE` or `0%` exactly when it applies.
pub(crate) fn status_bar_key(content: &StatusBarContent) -> PaintKey {
    let volume_text = content.volume_text();
    let key = fold_opt_str(PaintKey::of(STATUS_BAR_PAINT_KEY_SEED), content.left);
    let key = key.fold(u64::from(content.left_color.into_storage()));
    let key = fold_opt_str(key, content.readout);
    let key = fold_opt_str(key, volume_text.as_deref());
    // Fold (fill px, tier) -- what is drawn -- never the raw percent.
    let key = match content.battery {
        None => key.fold(0),
        Some(b) => key.fold(1 + u64::from(b.fill_px) * 4 + match b.tier {
            BatteryTier::Normal => 0,
            BatteryTier::Low => 1,
            BatteryTier::Critical => 2,
        }),
    };
    let key = key.fold(match content.status {
        None => 0,
        Some(ChromeStatus::Success) => 1,
        Some(ChromeStatus::Error) => 2,
        Some(ChromeStatus::Neutral) => 3,
    });
    // Bead pico-link-88xs: folds the RESOLVED `LinkGlyph`, not `LinkState`
    // and `discovering` separately -- see `LinkGlyph`'s doc comment.
    // Folding both inputs would reinstate a repaint every time
    // `discovering` flips while the glyph doesn't change (e.g. a scan
    // while already `Connected`, where the glyph is `Live` either way and
    // must NOT repaint) -- the "damage keys must fold only what is drawn"
    // rule.
    let key = key.fold(match content.link {
        None => 0,
        Some(LinkGlyph::Idle) => 1,
        Some(LinkGlyph::Busy) => 2,
        Some(LinkGlyph::Live) => 3,
    });
    key.fold(u64::from(content.mic_live))
}

/// Draws the status bar's ink inside `rect`, with every element vertically
/// centred on `ink_mid_y`. Draws no background and no divider.
pub(crate) fn draw_status_bar(target: &mut FrameBuffer565, rect: Rectangle, ink_mid_y: i32, content: &StatusBarContent) -> Result<(), Infallible> {
    // Title text starts directly on the left rule -- no shield mark
    // (pico-link-d9y: the Bitwarden-era brand glyph is deleted, not
    // replaced; see the design doc's section 5 for why nothing takes
    // its place). This is also what fixes the 12px title/body
    // misalignment (pico-link-nvj's D2): the title text and the
    // device name directly beneath it now share one left edge.
    let title_text_x = rect.top_left.x + TITLE_SIDE_MARGIN;

    // Right side, built right-to-left so the status dot and readout
    // can each be omitted independently: status dot first (rightmost),
    // then the readout to its left.
    let volume_text = content.volume_text();
    let mut right_cursor = rect.top_left.x + rect.size.width as i32 - TITLE_SIDE_MARGIN;

    if let Some(status) = content.status {
        let dot_color = match status {
            ChromeStatus::Success => palette::STATUS_SUCCESS,
            ChromeStatus::Error => palette::STATUS_ERROR,
            ChromeStatus::Neutral => palette::TEXT_SECONDARY,
        };
        let dot_center = Point::new(right_cursor - STATUS_DOT_DIAMETER as i32 / 2, ink_mid_y);
        Circle::with_center(dot_center, STATUS_DOT_DIAMETER)
            .into_styled(PrimitiveStyle::with_fill(dot_color))
            .draw(target)?;
        right_cursor -= STATUS_DOT_DIAMETER as i32 + TITLE_ELEMENT_GAP;
    }

    // Bluetooth glyph, immediately left of the status dot, per design
    // spec. `link` being `None` omits the glyph entirely, rather than
    // drawing it in some "definitely not connected" color: a widget
    // with no link-state opinion at all has nothing meaningful to
    // report here.
    if let Some(link_glyph) = content.link {
        right_cursor = draw_link_glyph(link_glyph, right_cursor, ink_mid_y, target);
    }

    // Volume, inboard of the link glyph/status dot and outboard of
    // the readout (design section 3: the fixed-width anchors stay
    // fixed; only this variable-width element floats). `helvB10`
    // (`font::title()`), `TEXT_PRIMARY` normally, `STATUS_WARNING`
    // when muted or at exactly 0% -- section 3's states table.
    // `None` (section 6) draws nothing and reserves no width.
    if let Some(text) = volume_text.as_deref() {
        let volume_color = if content.volume_warns() { palette::STATUS_WARNING } else { palette::TEXT_PRIMARY };
        let volume_font = font::title();
        let _ = volume_font.render_aligned(
            text,
            Point::new(right_cursor, ink_mid_y),
            VerticalPosition::Center,
            HorizontalAlignment::Right,
            FontColor::Transparent(volume_color),
            target,
        );
        right_cursor -= text_width(&volume_font, text) as i32 + TITLE_ELEMENT_GAP;
    }

    // Battery gauge, inboard of the volume (volume/BT never move);
    // 10 px gap from the volume, 6 px from a bare BT/dot cursor.
    // `None` draws nothing and reserves no width.
    if let Some(battery) = content.battery {
        let gap = if volume_text.is_some() { BATTERY_VOLUME_GAP - TITLE_ELEMENT_GAP } else { 0 };
        right_cursor = draw_battery_glyph(battery, right_cursor, gap, ink_mid_y, target)?;
    }

    let readout_font = font::title();
    if let Some(readout) = content.readout {
        let _ = readout_font.render_aligned(
            readout,
            Point::new(right_cursor, ink_mid_y),
            VerticalPosition::Center,
            HorizontalAlignment::Right,
            FontColor::Transparent(palette::TEXT_SECONDARY),
            target,
        );
        right_cursor -= text_width(&readout_font, readout) as i32 + TITLE_ELEMENT_GAP;
    }

    // The MIC chip, inboard-most so its arrival moves nothing else.
    if content.mic_live {
        right_cursor = draw_mic_chip(right_cursor, ink_mid_y, target)?;
    }

    // Left text: clipped to `[title_text_x, right_cursor)` so a long
    // title can never bleed into the readout/status dot — retiring the
    // old un-clipped single-blob title draw this bead's description
    // calls out.
    let title_clip_width = (right_cursor - title_text_x).max(0) as u32;
    let title_rect = Rectangle::new(
        Point::new(title_text_x, rect.top_left.y),
        Size::new(title_clip_width, rect.size.height),
    );
    if let Some(left) = content.left {
        let mut title_target = target.clipped(&title_rect);
        let _ = font::title().render_aligned(
            left,
            Point::new(title_text_x, ink_mid_y),
            VerticalPosition::Center,
            HorizontalAlignment::Left,
            FontColor::Transparent(content.left_color),
            &mut title_target,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> StatusBarContent<'static> {
        StatusBarContent {
            left: Some("T"),
            left_color: palette::TEXT_PRIMARY,
            readout: None,
            volume: None,
            battery: None,
            status: None,
            link: None,
            mic_live: false,
        }
    }

    #[test]
    fn key_folds_drawn_battery_not_raw_percent() {
        let k = |p: Option<u8>| status_bar_key(&StatusBarContent { battery: p.map(BatteryChrome::from_percent), ..content() });
        assert_eq!(k(Some(83)), k(Some(81)), "same fill px + tier must not repaint");
        assert_ne!(k(Some(83)), k(Some(75)), "fill px change repaints");
        assert_ne!(k(Some(21)), k(Some(20)), "tier change repaints");
        assert_ne!(k(None), k(Some(0)), "absent differs from empty");
    }

    #[test]
    fn key_follows_the_drawn_volume() {
        let k = |v: Option<(u8, bool)>| status_bar_key(&StatusBarContent { volume: v.map(|(percent, muted)| VolumeChrome { percent, muted }), ..content() });
        assert_ne!(k(Some((50, false))), k(Some((62, false))));
        assert_ne!(k(Some((0, false))), k(Some((0, true))), "0% and MUTE are different text");
        assert_ne!(k(None), k(Some((0, false))));
        assert_eq!(k(Some((50, true))), k(Some((62, true))), "muted draws MUTE whatever the percent");
    }

    #[test]
    fn key_folds_left_text_colour_and_mic() {
        let base = status_bar_key(&content());
        assert_ne!(base, status_bar_key(&StatusBarContent { left: None, ..content() }));
        assert_ne!(base, status_bar_key(&StatusBarContent { left_color: palette::TEXT_SECONDARY, ..content() }));
        assert_ne!(base, status_bar_key(&StatusBarContent { mic_live: true, ..content() }));
    }

    /// Bead pico-link-88xs: the key folds only the RESOLVED [`LinkGlyph`], so
    /// two resolutions to one glyph do not repaint and a real change does.
    #[test]
    fn key_follows_the_resolved_link_glyph() {
        let k = |l| status_bar_key(&StatusBarContent { link: Some(l), ..content() });
        assert_eq!(k(LinkGlyph::Live), k(LinkGlyph::Live));
        assert_ne!(k(LinkGlyph::Idle), k(LinkGlyph::Busy));
    }
}
