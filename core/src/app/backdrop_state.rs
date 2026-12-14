//! The backdrop's lifecycle and the blit-time compose of the frame just
//! rendered (bead `pico-link-isko.7`; design
//! `.planning/design/2026-12-08-field-impl.md` sections 4.3 to 4.6).
//!
//! The ground is the held art's field, or the house field without art. With
//! the field ground switched off (tests) it is flat, and only the idle Split
//! view takes its image's field. A 565 panel's frames are complete in the
//! framebuffer ([`Resolve::InPlace`]; its idle art frames resolve their keys
//! there too), an 18-bit panel resolves at blit time.

use crate::app::App;
use crate::render::art_field::ArtField;
use crate::render::spline_field::SplineField;
use crate::render::art_layer::{ArtLayer, ArtPlacement};
use crate::render::backdrop::{Backdrop, Compositor, Ground, Resolve, THUMB_SIDE};
use crate::render::idle_view::IdleArt;
use crate::render::theme;

/// Narrowest content width with a card thumbnail (design section 6).
const THUMB_MIN_CONTENT_WIDTH: u32 = 260;
const RAIL_WIDTH: u32 = 34;

/// What the last frame left for the blit-time compositor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// The framebuffer is complete.
    Nothing,
    /// A navigator frame, or an idle frame without art, over a field.
    Field,
    /// An idle frame with its art keyed, the ground around it.
    Art { placement: ArtPlacement },
}

pub(super) struct BackdropState {
    current: Backdrop,
    /// Built on first use and kept: it only depends on the panel size.
    house: Option<ArtField>,
    /// Show the house or cover field behind every screen.
    field_ground: bool,
    pending: Pending,
}

impl BackdropState {
    pub(super) fn new() -> Self {
        Self { current: flat(), house: None, field_ground: true, pending: Pending::Nothing }
    }

    pub(super) fn current(&self) -> &Backdrop {
        &self.current
    }

    /// The saver's field, mutably.
    pub(super) fn spline_mut(&mut self) -> Option<&mut SplineField> {
        self.current.spline_mut()
    }

    /// The aurora takes the ground while the saver is up.
    pub(super) fn set_current(&mut self, backdrop: Backdrop) {
        self.current = backdrop;
    }

    /// The saver is gone: back to a flat ground, which `update_backdrop`
    /// replaces with the house or cover field on the next navigator frame.
    pub(super) fn reset_current(&mut self) {
        self.current = flat();
    }

    pub(super) fn spline(&self) -> Option<&SplineField> {
        match self.current.ground() {
            Ground::Spline(f) => Some(f),
            _ => None,
        }
    }

    /// Whether the ground is a field (house, cover or aurora) rather than flat.
    pub(super) fn has_field(&self) -> bool {
        self.current.ground().is_field()
    }

    pub(super) fn forget_frame(&mut self) {
        self.pending = Pending::Nothing;
    }

    /// The idle view came or went: with a flat ground its field goes too.
    pub(super) fn leave_view(&mut self) {
        self.forget_frame();
        if !self.field_ground {
            self.current = flat();
        }
    }

    pub(super) fn backdrop(&self) -> &Backdrop {
        &self.current
    }

    /// What an idle frame leaves for the blit-time compositor: `keyed` says an
    /// 18-bit panel takes it, `placement` where its art goes.
    pub(super) fn set_idle_frame(&mut self, keyed: bool, placement: Option<ArtPlacement>) {
        self.pending = match placement {
            _ if !keyed => Pending::Nothing,
            Some(placement) => Pending::Art { placement },
            None if self.has_field() => Pending::Field,
            None => Pending::Nothing,
        };
    }
}

fn flat() -> Backdrop {
    Backdrop::flat(theme::BACKGROUND)
}

impl App {
    /// Whether the house field, or the field of the held art, is behind
    /// every screen. On by default; tests switch it off to sample a flat
    /// ground.
    #[doc(hidden)]
    pub fn set_field_ground(&mut self, on: bool) {
        if on != self.backdrop.field_ground {
            self.backdrop.field_ground = on;
            self.backdrop.current = flat();
            self.backdrop.forget_frame();
            self.idle_view_keys = None;
            self.navigator.force_full_damage();
            self.dirty = true;
        }
    }

    /// The displayed art arrived, was swapped or was dropped without the
    /// model changing: the next render must look at it again. The repaint
    /// itself follows from the backdrop's key.
    pub fn art_changed(&mut self) {
        self.dirty = true;
    }

    /// The backdrop of the last frame.
    #[must_use]
    pub fn backdrop(&self) -> &Backdrop {
        &self.backdrop.current
    }

