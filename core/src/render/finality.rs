//! Row finality (bead `pico-link-cdej`; design
//! `.planning/design/2026-12-10-row-finality.md`): the contract by which a
//! frame says "no row above `y` is written again this frame".
//!
//! [`Canvas::release`](super::canvas::Canvas::release) publishes the
//! watermark to a [`RowSink`] and raises a floor in the canvas clip, so a
//! paint-order mistake becomes a dropped draw (a golden failure on the host)
//! rather than a race on the device. Platform-free: the sink is a trait the
//! firmware side implements later.

use super::damage::Damage;

/// What a consumer is told once per frame with damage, before any release.
pub struct FrameOpen<'a> {
    /// Sorted, disjoint, full-width bands the frame repaints.
    pub damage: &'a Damage,
    /// What a consumer needs to compose rows once they are released; `None`
    /// when the frame has nothing for the blit-time compositor (565 panels,
    /// frames without a field, album frames). Filled by `App`, never by a
    /// screen.
    #[cfg(any(test, feature = "chase"))]
    pub compose: Option<&'a ComposeFrame<'a>>,
}

/// The compose description of a frame, decided before the frame renders
/// (design R4): the compositor and where the framebuffer rows live. The
/// framebuffer is a raw pointer because the renderer holds `&mut` to it while
/// the consumer reads released rows; reading only rows below the watermark is
/// the consumer's contract.
#[cfg(any(test, feature = "chase"))]
pub struct ComposeFrame<'a> {
    pub compositor: super::backdrop::Compositor<'a>,
    pub fb: *const u16,
    pub fb_len: usize,
    pub width: u32,
}

/// Forwards `open` with the compose description attached.
#[cfg(any(test, feature = "chase"))]
pub(crate) struct WithCompose<'a, 'b> {
    pub inner: &'a mut dyn RowSink,
    pub compose: &'a ComposeFrame<'b>,
}

#[cfg(any(test, feature = "chase"))]
impl RowSink for WithCompose<'_, '_> {
    fn open(&mut self, frame: &FrameOpen<'_>) {
        self.inner.open(&FrameOpen { damage: frame.damage, compose: Some(self.compose) });
    }
    fn release(&mut self, y: u16) {
        self.inner.release(y);
    }
}

/// Receives one frame's row-finality events on the rendering thread.
pub trait RowSink {
    /// Once per frame with damage, before the first [`Self::release`].
    fn open(&mut self, frame: &FrameOpen<'_>);
    /// No row above `y` (rows `0..y`) is written again this frame.
    /// Non-decreasing; the last call of every frame is `release(height)`.
    fn release(&mut self, y: u16);
}

/// The default sink: ignores everything, so every path behaves as before.
pub struct NullSink;

impl RowSink for NullSink {
    fn open(&mut self, _frame: &FrameOpen<'_>) {}
    fn release(&mut self, _y: u16) {}
}

/// Test-only instruments: paint-order switches, floor enforcement switch and
/// the watermark watch that checks no row below a release changes.
#[cfg(test)]
pub(crate) mod probe {
    use alloc::vec::Vec;
    use core::cell::{Cell, RefCell};

    /// Which order [`super::super::screen::Screen`] paints the navigator frame.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Order {
        /// clear, rail, strip, release(24), widgets.
        New,
        /// The order before F3a: clear, strip, widgets, rail; no early release.
        Old,
        /// Mutation: strip painted after `release(24)`.
        StripAfterRelease,
        /// Mutation: releases 24 before the strip and the rail are painted.
        ReleaseTooEarly,
    }

    thread_local! {
        pub static ORDER: Cell<Order> = const { Cell::new(Order::New) };
        /// When false, `release` publishes but does not raise the floor.
        pub static SLOT_RELEASE: Cell<bool> = const { Cell::new(true) };
        pub static ENFORCE: Cell<bool> = const { Cell::new(true) };
        static WATCH: RefCell<Watch> = const { RefCell::new(Watch { snap: Vec::new(), floor: 0, width: 0, violations: Vec::new() }) };
    }

    struct Watch {
        snap: Vec<u16>,
        floor: usize,
        width: usize,
        violations: Vec<(usize, usize)>,
    }

    pub fn set_order(o: Order) {
        ORDER.with(|c| c.set(o));
    }
    pub fn order() -> Order {
        ORDER.with(Cell::get)
    }
    /// False: lists and field lists paint as before F4a (no per-slot
    /// release, track after the rows), the reference for pixel identity.
    pub fn slot_release() -> bool {
        SLOT_RELEASE.with(Cell::get)
    }
    pub fn enforce() -> bool {
        ENFORCE.with(Cell::get)
    }

    /// Starts watching a new frame.
    pub fn watch_reset() {
        WATCH.with(|w| *w.borrow_mut() = Watch { snap: Vec::new(), floor: 0, width: 0, violations: Vec::new() });
    }

    /// Checks rows `0..floor` still equal the snapshot taken at the last
    /// release (a write below the watermark), records `(release_y, row)` of
    /// the first changed row, then snapshots rows `0..y`.
    pub fn watch_release(px: &[u16], width: usize, y: usize) {
        WATCH.with(|w| {
            let mut w = w.borrow_mut();
            if w.width != width {
                w.floor = 0;
            }
            w.width = width;
            watch_check(&mut w, px);
            w.snap = px[..y * width].to_vec();
            w.floor = y;
        });
    }

    /// Final check at the end of the frame.
    pub fn watch_close(px: &[u16]) {
        WATCH.with(|w| watch_check(&mut w.borrow_mut(), px));
    }

    fn watch_check(w: &mut Watch, px: &[u16]) {
        let n = w.floor * w.width;
        // A watch left over from another panel size on this thread: nothing to check.
        if w.floor == 0 || w.width == 0 || n > px.len() {
            return;
        }
        if let Some(i) = px[..n].iter().zip(&w.snap).position(|(a, b)| a != b) {
            let (floor, row) = (w.floor, i / w.width);
            w.violations.push((floor, row));
        }
    }

    /// `(watermark, row)` of every write found below a watermark.
    pub fn violations() -> Vec<(usize, usize)> {
        WATCH.with(|w| w.borrow().violations.clone())
    }
}
