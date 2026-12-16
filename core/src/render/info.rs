//! The info page (bead `pico-link-sxgt`, design
//! `.planning/design/2026-12-15-info-button.md`): Y on a settings row or picker
//! pushes a short, static explanation of the focused setting.
//!
//! Text lives in flash as `&'static` [`HelpText`]s. [`InfoView`] wraps it once
//! per width, draws whole lines only, and scrolls by one line if a page ever
//! overflows. Y or B closes it; A and X do nothing.

#![allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::convert::Infallible;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::input::NavIntent;

use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::list::ListItemKey;
use super::paint_key::{PaintKey, PaintPlan};
use super::rail::ButtonLabel;
use super::screen::Screen;
use super::text::{face, Anchor, Role};
use super::theme::{self, ink};
use super::widget::{Action, ChromeContribution, Widget};

/// The Y label while a row has text, and on the info page itself.
pub const INFO_LABEL: &str = "info";
const CLOSE_LABEL: &str = "close";

const INFO_PAINT_KEY_SEED: u64 = 91;

/// Blank rows above the first line and below the last.
const PAD_Y: u32 = 8;
/// Line pitch of a heading (Row face) and of a paragraph (Body face).
pub const HEADING_PITCH: u32 = 20;
pub const BODY_PITCH: u32 = 18;
/// Space between one block and the next.
pub const BLOCK_GAP: u32 = 8;
/// Text height a page may use: the 216 px content area less [`PAD_Y`] twice.
pub const HEIGHT_BUDGET: u32 = 200;

/// The text measure for a content area `width` wide: 182 px at 206 (240 panel),
/// 254 px at 286 (320 panel).
#[must_use]
pub const fn text_measure(width: u32) -> u32 {
    let margin = if width >= 250 { 16 } else { 12 };
    width.saturating_sub(2 * margin)
}

/// One block of an info page: an optional heading, then a paragraph.
#[derive(Debug, Clone, Copy)]
pub struct HelpBlock {
    /// An option name, spelled as in its picker row.
    pub heading: Option<&'static str>,
    pub body: &'static str,
    /// The picker options this block explains; opening the page from one of them
    /// scrolls to it.
    pub options: &'static [u64],
}

impl HelpBlock {
    /// A paragraph with no heading.
    #[must_use]
    pub const fn text(body: &'static str) -> Self {
        Self { heading: None, body, options: &[] }
    }

    /// A headed paragraph that is not tied to a picker option.
    #[must_use]
    pub const fn text_head(heading: &'static str, body: &'static str) -> Self {
        Self { heading: Some(heading), body, options: &[] }
    }

    /// A headed paragraph for the picker options `options`.
    #[must_use]
    pub const fn options(options: &'static [u64], heading: &'static str, body: &'static str) -> Self {
        Self { heading: Some(heading), body, options }
    }
}

/// An info page: its title and blocks.
#[derive(Debug)]
pub struct HelpText {
    pub title: &'static str,
    pub blocks: &'static [HelpBlock],
}

/// Which page a row opens, and the option to open it at.
#[derive(Debug, Clone, Copy)]
pub struct HelpRef {
    pub text: &'static HelpText,
    pub at: Option<u64>,
}

impl HelpRef {
    /// A page opened at its top, from a Settings-style row.
    #[must_use]
    pub const fn page(text: &'static HelpText) -> Self {
        Self { text, at: None }
    }

    /// A page opened at the block for picker option `key`.
    #[must_use]
    pub fn at_option(text: &'static HelpText, key: ListItemKey) -> Self {
        Self { text, at: Some(key.as_u64()) }
    }
}

/// What a list asks to learn which page its focused row opens.
pub type HelpLookup = fn(ListItemKey) -> Option<HelpRef>;

/// [`HelpLookup`] that may close over state.
pub type DynHelpLookup = alloc::rc::Rc<dyn Fn(ListItemKey) -> Option<HelpRef>>;

/// One wrapped line and where it sits.
#[derive(Debug)]
struct Line {
    text: String,
    heading: bool,
    /// Pixels from the top of the text block.
    y: u32,
    /// The picker options of the block this line starts (empty on later lines).
    starts_options: &'static [u64],
}

impl Line {
    fn pitch(&self) -> u32 {
        if self.heading {
            HEADING_PITCH
        } else {
            BODY_PITCH
        }
    }
}