    /// Keeps the backdrop in step with the frame about to be rendered, built
    /// once per image. `split` says the idle Split view shows `art`. A change
    /// forces the navigator's next frame to repaint whole.
    pub(super) fn update_backdrop(&mut self, art: Option<&IdleArt<'_>>, split: bool) {
        prof!(UpdateBackdrop);
        let before = self.backdrop.current.key();
        let (w, h) = (self.framebuffer.width(), self.framebuffer.height());
        let field_ground = self.backdrop.field_ground;
        let wanted_art = split || (field_ground && self.now_playing_settings().album_art);
        let art = art.filter(|a| wanted_art && a.w > 0 && a.h > 0 && a.pixels.holds(usize::from(a.w) * usize::from(a.h)));
        if let Some(art) = art {
            let track_id = self.model.borrow().now_playing.track_id().unwrap_or(0);
            if self.backdrop.current.field_key() != Some(ArtField::key_of(art, track_id, w, h)) {
                // Freed first: only one cover field is ever allocated.
                self.backdrop.current = flat();
                let mut built = Backdrop::cover(art, track_id, w, h);
                if field_ground && w >= THUMB_MIN_CONTENT_WIDTH + RAIL_WIDTH && h >= THUMB_SIDE {
                    built = built.with_thumbnail(art);
                }
                self.backdrop.current = built;
            }
        } else if field_ground {
            let house = self.backdrop.house.get_or_insert_with(|| ArtField::house(w, h));
            if self.backdrop.current.field_key() != Some(house.key()) {
                self.backdrop.current = Backdrop::field(house.clone());
            }
        } else if self.backdrop.current.field_key().is_some() {
            self.backdrop.current = flat();
        }
        if self.backdrop.current.key() != before {
            self.navigator.force_full_damage();
        }
    }

    /// How a navigator frame is painted: in place on a 565 panel, keyed for
    /// [`Self::compose_rows666`] otherwise.
    pub(super) fn navigator_resolve(&self) -> Resolve {
        if self.panel_art666 {
            Resolve::Keys
        } else {
            Resolve::InPlace
        }
    }

    /// Records what a navigator frame left for the blit-time compositor.
    pub(super) fn finish_navigator_frame(&mut self) {
        let keyed = self.panel_art666 && self.backdrop.has_field();
        self.backdrop.pending = if keyed { Pending::Field } else { Pending::Nothing };
    }

    /// The art layer of the idle frame just rendered, given the same art.
    /// `None` when that frame keyed no art.
    #[must_use]
    pub fn idle_art_layer<'a>(&'a self, art: Option<IdleArt<'a>>) -> Option<ArtLayer<'a>> {
        let Pending::Art { placement } = self.backdrop.pending else { return None };
        ArtLayer::new(placement, &art?)
    }

    /// First panel row and row count the last frame left for the blit-time
    /// compositor; `None` when the framebuffer is complete by itself. With a
    /// field that is the whole panel.
    #[must_use]
    pub fn composed_rows(&self) -> Option<(u32, u32)> {
        match self.backdrop.pending {
            Pending::Nothing => None,
            Pending::Field | Pending::Art { .. } => Some((0, self.framebuffer.height())),
        }
    }

    /// Where the last frame's art sits; `None` when it keyed none.
    #[must_use]
    pub fn art_placement(&self) -> Option<&ArtPlacement> {
        match &self.backdrop.pending {
            Pending::Art { placement } => Some(placement),
            Pending::Nothing | Pending::Field => None,
        }
    }

    /// Composes `rows` panel rows from `y0` of the frame just rendered into
    /// `out`, 3 bytes per pixel ([`Compositor::compose_rows666`]). `art` must
    /// be the image that frame was rendered with; only an idle art frame reads
    /// it. Returns the bytes written, 0 when the frame has nothing to compose,
    /// its art is gone, or the request does not fit.
    pub fn compose_rows666<'a>(&'a self, art: Option<IdleArt<'a>>, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        let (fb, width) = (self.framebuffer.as_raw_u16(), self.framebuffer.width());
        let layer = match self.backdrop.pending {
            Pending::Nothing => return 0,
            Pending::Field => None,
            Pending::Art { .. } => {
                let Some(layer) = self.idle_art_layer(art) else { return 0 };
                Some(layer)
            }
        };
        let n = Compositor { backdrop: &self.backdrop.current, art: layer, resolve: Resolve::Keys }.compose_rows666(fb, width, y0, rows, out);
        if n != 0 {
            self.xfade_overlay(y0, rows, out);
        }
        n
    }

    /// What composing the frame just rendered needs, so it can be done without
    /// the `App`: the compositor, the framebuffer and its width. `None` when
    /// [`Self::compose_rows666`] would write nothing. Same `art` contract.
    #[cfg(any(test, feature = "compose-src"))]
    pub fn compose_frame<'a>(&'a self, art: Option<IdleArt<'a>>) -> Option<(Compositor<'a>, &'a [u16], u32)> {
        let layer = match self.backdrop.pending {
            Pending::Nothing => return None,
            Pending::Field => None,
            Pending::Art { .. } => Some(self.idle_art_layer(art)?),
        };
        let compositor = Compositor { backdrop: &self.backdrop.current, art: layer, resolve: Resolve::Keys };
        Some((compositor, self.framebuffer.as_raw_u16(), self.framebuffer.width()))
    }

    /// [`Self::compose_rows666`] through the frozen reference compositor
    /// (bead `pico-link-737a`). Test and `compose-oracle` builds only.
    #[cfg(any(test, feature = "compose-oracle"))]
    pub fn compose_rows666_reference<'a>(&'a self, art: Option<IdleArt<'a>>, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        let (fb, width) = (self.framebuffer.as_raw_u16(), self.framebuffer.width());
        let layer = match self.backdrop.pending {
            Pending::Nothing => return 0,
            Pending::Field => None,
            Pending::Art { .. } => {
                let Some(layer) = self.idle_art_layer(art) else { return 0 };
                Some(layer)
            }
        };
        Compositor { backdrop: &self.backdrop.current, art: layer, resolve: Resolve::Keys }.compose_rows666_reference(fb, width, y0, rows, out)
    }
}
