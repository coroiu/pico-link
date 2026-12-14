//! The status line (design `.planning/design/2026-12-08-field-impl.md`
//! section 7): the 24 rows above a screen's content. No fill and no divider:
//! it sits on the ground, which the caller has cleared.
//!
//! Two forms. With a [`LinkGlyph`] it is Home's: the Bluetooth rune and the
//! device name. Without, it is a screen's: an optional chevron and crumb,
//! then the title. The right-hand elements are the same for both.

use alloc::string::String;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::canvas::Canvas;
use super::paint::Paint;
use super::paint_key::PaintKey;
use super::text::{face, Anchor, Icon, Role};
use super::theme::ink;
use super::widget::{BatteryChrome, BatteryTier, ChromeStatus, LinkGlyph, VolumeChrome};

/// Baseline of every text, in rows from the line's top.
const BASELINE: i32 = 17;
/// Left edge of the rune or the crumb's chevron.
const LEFT: i32 = 14;
/// Left edge of Home's device name.
const NAME_X: i32 = 30;
/// Margin from the right edge.
const RIGHT: i32 = 12;
/// Gap between the right-hand cluster and what is left of it.
const GAP: i32 = 8;
/// The narrowest line that carries the `VOL` label (the 320 px panel).
const VOL_LABEL_MIN_WIDTH: u32 = 260;
/// A crumb that does not fit whole is cut only if it keeps this much;
/// otherwise it is dropped, leaving its chevron.
const CRUMB_MIN_WIDTH: i32 = 64;
/// MIC chip footprint.
const MIC_CHIP: Size = Size::new(30, 13);
/// Battery icon width, nub included.
const BATTERY_WIDTH: i32 = 21;

/// Everything the status line draws. Each `None` draws nothing and reserves
/// no width.
pub(crate) struct StatusBarContent<'a> {
    pub title: &'a str,
    /// The title of the screen below, unless that is Home. Screen form only.
    pub crumb: Option<&'a str>,
    pub readout: Option<&'a str>,
    pub volume: Option<VolumeChrome>,
    pub battery: Option<BatteryChrome>,
    pub status: Option<ChromeStatus>,
    /// `Some` selects Home's form.
    pub link: Option<LinkGlyph>,
    pub mic_live: bool,
}

impl StatusBarContent<'_> {
    /// `MUTE` when muted, otherwise the percent.
    fn volume_text(&self) -> Option<String> {
        self.volume.map(|v| if v.muted { String::from("MUTE") } else { alloc::format!("{}", v.percent) })
    }

    /// Whether the volume draws in the warning colour: muted or exactly 0%.
    fn volume_warns(&self) -> bool {
        self.volume.is_some_and(|v| v.muted || v.percent == 0)
    }
}

const STATUS_BAR_PAINT_KEY_SEED: u64 = 1;

/// The status line's paint key: what [`draw_status_bar`] reads, and only
/// that. The warning colour follows from the volume text, and the accent from
/// the backdrop, whose change repaints everything.
pub(crate) fn status_bar_key(content: &StatusBarContent) -> PaintKey {
    let home = content.link.is_some();
    let key = PaintKey::of(STATUS_BAR_PAINT_KEY_SEED).fold_str(content.title);
    // Home's form draws no crumb.
    let key = key.fold_opt_str(content.crumb.filter(|_| !home));
    let key = key.fold_opt_str(content.readout);
    let key = key.fold_opt_str(content.volume_text().as_deref());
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
    let key = key.fold(match content.link {
        None => 0,
        Some(LinkGlyph::Idle) => 1,
        Some(LinkGlyph::Busy) => 2,
        Some(LinkGlyph::Live) => 3,
    });
    key.fold(u64::from(content.mic_live))
}

/// The MIC chip with its left edge at `left`, in the strip starting at row `top`.
pub(super) fn draw_mic_chip(c: &mut Canvas<'_>, left: i32, top: i32) {
    let chip = Rectangle::new(Point::new(left, top + 6), MIC_CHIP);
    c.fill_rrect(chip, 3 * 16, Paint::Ink(ink::of(ink::ERR, ink::PRIMARY)));
    let centre = Point::new(left + MIC_CHIP.width as i32 / 2, top + 16);
    face(Role::Micro).draw(c, "MIC", centre, Anchor::CenterBaseline, ink::of(ink::ON_ERR, ink::PRIMARY));
}