/// A page wrapped to one measure.
#[derive(Debug)]
pub struct Layout {
    lines: Vec<Line>,
    /// Total height in pixels.
    height: u32,
}

impl Layout {
    /// Wraps `text` to `measure` pixels.
    #[must_use]
    pub fn new(text: &HelpText, measure: u32) -> Self {
        let heading_face = face(Role::Row);
        let body_face = face(Role::Body);
        let mut lines = Vec::new();
        let mut y = 0;
        for (i, block) in text.blocks.iter().enumerate() {
            if i > 0 {
                y += BLOCK_GAP;
            }
            let mut first = true;
            let mut push = |text: String, heading: bool, y: &mut u32| {
                let starts_options: &'static [u64] = if first { block.options } else { &[] };
                first = false;
                let line = Line { text, heading, y: *y, starts_options };
                *y += line.pitch();
                lines.push(line);
            };
            if let Some(heading) = block.heading {
                for line in heading_face.wrap(heading, measure, 2) {
                    push(line, true, &mut y);
                }
            }
            for line in body_face.wrap(block.body, measure, 64) {
                push(line, false, &mut y);
            }
        }
        Self { lines, height: y }
    }

    /// Number of wrapped lines (headings included).
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Total height of the wrapped page.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The last line index that can be the top line while the page still
    /// fills `avail` pixels.
    fn max_top(&self, avail: u32) -> usize {
        self.lines.iter().position(|line| self.height - line.y <= avail).unwrap_or(0)
    }

    /// How many whole lines fit from `top`.
    fn visible_from(&self, top: usize, avail: u32) -> usize {
        let Some(first) = self.lines.get(top) else { return 0 };
        self.lines[top..].iter().take_while(|line| line.y - first.y + line.pitch() <= avail).count()
    }
}

/// The wrapped height of `text` at a content area `width` wide.
#[must_use]
pub fn wrapped_height(text: &HelpText, width: u32) -> u32 {
    Layout::new(text, text_measure(width)).height()
}

/// The info page widget. See the module doc.
pub struct InfoView {
    text: &'static HelpText,
    /// Option to scroll to when the layout is first built.
    at: Cell<Option<u64>>,
    layout: RefCell<Option<(u32, Layout)>>,
    /// Index of the first drawn line.
    top: Cell<usize>,
    /// Pixels available to text, as of the last render.
    avail: Cell<u32>,
    /// Measure used by the last layout.
    measure: Cell<u32>,
}

impl InfoView {
    #[must_use]
    pub fn new(help: HelpRef) -> Self {
        Self {
            text: help.text,
            at: Cell::new(help.at),
            layout: RefCell::new(None),
            top: Cell::new(0),
            avail: Cell::new(HEIGHT_BUDGET),
            measure: Cell::new(text_measure(206)),
        }
    }

    /// Builds (or rebuilds, if the measure changed) the layout, applying the
    /// pending open-at option and clamping the scroll.
    fn ensure_layout(&self, measure: u32) {
        let mut slot = self.layout.borrow_mut();
        if slot.as_ref().map(|(m, _)| *m) != Some(measure) {
            *slot = Some((measure, Layout::new(self.text, measure)));
        }
        if let Some((_, layout)) = slot.as_ref() {
            if let Some(option) = self.at.take() {
                if let Some(index) = layout.lines.iter().position(|line| line.starts_options.contains(&option)) {
                    self.top.set(index);
                }
            }
            self.top.set(self.top.get().min(layout.max_top(self.avail.get())));
        }
    }

    fn scroll(&mut self, delta: i32) {
        self.ensure_layout(self.measure.get());
        let slot = self.layout.borrow();
        if let Some((_, layout)) = slot.as_ref() {
            let max = layout.max_top(self.avail.get()) as i32;
            self.top.set((self.top.get() as i32 + delta).clamp(0, max) as usize);
        }
    }
}

