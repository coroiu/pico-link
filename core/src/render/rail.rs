//! The button rail: a labelled A/B/X/Y legend drawn along the chrome's
//! [`super::chrome::ChromeLayout::rail`] region on every screen, per
//! `.planning/design/2026-08-29-button-rail-edge-region.md`. Self-contained
//! — the only place slot geometry exists.

use alloc::string::String;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

pub use crate::panel::Button;
use crate::panel::PanelOrientation;

use super::canvas::Canvas;
use super::paint_key::{PaintKey, PaintPlan};
use super::text::{face, Anchor, Icon, Role};
use super::theme::ink;
use super::widget::Verb;

/// A single button's label state for the rail.
///
/// The `Option<ButtonLabel>` this is wrapped in on [`ButtonLabels`] and
/// [`super::widget::ChromeContribution`] is deliberate and must not be
/// flattened to `Option<String>`: `None` at the contribution level means
/// "no opinion, defer to the screen's static label", which is a distinct
/// third state from both variants here. See the design doc section 4's
/// three-row table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtonLabel {
    /// This button does nothing on this screen right now. A dot, no letter,
    /// no text — per design rule 2, an inert X/Y is how the four-button
    /// contract stays honest (a mispress on a dim button is always free).
    Inert,
    /// Live and labelled. Budget at most 5 characters — see
    /// [`draw_rail`]'s clipping discipline; every label in the design fits
    /// (`devs`, `link`, `set`, `back`, `why?`).
    Live(String),
}

/// The four buttons' resolved [`ButtonLabel`]s, keyed by logical
/// [`Button`] identity (not by physical slot position — [`draw_rail`]
/// looks each one up through [`PanelOrientation::slot_order`], which is
/// what makes a `PANEL` flip move the *label* with the button instead of
/// leaving it in a now-wrong slot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonLabels {
    pub a: ButtonLabel,
    pub b: ButtonLabel,
    pub x: ButtonLabel,
    pub y: ButtonLabel,
}

impl ButtonLabels {
    #[must_use]
    pub fn get(&self, button: Button) -> &ButtonLabel {
        match button {
            Button::A => &self.a,
            Button::B => &self.b,
            Button::X => &self.x,
            Button::Y => &self.y,
        }
    }
}

impl Default for ButtonLabels {
    fn default() -> Self {
        Self {
            a: ButtonLabel::Inert,
            b: ButtonLabel::Inert,
            x: ButtonLabel::Inert,
            y: ButtonLabel::Inert,
        }
    }
}

/// Letter glyph for a logical button, drawn in its ring while the
/// button is live.
const fn letter(button: Button) -> &'static str {
    match button {
        Button::A => "A",
        Button::B => "B",
        Button::X => "X",
        Button::Y => "Y",
    }
}

/// Only needs to differ between this module's keys.
const RAIL_PAINT_KEY_SEED: u64 = 2;

/// One region per slot, keyed by that slot's label, so a label change damages
/// its own rows and not the whole height of the rail. Slot geometry matches
/// [`draw_rail`]; the last slot takes the leftover rows.
#[must_use]
pub fn rail_paint_plan(rail: Rectangle, orientation: PanelOrientation, labels: &ButtonLabels) -> PaintPlan {
    let slot_order = orientation.slot_order();
    let slot_count = slot_order.len() as u32;
    let slot_height = rail.size.height / slot_count;
    let mut plan = PaintPlan::new(rail);
    for (i, &button) in (0..slot_count).zip(slot_order.iter()) {
        let rows = if i + 1 == slot_count { rail.size.height - i * slot_height } else { slot_height };
        #[allow(clippy::cast_possible_wrap)]
        let top = rail.top_left + Point::new(0, (i * slot_height) as i32);
        let key = PaintKey::of(RAIL_PAINT_KEY_SEED);
        let key = match labels.get(button) {
            ButtonLabel::Inert => key.fold(0),
            ButtonLabel::Live(text) => key.fold(1).fold_str(text),
        };
        plan.push(Rectangle::new(top, Size::new(rail.size.width, rows)), key);
    }
    plan
}

/// Draws the button rail into `rail` (a
/// [`super::chrome::ChromeLayout::rail`] rect, already cleared to the
/// ground), one slot per button in `orientation`'s physical top-to-bottom
/// [`PanelOrientation::slot_order`], each looked up in `labels` by logical
/// identity. A live button is a ringed letter over its verb; an inert one is
/// a dot. No boxes, no dividers.
///
/// Draws nothing if `rail` is zero-size or too short for four slots.
pub fn draw_rail(rail: Rectangle, orientation: PanelOrientation, labels: &ButtonLabels, target: &mut Canvas<'_>) {
    let slot_order = orientation.slot_order();
    let slot_height = rail.size.height / slot_order.len() as u32;
    if rail.size.width == 0 || slot_height == 0 {
        return;
    }
    let mid_x = rail.top_left.x + rail.size.width as i32 / 2;

    for (i, &button) in slot_order.iter().enumerate() {
        let slot_top = rail.top_left.y + (i as u32 * slot_height) as i32;
        let slot = Rectangle::new(Point::new(rail.top_left.x, slot_top), Size::new(rail.size.width, slot_height));
        let mid_y = slot_top + slot_height as i32 / 2;

        // Clipped to the slot: a long verb never bleeds into the content.
        target.with_clip(slot, |c| match labels.get(button) {
            ButtonLabel::Inert => c.icon(Icon::RailDot, Point::new(mid_x, mid_y - 6), Anchor::LeftBaseline, ink::text(ink::DOT)),
            ButtonLabel::Live(verb) => {
                let ring = Rectangle::new(Point::new(mid_x - 9, mid_y - 15), Size::new(18, 18));
                c.stroke_rrect(ring, 6 * 16, 16, ink::text(ink::RING));
                // Pillow's `mm` anchor: the odd half pixel goes left.
                let letter_face = face(Role::Label);
                let letter = letter(button);
                let at = Point::new(
                    mid_x - (letter_face.width(letter) as i32 + 1) / 2,
                    mid_y - 6 + (letter_face.ascent() - letter_face.descent() + 1).div_euclid(2),
                );
                letter_face.draw(c, letter, at, Anchor::LeftBaseline, ink::text(ink::LETTER));
                // "restart" is 33 of the rail's 34 px: centred, its last pixel lands one
                // column from the panel edge. Nudge it left (the content side has room).
                // Only this word: "cancel" is also 33 px but its scenes are out of scope here.
                let rail_face = face(Role::Rail);
                let nudge = i32::from(verb.as_str() == Verb::Restart.as_str() || verb.as_str() == Verb::TurnOn.as_str());
                rail_face.draw(c, verb, Point::new(mid_x - nudge, mid_y + 16), Anchor::CenterBaseline, ink::text(ink::SECONDARY));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::chrome::compute_chrome_for;
    use embedded_graphics::prelude::Size as EgSize;

    #[test]
    fn slot_rects_have_no_remainder_on_a_240x240_panel() {
        let chrome = compute_chrome_for(EgSize::new(240, 240), PanelOrientation::ButtonsRight);
        // 224 / 4 == 56 exactly -- the design's stated no-remainder split.
        assert_eq!(chrome.rail.size.height, 224);
        assert_eq!(chrome.rail.size.height / 4, 56);
    }
}