/// The chip's left edge when it sits at the right margin of a strip `width`
/// wide: where it goes while a toast has replaced the rest of the line.
pub(super) fn mic_chip_margin_left(width: u32) -> i32 {
    width as i32 - RIGHT - MIC_CHIP.width as i32
}

/// The right-hand cluster, laid out right to left from `x`. Returns the
/// right limit left for the title.
fn draw_right(c: &mut Canvas<'_>, rect: Rectangle, content: &StatusBarContent) -> i32 {
    let top = rect.top_left.y;
    let baseline = top + BASELINE;
    let mut x = rect.top_left.x + rect.size.width as i32 - RIGHT;

    if let Some(status) = content.status {
        let colour = match status {
            ChromeStatus::Success => ink::of(ink::OK, ink::PRIMARY),
            ChromeStatus::Error => ink::of(ink::ERR, ink::PRIMARY),
            ChromeStatus::Neutral => ink::text(ink::SECONDARY),
        };
        c.fill_rrect(Rectangle::new(Point::new(x - 6, top + 9), Size::new(6, 6)), 3 * 16, Paint::Ink(colour));
        x -= 6 + GAP;
    }

    if let Some(text) = content.volume_text() {
        let colour = if content.volume_warns() { ink::of(ink::WARN, ink::PRIMARY) } else { ink::text(ink::VOLUME) };
        let muted = content.volume.is_some_and(|v| v.muted);
        let value = face(Role::MetaStrong).draw(c, &text, Point::new(x, baseline), Anchor::RightBaseline, colour);
        x -= value as i32;
        if !muted && rect.size.width >= VOL_LABEL_MIN_WIDTH {
            x -= 4;
            let label = face(Role::Micro).draw(c, "VOL", Point::new(x, baseline), Anchor::RightBaseline, ink::text(ink::HINT));
            x -= label as i32;
        }
        x -= 10;
    }

    if let Some(battery) = content.battery {
        let colour = match battery.tier {
            BatteryTier::Normal => ink::text(ink::SECONDARY),
            BatteryTier::Low => ink::of(ink::WARN, ink::PRIMARY),
            BatteryTier::Critical => ink::of(ink::ERR, ink::PRIMARY),
        };
        let left = x - BATTERY_WIDTH;
        c.icon(Icon::Battery, Point::new(left, top + 7), Anchor::LeftBaseline, colour);
        // The chrome's fill is in tenths; the well is 15 px.
        let fill = match u32::from(battery.fill_px) {
            0 => 0,
            tenths => (tenths * 15 / 10).max(2),
        };
        c.fill_rrect(Rectangle::new(Point::new(left + 2, top + 9), Size::new(fill, 6)), 16, Paint::Ink(colour));
        x = left - GAP;
    }

    if let Some(readout) = content.readout {
        let width = face(Role::Caption).draw(c, readout, Point::new(x, baseline), Anchor::RightBaseline, ink::text(ink::HALF));
        x -= width as i32 + GAP;
    }

    // The MIC chip, inboard-most so its arrival moves nothing else.
    if content.mic_live {
        let left = x - MIC_CHIP.width as i32;
        draw_mic_chip(c, left, top);
        x = left - GAP;
    }
    x
}

/// Whether the chevron (and the crumb after it) stays. It goes only when it
/// alone would cut a title that fits without it: `room_bare` is the room
/// without the chevron, `room_with` the room with its 10 px.
fn chevron_kept(title_width: u32, room_bare: u32, room_with: u32) -> bool {
    title_width <= room_with || title_width > room_bare
}