impl Widget for InfoView {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        constraints
    }

    fn is_focusable(&self) -> bool {
        true
    }

    // `activation` stays `None`: A has nothing to confirm on this page.

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        match intent {
            NavIntent::ShortcutY => return Action::PopView,
            NavIntent::Down | NavIntent::KnobCw => self.scroll(1),
            NavIntent::Up | NavIntent::KnobCcw => self.scroll(-1),
            NavIntent::JumpBy(n) => {
                let page = self.layout.borrow().as_ref().map_or(1, |(_, l)| l.visible_from(self.top.get(), self.avail.get()).max(2) as i32 - 1);
                self.scroll(page * i32::from(n.signum()));
            }
            NavIntent::Select | NavIntent::Back | NavIntent::Left | NavIntent::Right | NavIntent::ShortcutX => {}
        }
        Action::None
    }

    fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
        Some(ChromeContribution {
            x: Some(ButtonLabel::Inert),
            y: Some(ButtonLabel::Live(String::from(CLOSE_LABEL))),
            ..ChromeContribution::default()
        })
    }

    /// One region keyed by the scroll position. The layout is built here, so a
    /// first-frame open-at scroll is in the key `render` draws from.
    fn paint_plan(&self, area: Rectangle, _ctx: &RenderCtx) -> PaintPlan {
        self.avail.set(area.size.height.saturating_sub(2 * PAD_Y));
        let measure = text_measure(area.size.width);
        self.measure.set(measure);
        self.ensure_layout(measure);
        PaintPlan::whole(area, PaintKey::of(INFO_PAINT_KEY_SEED).fold_str(self.text.title).fold(self.top.get() as u64).fold(u64::from(measure)))
    }

    fn render(&self, area: Rectangle, _ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        let measure = text_measure(area.size.width);
        let avail = area.size.height.saturating_sub(2 * PAD_Y);
        self.measure.set(measure);
        self.avail.set(avail);
        self.ensure_layout(measure);
        let slot = self.layout.borrow();
        let Some((_, layout)) = slot.as_ref() else { return Ok(()) };
        let left = area.top_left.x + ((area.size.width - measure) / 2) as i32;
        let top = area.top_left.y + PAD_Y as i32;
        let first_y = layout.lines.get(self.top.get()).map_or(0, |line| line.y);
        target.with_clip(area, |c| {
            for line in layout.lines.iter().skip(self.top.get()) {
                let rel = line.y - first_y;
                if rel + line.pitch() > avail {
                    break;
                }
                let (line_face, ink_alpha) = if line.heading { (face(Role::Row), ink::PRIMARY) } else { (face(Role::Body), ink::SECONDARY) };
                let pad = (line.pitch() as i32 - (line_face.ascent() - line_face.descent())).div_euclid(2);
                let baseline = top + rel as i32 + pad + line_face.ascent();
                line_face.draw(c, &line.text, Point::new(left, baseline), Anchor::LeftBaseline, ink::text(ink_alpha));
            }
            if layout.height > avail {
                let track = Rectangle::new(Point::new(area.top_left.x + area.size.width as i32 - 6, top), Size::new(2, avail));
                let total = layout.height;
                let seen = layout.lines.get(self.top.get()).map_or(0, |l| l.y);
                let thumb = (avail * avail / total).max(12).min(avail);
                let thumb_top = (avail - thumb) * seen / (total - avail).max(1);
                theme::draw_scroll_indicator(c, track, thumb_top.min(avail - thumb), thumb);
            }
        });
        Ok(())
    }
}

/// The info page screen for `help`.
#[must_use]
pub fn build_info_screen(help: HelpRef) -> Screen {
    Screen::new(help.text.title, alloc::vec![alloc::boxed::Box::new(InfoView::new(help))])
}

/// What a list's Y press does for the focused row: its page, or nothing.
#[must_use]
pub fn open_info(help: Option<HelpRef>) -> Action {
    match help {
        Some(help) => Action::PushView(alloc::boxed::Box::new(move || build_info_screen(help))),
        None => Action::None,
    }
}

