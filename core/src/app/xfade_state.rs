//! When a Cover transition is prepared, runs and ends (bead
//! `pico-link-u4vc.8`; design
//! `.planning/design/2026-12-13-cover-transition.md` sections 4.4 and 6).
//! The pixels are [`crate::render::cover_xfade`]'s.
//!
//! The old cover is never read back: its art-only frame (Split: its art tile) was pre-composed into a
//! slot while it was on screen (`PrepOnly`, or as the previous transition's new
//! slot). Every way out of `Running` goes through [`App::xfade_finish`], which
//! marks the app dirty, so the frame after a transition is an ordinary full
//! repaint.

use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::app::App;
use crate::render::art_layer::{ArtLayer, ArtPixels, ArtPlacement};
use crate::render::cover_xfade::{self, XfadeParams, XfadeSlots, DURATION_US};
use crate::render::idle_view::IdleArt;
use crate::render::stage_dma;

/// What [`App::xfade_prepare`] is wanted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XfadeArm {
    /// Pre-compose the new cover, then animate to it.
    Start,
    /// Pre-compose the cover just shown, for the next change.
    PrepOnly,
}

/// Why the last transition ended. The values are part of the FFI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum XfadeEnd {
    #[default]
    None = 0,
    End = 1,
    Input = 2,
    View = 3,
    Power = 4,
    BlitFail = 5,
    PrepFail = 6,
    Toggle = 7,
    NewArt = 8,
}

/// Snapshot for logging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XfadeInfo {
    /// 0 idle, 1 armed, 2 running.
    pub phase: u8,
    pub last_reason: XfadeEnd,
    /// Frames stepped by the current or last transition.
    pub frames: u16,
    /// Time into the current or last transition.
    pub elapsed_us: u32,
    pub p_q15: u16,
    pub dxo: u8,
    /// Slot holding the displayed cover.
    pub cur_slot: Option<u8>,
}

/// Which art, placed how, a slot holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SlotTag {
    generation: u32,
    placement: ArtPlacement,
}

#[derive(Debug, Clone, Copy)]
enum Phase {
    Idle,
    Armed { kind: XfadeArm, new_idx: u8, tag: SlotTag },
    Running { t0_us: Option<u64>, old_idx: u8, new_idx: u8, tag: SlotTag, params: XfadeParams, due: bool },
}

pub(super) struct XfadeState {
    slots: Option<XfadeSlots>,
    /// SRAM row buffer: prep composes in it, frames copy a slot row through it
    /// when the DMA prefetch is off.
    scratch: RefCell<Vec<u32>>,
    /// Debug-remote override for A/B measurement; the transition is otherwise
    /// on wherever the slots are installed. RAM-only.
    off: bool,
    /// Slot holding the art-only frame of the displayed Cover art.
    cur: Option<(u8, SlotTag)>,
    /// Art generation of the last rendered eligible Cover frame.
    last_cover_gen: Option<u32>,
    /// Prep failed for this tag: never re-arm it.
    failed: Option<SlotTag>,
    /// `(old, new)` slots and placement of the last transition, for the debug
    /// final frame.
    last_pair: Option<(u8, u8, ArtPlacement)>,
    phase: Phase,
    last_reason: XfadeEnd,
    frames: u16,
    elapsed_us: u32,
    last_params: (u16, u8),
}

impl XfadeState {
    pub(super) fn new() -> Self {
        Self {
            slots: None,
            scratch: RefCell::new(Vec::new()),
            off: false,
            cur: None,
            last_cover_gen: None,
            failed: None,
            last_pair: None,
            phase: Phase::Idle,
            last_reason: XfadeEnd::None,
            frames: 0,
            elapsed_us: 0,
            last_params: (0, 0),
        }
    }

    /// Ends a running transition; true if there was one.
    fn end(&mut self, reason: XfadeEnd) -> bool {
        let Phase::Running { old_idx, new_idx, tag, .. } = self.phase else { return false };
        self.cur = Some((new_idx, tag));
        self.last_pair = Some((old_idx, new_idx, tag.placement));
        self.phase = Phase::Idle;
        self.last_reason = reason;
        true
    }

    fn disarm(&mut self) {
        if matches!(self.phase, Phase::Armed { .. }) {
            self.phase = Phase::Idle;
        }
    }
}

impl App {
    /// Installs the slot region (`6 * width * height` bytes, 4-aligned), which
    /// turns the transition on. False if the region does not fit.
    pub fn xfade_install(&mut self, region: &'static mut [u8]) -> bool {
        let (w, h) = (self.framebuffer.width(), self.framebuffer.height());
        let Some(slots) = XfadeSlots::new(region, w, h) else { return false };
        *self.xfade.scratch.borrow_mut() = vec![0; slots.scratch_words()];
        self.xfade.slots = Some(slots);
        true
    }

    /// Whether the transition is on: slots installed and not overridden off.
    #[must_use]
    pub fn debug_xfade(&self) -> bool {
        self.xfade.slots.is_some() && !self.xfade.off
    }