/// Draws the status line into `rect`.
pub(crate) fn draw_status_bar(c: &mut Canvas<'_>, rect: Rectangle, content: &StatusBarContent) {
    let limit = draw_right(c, rect, content);
    let (left, top) = (rect.top_left.x, rect.top_left.y);
    let baseline = top + BASELINE;
    let room = |x: i32| (limit - x).max(0) as u32;
    let draw = |c: &mut Canvas<'_>, role: Role, text: &str, x: i32, alpha: u8| {
        let f = face(role);
        let text = f.ellipsize(text, room(x));
        f.draw(c, &text, Point::new(x, baseline), Anchor::LeftBaseline, ink::text(alpha));
    };

    // A lone ellipsis wider than its room must not reach the cluster.
    let clip = Rectangle::new(rect.top_left, Size::new((limit - left).max(0) as u32, rect.size.height));
    c.with_clip(clip, |c| {
        if let Some(link) = content.link {
            let (rune, alpha) = match link {
                LinkGlyph::Live => (ink::of(c.accent(), ink::PRIMARY), ink::STRONG),
                LinkGlyph::Busy => (ink::of(ink::WARN, ink::PRIMARY), ink::HALF),
                LinkGlyph::Idle => (ink::text(ink::TERTIARY), ink::HALF),
            };
            c.icon(Icon::BtRune, Point::new(left + LEFT, top + 6), Anchor::LeftBaseline, rune);
            draw(c, Role::Meta, content.title, left + NAME_X, alpha);
            return;
        }

        let mut x = left + LEFT;
        // The chevron goes before it would cut a title that fits without it.
        let title_width = face(Role::MetaStrong).width(content.title);
        let crumb = content.crumb.filter(|_| chevron_kept(title_width, room(x), room(x + 10)));
        if let Some(crumb) = crumb {
            // The mock points it left from x+4; the icon's origin is its left edge.
            c.icon(Icon::ChevronLeft9, Point::new(x - 1, top + 8), Anchor::LeftBaseline, ink::text(ink::HALF));
            x += 10;
            // The title comes first: the crumb gets what it leaves.
            let meta = face(Role::Meta);
            let budget = limit - x - 16 - face(Role::MetaStrong).width(content.title) as i32;
            if budget >= CRUMB_MIN_WIDTH.min(meta.width(crumb) as i32) {
                let crumb = meta.ellipsize(crumb, budget as u32);
                x += meta.draw(c, &crumb, Point::new(x, baseline), Anchor::LeftBaseline, ink::text(ink::HALF)) as i32 + 6;
                meta.draw(c, "/", Point::new(x, baseline), Anchor::LeftBaseline, ink::text(ink::SEPARATOR));
                x += 10;
            }
        }
        draw(c, Role::MetaStrong, content.title, x, ink::PRIMARY);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> StatusBarContent<'static> {
        StatusBarContent { title: "T", crumb: None, readout: None, volume: None, battery: None, status: None, link: None, mic_live: false }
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
        assert_ne!(k(Some((0, false))), k(Some((0, true))), "0 and MUTE are different text");
        assert_ne!(k(None), k(Some((0, false))));
        assert_eq!(k(Some((50, true))), k(Some((62, true))), "muted draws MUTE whatever the percent");
    }

    #[test]
    fn key_folds_title_crumb_and_mic() {
        let base = status_bar_key(&content());
        assert_ne!(base, status_bar_key(&StatusBarContent { title: "U", ..content() }));
        assert_ne!(base, status_bar_key(&StatusBarContent { crumb: Some("Settings"), ..content() }));
        assert_ne!(base, status_bar_key(&StatusBarContent { mic_live: true, ..content() }));
        // Home's form draws no crumb, so it folds none.
        let home = |crumb| status_bar_key(&StatusBarContent { crumb, link: Some(LinkGlyph::Live), ..content() });
        assert_eq!(home(None), home(Some("Settings")));
    }

    #[test]
    fn chevron_drops_only_when_it_alone_would_cut_the_title() {
        // Fits with the chevron's 10 px: kept.
        assert!(chevron_kept(80, 100, 90));
        // Fits bare but not with the chevron: dropped.
        assert!(!chevron_kept(95, 100, 90));
        // Exactly fits bare: dropped; exactly fits with the chevron: kept.
        assert!(!chevron_kept(100, 100, 90));
        assert!(chevron_kept(90, 100, 90));
        // Too wide either way: the title is cut regardless, so keep it.
        assert!(chevron_kept(120, 100, 90));
    }

    #[test]
    fn key_follows_the_resolved_link_glyph() {
        let k = |l| status_bar_key(&StatusBarContent { link: Some(l), ..content() });
        assert_eq!(k(LinkGlyph::Live), k(LinkGlyph::Live));
        assert_ne!(k(LinkGlyph::Idle), k(LinkGlyph::Busy));
    }
}