/// The Y rail contribution for a list: `info` while the focused row has text,
/// the inert dot otherwise.
#[must_use]
pub fn y_contribution(has_help: bool) -> ChromeContribution {
    let label = if has_help { ButtonLabel::Live(String::from(INFO_LABEL)) } else { ButtonLabel::Inert };
    ChromeContribution { y: Some(label), ..ChromeContribution::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Instant;
    use crate::render::FrameBuffer565;

    static LONG: HelpText = HelpText {
        title: "Long",
        blocks: &[
            HelpBlock::options(&[1], "One", "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta eta theta."),
            HelpBlock::options(&[2], "Two", "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta eta theta."),
            HelpBlock::options(&[3], "Three", "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta eta theta."),
        ],
    };

    fn ctx() -> RenderCtx {
        RenderCtx::at(Instant::from_micros(0))
    }

    /// Renders once so the view knows its area, as the navigator does.
    fn shown(help: HelpRef) -> InfoView {
        let view = InfoView::new(help);
        let area = Rectangle::new(Point::zero(), Size::new(206, 216));
        let _ = view.paint_plan(area, &ctx());
        let mut fb = FrameBuffer565::new(206, 216);
        Canvas::flat(&mut fb, |c| view.render(area, &ctx(), c)).unwrap();
        view
    }

    #[test]
    fn the_long_page_overflows_the_budget() {
        assert!(wrapped_height(&LONG, 206) > HEIGHT_BUDGET);
    }

    #[test]
    fn scrolling_clamps_at_both_ends() {
        let mut view = shown(HelpRef::page(&LONG));
        assert_eq!(view.top.get(), 0);
        view.on_intent(NavIntent::Up);
        assert_eq!(view.top.get(), 0, "no scroll above the first line");
        for _ in 0..200 {
            view.on_intent(NavIntent::Down);
        }
        let last = view.top.get();
        {
            let slot = view.layout.borrow();
            let layout = &slot.as_ref().unwrap().1;
            assert_eq!(last, layout.max_top(HEIGHT_BUDGET), "stops where the last line is on screen");
            assert!(layout.height - layout.lines[last].y <= HEIGHT_BUDGET, "the page ends flush with the bottom");
        }
        view.on_intent(NavIntent::KnobCw);
        assert_eq!(view.top.get(), last, "no scroll past the end");
        view.on_intent(NavIntent::KnobCcw);
        assert_eq!(view.top.get(), last - 1);
    }

    #[test]
    fn jump_by_scrolls_a_page_less_one_line() {
        let mut view = shown(HelpRef::page(&LONG));
        view.on_intent(NavIntent::JumpBy(1));
        let visible = {
            let slot = view.layout.borrow();
            slot.as_ref().unwrap().1.visible_from(0, HEIGHT_BUDGET)
        };
        assert_eq!(view.top.get(), visible - 1);
        view.on_intent(NavIntent::JumpBy(-1));
        assert_eq!(view.top.get(), 0);
    }

    #[test]
    fn opening_from_a_picker_option_starts_at_its_heading() {
        let view = shown(HelpRef { text: &LONG, at: Some(2) });
        let slot = view.layout.borrow();
        let layout = &slot.as_ref().unwrap().1;
        let top = &layout.lines[view.top.get()];
        // Block two's heading, unless the clamp pulled the page up to stay flush with the bottom.
        let max = layout.max_top(HEIGHT_BUDGET);
        let two = layout.lines.iter().position(|l| l.starts_options.contains(&2)).unwrap();
        assert_eq!(view.top.get(), two.min(max));
        assert!(top.y > 0);
    }

    #[test]
    fn a_page_that_fits_ignores_scrolling() {
        static SHORT: HelpText = HelpText { title: "Short", blocks: &[HelpBlock::text("Hello there.")] };
        let mut view = shown(HelpRef::page(&SHORT));
        view.on_intent(NavIntent::Down);
        view.on_intent(NavIntent::JumpBy(3));
        assert_eq!(view.top.get(), 0);
    }

    #[test]
    fn y_pops_and_a_does_not() {
        let mut view = shown(HelpRef::page(&LONG));
        assert!(matches!(view.on_intent(NavIntent::ShortcutY), Action::PopView));
        assert!(matches!(view.on_intent(NavIntent::Select), Action::None));
        assert!(view.activation().is_none());
    }

    /// The scroll thumb is drawn only when the page overflows, and 2 px wide
    /// inside the right margin.
    #[test]
    fn the_thumb_shows_only_on_overflow() {
        use embedded_graphics::pixelcolor::Rgb565;
        static SHORT: HelpText = HelpText { title: "Short", blocks: &[HelpBlock::text("Hello there.")] };
        let lit = |help: HelpRef| {
            let view = shown(help);
            let area = Rectangle::new(Point::zero(), Size::new(206, 216));
            let mut fb = FrameBuffer565::new(206, 216);
            Canvas::flat(&mut fb, |c| view.render(area, &ctx(), c)).unwrap();
            let blank = Rgb565::new(0, 0, 0);
            (0..216).filter(|&y| fb.pixel(Point::new(200, y)) != blank || fb.pixel(Point::new(201, y)) != blank).count()
        };
        assert_eq!(lit(HelpRef::page(&SHORT)), 0);
        assert!(lit(HelpRef::page(&LONG)) > 100);
    }
}