    /// The debug-remote override; `false` disables the transition until reboot.
    pub fn set_debug_xfade(&mut self, on: bool) {
        self.xfade.off = !on;
        self.xfade_sync_toggle();
    }

    /// Applies an override that went Off: ends any transition, forgets the slots.
    fn xfade_sync_toggle(&mut self) {
        if self.debug_xfade() {
            return;
        }
        self.xfade_finish(XfadeEnd::Toggle);
        self.xfade.phase = Phase::Idle;
        self.xfade.cur = None;
        self.xfade.failed = None;
        self.xfade.last_cover_gen = None;
    }

    /// Ends a running transition and repaints in full. No-op otherwise.
    pub(super) fn xfade_finish(&mut self, reason: XfadeEnd) {
        if self.xfade.end(reason) {
            self.mark_dirty();
        }
    }

    /// The panel blit of a transition frame failed.
    pub fn xfade_cancel(&mut self) {
        self.xfade_finish(XfadeEnd::BlitFail);
    }

    /// The display left full power.
    pub fn xfade_power_lost(&mut self) {
        self.xfade_finish(XfadeEnd::Power);
    }

    /// A frame that is not the idle view is about to render.
    pub(super) fn xfade_leave(&mut self) {
        self.xfade_finish(XfadeEnd::View);
        self.xfade.disarm();
        self.xfade.last_cover_gen = None;
    }

    /// The tag of the frame being rendered if it is a transition candidate:
    /// while enabled, a keyed art frame that is either full-panel square
    /// (Cover) or the Split tile with 8-bit art.
    fn xfade_eligible(&self, art: Option<&IdleArt<'_>>) -> Option<SlotTag> {
        if !self.debug_xfade() {
            return None;
        }
        let (w, h) = self.xfade.slots.as_ref()?.size();
        let placement = *self.art_placement()?;
        let art = art?;
        let tile = cover_xfade::is_tile(&placement, w, h) && matches!(art.pixels, ArtPixels::Rgb888(_));
        let fits = (cover_xfade::is_cover(&placement, w, h) || tile) && (u32::from(art.w), u32::from(art.h)) == placement.size();
        fits.then_some(SlotTag { generation: art.generation, placement })
    }

    /// Called by the idle view's render once its placement and art are known,
    /// before it paints (a transition ended here still repaints this frame).
    pub(super) fn xfade_evaluate(&mut self, art: Option<&IdleArt<'_>>) {
        let tag = self.xfade_eligible(art);
        if let Phase::Running { tag: running, .. } = self.xfade.phase {
            if tag == Some(running) {
                return;
            }
            let new_art = tag.is_some_and(|t| t.placement == running.placement);
            self.xfade_finish(if new_art { XfadeEnd::NewArt } else { XfadeEnd::View });
        }
        let x = &mut self.xfade;
        x.disarm();
        if let Some(tag) = tag {
            let held = x.cur.is_some_and(|(_, c)| c == tag);
            if !held && x.failed != Some(tag) {
                let (kind, new_idx) = match x.cur {
                    Some((i, c)) if c.placement == tag.placement && x.last_cover_gen == Some(c.generation) && c.generation != tag.generation => {
                        (XfadeArm::Start, 1 - i)
                    }
                    cur => (XfadeArm::PrepOnly, cur.map_or(0, |(i, _)| 1 - i)),
                };
                x.phase = Phase::Armed { kind, new_idx, tag };
            }
        }
        x.last_cover_gen = tag.map(|t| t.generation);
    }

    /// What [`Self::xfade_prepare`] is wanted for, if anything.
    #[must_use]
    pub fn xfade_armed(&self) -> Option<XfadeArm> {
        match self.xfade.phase {
            Phase::Armed { kind, .. } => Some(kind),
            _ => None,
        }
    }

    /// Pre-composes the armed art into its slot and, for `Start`, begins the
    /// transition (its clock starts at the first [`Self::xfade_step`]). `art`
    /// must be the image the arming frame was rendered with. False if nothing
    /// was armed or the art is not that image.
    pub fn xfade_prepare(&mut self, art: Option<IdleArt<'_>>) -> bool {
        let Phase::Armed { kind, new_idx, tag } = self.xfade.phase else { return false };
        stage_dma::invalidate();
        let art = art.filter(|a| a.generation == tag.generation);
        let layer = art.and_then(|a| ArtLayer::new(tag.placement, &a).map(|l| (l, a.pixels)));
        let x = &mut self.xfade;
        let (Some((layer, pixels)), Some(slots)) = (layer, x.slots.as_mut()) else {
            x.failed = Some(tag);
            x.cur = None;
            x.phase = Phase::Idle;
            x.last_reason = XfadeEnd::PrepFail;
            return false;
        };
        let (w, h) = slots.size();
        match pixels {
            ArtPixels::Rgb888(px) if cover_xfade::is_tile(&tag.placement, w, h) => {
                cover_xfade::prep_tile(px, &tag.placement, slots, usize::from(new_idx), x.scratch.get_mut());
            }
            _ => cover_xfade::prep_slot(&layer, slots, usize::from(new_idx), x.scratch.get_mut()),
        }
        stage_dma::invalidate();
        if let (XfadeArm::Start, Some((old_idx, _))) = (kind, x.cur) {
            let params = cover_xfade::params(0, old_idx, new_idx);
            x.phase = Phase::Running { t0_us: None, old_idx, new_idx, tag, params, due: false };
            x.frames = 0;
            x.elapsed_us = 0;
            x.last_params = (0, 0);
        } else {
            x.cur = Some((new_idx, tag));
            x.phase = Phase::Idle;
        }
        true
    }

    /// Advances a running transition to `now_us`; true when a frame is due.
    /// The one past the end finishes it instead (full repaint).
    pub fn xfade_step(&mut self, now_us: u64) -> bool {
        let x = &mut self.xfade;
        let Phase::Running { t0_us, old_idx, new_idx, params, due, .. } = &mut x.phase else { return false };
        let elapsed = now_us.saturating_sub(*t0_us.get_or_insert(now_us));
        x.elapsed_us = u32::try_from(elapsed).unwrap_or(u32::MAX);
        if elapsed >= u64::from(DURATION_US) {
            self.xfade_finish(XfadeEnd::End);
            return false;
        }
        *params = cover_xfade::params(x.elapsed_us, *old_idx, *new_idx);
        *due = true;
        x.last_params = (u16::try_from(params.p_q15).unwrap_or(u16::MAX), u8::try_from(params.dxo).unwrap_or(u8::MAX));
        x.frames = x.frames.saturating_add(1);
        true
    }

    /// Whether the last step's frame still wants blitting (a render since may
    /// have ended the transition).
    #[must_use]
    pub fn xfade_due(&self) -> bool {
        matches!(self.xfade.phase, Phase::Running { due: true, .. })
    }

    /// The panel rect `(x, y, w, h)` a running transition's frames cover: the
    /// whole panel for Cover, the art tile for Split.
    #[must_use]
    pub fn xfade_window(&self) -> Option<(u32, u32, u32, u32)> {
        let Phase::Running { tag, .. } = self.xfade.phase else { return None };
        let p = tag.placement;
        Some((p.top_left().0, p.top(), p.size().0, p.size().1))
    }

    fn xfade_compose(&self, params: &XfadeParams, placement: &ArtPlacement, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        let Some(slots) = self.xfade.slots.as_ref() else { return 0 };
        let (fb, width) = (self.framebuffer.as_raw_u16(), self.framebuffer.width());
        let (backdrop, scratch) = (self.backdrop.backdrop(), &mut self.xfade.scratch.borrow_mut());
        let (w, h) = slots.size();
        if cover_xfade::is_cover(placement, w, h) {
            cover_xfade::compose_rows666(slots, params, backdrop, fb, width, y0, rows, scratch, out)
        } else {
            cover_xfade::compose_window666(slots, params, placement, backdrop, fb, width, y0, rows, scratch, out)
        }
    }

    /// Panel rows `y0..y0+rows` of the due transition frame, `3 * width` bytes
    /// of [`Self::xfade_window`] a row. 0 when no frame is due or the request
    /// does not fit.
    pub fn compose_rows666_xfade(&self, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        let Phase::Running { params, tag, due: true, .. } = self.xfade.phase else { return 0 };
        self.xfade_compose(&params, &tag.placement, y0, rows, out)
    }

    /// Debug check: rows of the last transition's end frame (`p = 1`), which
    /// must equal the normal compose of the frame that followed it.
    pub fn compose_rows666_xfade_final(&self, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        let (Some((old, new, placement)), Some(_)) = (self.xfade.last_pair, self.art_placement()) else { return 0 };
        self.xfade_compose(&cover_xfade::params(DURATION_US, old, new), &placement, y0, rows, out)
    }

    /// While a Split transition runs, the tile's part of `out`, normally
    /// composed rows `y0..y0+rows`, is the transition's: damage sent through
    /// the normal path must not show the new cover early.
    pub(super) fn xfade_overlay(&self, y0: u32, rows: u32, out: &mut [u8]) {
        let Phase::Running { params, tag, .. } = self.xfade.phase else { return };
        let Some(slots) = self.xfade.slots.as_ref() else { return };
        let (w, h) = slots.size();
        let p = tag.placement;
        if !cover_xfade::is_tile(&p, w, h) {
            return;
        }
        let (fb, backdrop) = (self.framebuffer.as_raw_u16(), self.backdrop.backdrop());
        cover_xfade::overlay_tile(slots, &params, &p, backdrop, fb, y0, rows, &mut self.xfade.scratch.borrow_mut(), out);
    }

    #[must_use]
    pub fn xfade_info(&self) -> XfadeInfo {
        let x = &self.xfade;
        XfadeInfo {
            phase: match x.phase {
                Phase::Idle => 0,
                Phase::Armed { .. } => 1,
                Phase::Running { .. } => 2,
            },
            last_reason: x.last_reason,
            frames: x.frames,
            elapsed_us: x.elapsed_us,
            p_q15: x.last_params.0,
            dxo: x.last_params.1,
            cur_slot: x.cur.map(|(i, _)| i),
        }
    }
}
