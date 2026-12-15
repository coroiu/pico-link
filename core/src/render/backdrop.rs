//! The compositor core of design language A (bead `pico-link-isko.4`; design
//! `.planning/design/2026-12-08-field-impl.md` sections 3.3 and 4).
//!
//! The RGB565 framebuffer is the UI layer. A pixel holding one of the key
//! values below means "the compositor decides": the ground ([`KEY_FIELD`]),
//! or the ground lifted toward a tint (the four [`Lift`] keys). A
//! [`Compositor`] resolves them into a 565 framebuffer or into 666 panel rows,
//! and [`Compositor::sample565`] returns, for one pixel, exactly what the 565
//! resolve writes there, so anti-aliased edges can blend against a key.
//!
//! A 565 panel's navigator frames need no keys ([`Resolve::InPlace`]): the
//! framebuffer is written with the ground when it is cleared, and what is
//! painted over it reads the pixel itself.
//!
//! The row loops here do not saturate or test for keys: the field's brightness
//! cap keeps every channel, lifted or not, below the top of its range (see the
//! `no_field_value_needs_clamping` test).

// Coordinates and colour channels: x, y, w, h, r, g, b are the clear names.
#![allow(clippy::many_single_char_names)]

use alloc::vec::Vec;

use embedded_graphics::pixelcolor::raw::{RawData, RawU16};
use embedded_graphics::pixelcolor::Rgb565;

use super::art_field::ArtField;
use super::spline_field::{advance, advance_step, SplineField};
use super::art_layer::{dither_row, expand666, for_each_rgb8, quantise11, rows666, staged, staged_rows, ArtLayer, ArtPixels, DITHER, DITHER_SIDE, ROW_SCRATCH};
use super::idle_view::IdleArt;
use super::paint_key::PaintKey;

/// An 8-bit sRGB colour: R, G, B.
pub type Rgb8 = [u8; 3];

/// The accent without art, and for grey, black or white covers (`#AC9FFF`).
pub const HOUSE_ACCENT: Rgb8 = [0xAC, 0x9F, 0xFF];

const INK: Rgb8 = [0xF4, 0xF1, 0xEA];
const ERR: Rgb8 = [0xFF, 0x60, 0x54];

/// The ground shows here (and the art, inside the art rect).
pub const KEY_FIELD: u16 = 0xF81F;
pub const KEY_LIFT_PANEL: u16 = 0xF83F;
pub const KEY_LIFT_DIALOG: u16 = 0xF85F;
pub const KEY_LIFT_SELECTED: u16 = 0xF87F;
pub const KEY_LIFT_ALERT: u16 = 0xF89F;

/// Side of the Home card's cover thumbnail.
pub const THUMB_SIDE: u32 = 66;

const SEED_BACKDROP: u64 = 80;
const SEED_FLAT: u64 = 81;

/// Whether `v` is one of the five key values.
#[must_use]
#[inline]
pub const fn is_key(v: u16) -> bool {
    v & 0xF81F == 0xF81F && (v >> 5) & 0x3F <= 4
}

/// `v`, moved off the key family by clearing blue's lowest bit if needed.
/// Every blended or computed colour goes through this.
#[must_use]
#[inline]
pub const fn unkey(v: u16) -> u16 {
    if is_key(v) {
        v & !1
    } else {
        v
    }
}

/// A raised surface: the ground blended toward a tint. Lifts never stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lift {
    Panel,
    Dialog,
    Selected,
    Alert,
}

impl Lift {
    pub const ALL: [Self; 4] = [Self::Panel, Self::Dialog, Self::Selected, Self::Alert];

    /// The framebuffer value that asks for this lift.
    #[must_use]
    pub const fn key(self) -> u16 {
        match self {
            Self::Panel => KEY_LIFT_PANEL,
            Self::Dialog => KEY_LIFT_DIALOG,
            Self::Selected => KEY_LIFT_SELECTED,
            Self::Alert => KEY_LIFT_ALERT,
        }
    }

    #[must_use]
    #[inline]
    pub const fn from_key(key: u16) -> Option<Self> {
        match key {
            KEY_LIFT_PANEL => Some(Self::Panel),
            KEY_LIFT_DIALOG => Some(Self::Dialog),
            KEY_LIFT_SELECTED => Some(Self::Selected),
            KEY_LIFT_ALERT => Some(Self::Alert),
            _ => None,
        }
    }

    /// The tint and its opacity in permille.
    #[must_use]
    pub const fn tint(self) -> (Rgb8, u32) {
        match self {
            Self::Panel => (INK, 65),
            Self::Dialog => (INK, 80),
            Self::Selected => (INK, 110),
            Self::Alert => (ERR, 70),
        }
    }

    /// The lift as a concrete colour over `base`, for a pixel that is not on a
    /// field. Never a key.
    #[must_use]
    pub fn over(self, base: u16) -> u16 {
        let (tint, permille) = self.tint();
        let alpha = (permille * 255 + 500) / 1000;
        let p = u32::from(base);
        let (r, g, b) = (p >> 11, (p >> 5) & 0x3F, p & 0x1F);
        let wide = [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)];
        let mix: [u32; 3] = core::array::from_fn(|c| (wide[c] * (255 - alpha) + u32::from(tint[c]) * alpha + 127) / 255);
        let near = |v: u32, max: u32| (v * max + 127) / 255;
        unkey(((near(mix[0], 31) << 11) | (near(mix[1], 63) << 5) | near(mix[2], 31)) as u16)
    }

    /// The constants of [`Self::over11`]: the weight kept of the field, and
    /// the tint's rounded share per channel.
    #[inline]
    fn terms(self) -> (u32, [u32; 3]) {
        let (tint, permille) = self.tint();
        let alpha = (permille << 16) / 1000;
        let [r, g, b] = tint;
        let add = |t: u8| (u32::from(t) << 3) * alpha + (1 << 15);
        ((1 << 16) - alpha, [add(r), add(g), add(b)])
    }

    /// The lift of a field value at 11-bit precision. Written out per
    /// channel: it runs per pixel.
    #[inline]
    fn over11(self, [r, g, b]: [u32; 3]) -> [u32; 3] {
        let (keep, [ar, ag, ab]) = self.terms();
        [(r * keep + ar) >> 16, (g * keep + ag) >> 16, (b * keep + ab) >> 16]
    }
}

/// A row's dither thresholds, shifted to be added to a 13-bit-fraction field
/// accumulator: `[0]` for a 5-bit channel, `[1]` for a 6-bit one.
#[inline]
fn thresholds13(y: u32) -> [[u32; 2]; DITHER_SIDE] {
    let row = dither_row(y);
    core::array::from_fn(|i| [u32::from(row[i] >> 2) << 13, u32::from(row[i] >> 3) << 13])
}

/// [`quantise11`] to 565 straight from the accumulators, without the clamp:
/// the field's cap keeps every channel inside its range, so a sum never
/// reaches bit 24 and the shifts alone leave each channel in its place.
#[inline]
fn pack13(r: u32, g: u32, b: u32, [t5, t6]: [u32; 2]) -> u16 {
    (((((r + t5) >> 19) << 6 | ((g + t6) >> 18)) << 5) | ((b + t5) >> 19)) as u16
}

/// What a field value `q` (11-bit) becomes under `key`.
#[inline]
fn keyed(q: [u32; 3], key: u16) -> [u32; 3] {
    // Bare field is nearly every key pixel: answer it first.
    if key == KEY_FIELD {
        return q;
    }
    Lift::from_key(key).map_or(q, |l| l.over11(q))
}

#[inline]
fn field565(q: [u32; 3], key: u16, threshold: u8) -> u16 {
    let [r, g, b] = keyed(q, key);
    unkey(((quantise11(r, 5, threshold) << 11) | (quantise11(g, 6, threshold) << 5) | quantise11(b, 5, threshold)) as u16)
}

/// The 565 bits of `c`. With `sram-compose` written out by hand: the library's
/// `RawU16::from` is a generic instance that lands in flash, and this runs on
/// core 1 (bead `pico-link-naq0`). A macro so the other build keeps its exact code.
macro_rules! raw565 {
    ($c:expr) => {{
        #[cfg(feature = "sram-compose")]
        let raw = {
            use embedded_graphics::pixelcolor::RgbColor;
            let c: Rgb565 = $c;
            (u16::from(c.r()) << 11) | (u16::from(c.g()) << 5) | u16::from(c.b())
        };
        #[cfg(not(feature = "sram-compose"))]
        let raw = RawU16::from($c).into_inner();
        raw
    }};
}

#[inline]
#[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
pub(super) fn flat565(flat: Rgb565, key: u16) -> u16 {
    let raw = raw565!(flat);
    Lift::from_key(key).map_or(unkey(raw), |l| l.over(raw))
}

/// A borrowed ground: what the key pixels resolve to outside any art.
#[derive(Debug, Clone, Copy)]
pub(super) enum GroundRef<'a> {
    Flat(Rgb565),
    Field(&'a ArtField),
    Spline(&'a SplineField),
}

/// The longest run [`fill_run`] takes.
pub(super) const RUN_MAX: usize = 16;

/// [`thresholds13`] of every dither row, repeated so that a run of up to
/// [`RUN_MAX`] pixels starting at any phase reads its thresholds in order.
pub(super) static THRESHOLDS_RUN: [[[u32; 2]; DITHER_SIDE + RUN_MAX]; DITHER_SIDE] = {
    let mut table = [[[0; 2]; DITHER_SIDE + RUN_MAX]; DITHER_SIDE];
    let mut y = 0;
    while y < DITHER_SIDE {
        let mut i = 0;
        while i < DITHER_SIDE + RUN_MAX {
            let t = DITHER[y * DITHER_SIDE + i % DITHER_SIDE] as u32;
            table[y][i] = [(t >> 2) << 13, (t >> 3) << 13];
            i += 1;
        }
        y += 1;
    }
    table
};

/// The bare field into a run of pixels, one threshold pair each. Not inlined:
/// inside its caller thumbv8m runs out of registers and spills.
#[inline(never)]
fn fill_run(run: &mut [u16], thresholds: &[[u32; 2]], [mut r, mut g, mut b]: [u32; 3], [dr, dg, db]: [u32; 3]) {
    for (o, &t) in run.iter_mut().zip(thresholds) {
        *o = pack13(r, g, b, t);
        r = r.wrapping_add(dr);
        g = g.wrapping_add(dg);
        b = b.wrapping_add(db);
        // Keeps the loop from being unrolled, which spills as well.
        core::hint::black_box(());
    }
}

/// [`GroundRef::resolve666`] over a run of pixels, one threshold pair each
/// (only the 6-bit one is used). Not inlined, for the registers.
#[inline(never)]
#[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
fn resolve_run666(ui: &[u16], out: &mut [u8], thresholds: &[[u32; 2]], [mut r, mut g, mut b]: [u32; 3], step: &[u32; 3]) {
    let [dr, dg, db] = *step;
    for ((&key, o), &[_, t]) in ui.iter().zip(out.chunks_exact_mut(3)).zip(thresholds) {
        // Bare field is nearly every key pixel.
        if key == KEY_FIELD {
            o[0] = (((r + t) >> 16) & 0xFC) as u8;
            o[1] = (((g + t) >> 16) & 0xFC) as u8;
            o[2] = (((b + t) >> 16) & 0xFC) as u8;
        } else if is_key(key) {
            let [vr, vg, vb] = keyed([r >> 13, g >> 13, b >> 13], key).map(|c| c << 13);
            o[0] = (((vr + t) >> 16) & 0xFC) as u8;
            o[1] = (((vg + t) >> 16) & 0xFC) as u8;
            o[2] = (((vb + t) >> 16) & 0xFC) as u8;
        }
        r = r.wrapping_add(dr);
        g = g.wrapping_add(dg);
        b = b.wrapping_add(db);
    }
}

/// The bare field into a run of 3-byte panel pixels: what [`resolve_run666`]
/// makes of a run that is all [`KEY_FIELD`], without reading the UI layer.
/// Not inlined, for the registers; the body has no branch.
#[inline(never)]
#[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
fn bare_run666(out: &mut [u8], thresholds: &[[u32; 2]], [mut r, mut g, mut b]: [u32; 3], [dr, dg, db]: [u32; 3]) {
    for (o, &[_, t]) in out.chunks_exact_mut(3).zip(thresholds) {
        o[0] = (((r + t) >> 16) & 0xFC) as u8;
        o[1] = (((g + t) >> 16) & 0xFC) as u8;
        o[2] = (((b + t) >> 16) & 0xFC) as u8;
        r = r.wrapping_add(dr);
        g = g.wrapping_add(dg);
        b = b.wrapping_add(db);
        // Keeps the loop from being unrolled, which spills.
        core::hint::black_box(());
    }
}

/// [`fill_run`] for a quadratic run: `value += step; step += step2`. Not
/// inlined, for the registers.
#[inline(never)]
#[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
fn fill_run_q(run: &mut [u16], thresholds: &[[u32; 2]], [mut r, mut g, mut b]: [u32; 3], [mut dr, mut dg, mut db]: [u32; 3], step2: &[u32; 3]) {
    let [er, eg, eb] = *step2;
    for (o, &t) in run.iter_mut().zip(thresholds) {
        *o = pack13(r, g, b, t);
        r = r.wrapping_add(dr);
        g = g.wrapping_add(dg);
        b = b.wrapping_add(db);
        dr = dr.wrapping_add(er);
        dg = dg.wrapping_add(eg);
        db = db.wrapping_add(eb);
        core::hint::black_box(());
    }
}

/// [`bare_run666`] for a quadratic run. `step2` by reference: the extra live
/// values spill on thumbv8m otherwise.
#[inline(never)]
#[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
fn bare_run666_q(out: &mut [u8], thresholds: &[[u32; 2]], [mut r, mut g, mut b]: [u32; 3], [mut dr, mut dg, mut db]: [u32; 3], step2: &[u32; 3]) {
    let [er, eg, eb] = *step2;
    for (o, &[_, t]) in out.chunks_exact_mut(3).zip(thresholds) {
        o[0] = (((r + t) >> 16) & 0xFC) as u8;
        o[1] = (((g + t) >> 16) & 0xFC) as u8;
        o[2] = (((b + t) >> 16) & 0xFC) as u8;
        r = r.wrapping_add(dr);
        g = g.wrapping_add(dg);
        b = b.wrapping_add(db);
        dr = dr.wrapping_add(er);
        dg = dg.wrapping_add(eg);
        db = db.wrapping_add(eb);
        core::hint::black_box(());
    }
}

/// [`resolve_run666`] for a quadratic run (cold: the saver never keys).
fn resolve_run666_q(ui: &[u16], out: &mut [u8], thresholds: &[[u32; 2]], value: [u32; 3], step: [u32; 3], step2: [u32; 3]) {
    let (mut v, mut s) = (value, step);
    for ((&key, o), &[_, t]) in ui.iter().zip(out.chunks_exact_mut(3)).zip(thresholds) {
        if is_key(key) {
            let [vr, vg, vb] = if key == KEY_FIELD { v } else { keyed(v.map(|c| c >> 13), key).map(|c| c << 13) };
            o[0] = (((vr + t) >> 16) & 0xFC) as u8;
            o[1] = (((vg + t) >> 16) & 0xFC) as u8;
            o[2] = (((vb + t) >> 16) & 0xFC) as u8;
        }
        v = advance(v, s, step2, 1);
        s = advance_step(s, step2, 1);
    }
}

/// Whether every pixel of `ui` is [`KEY_FIELD`].
#[inline(always)]
fn all_bare(ui: &[u16]) -> bool {
    ui.iter().fold(0u16, |acc, &k| acc | (k ^ KEY_FIELD)) == 0
}

impl GroundRef<'_> {
    /// [`Self::resolve666`] for columns whose `out` has NOT been expanded
    /// from `ui` yet: every pixel of `x0..x1` is written. Runs that are all
    /// bare field skip the expand pass; the others expand the run first.
    #[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
    pub(super) fn resolve666_fresh(self, y: u32, x0: u32, x1: u32, ui: &[u16], out: &mut [u8]) {
        match self {
            Self::Flat(_) => {
                for x in x0 as usize..x1 as usize {
                    expand666(ui[x], &mut out[3 * x..3 * x + 3]);
                }
                self.resolve666(y, x0, x1, ui, out);
            }
            Self::Field(field) => {
                let thresholds = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
                field.for_cells(y, x0, x1, |x, len, value, step| {
                    let (mut at, end) = (x as usize, (x + len) as usize);
                    let mut value = value;
                    while at < end {
                        let n = (end - at).min(RUN_MAX);
                        let (run, o) = (&ui[at..at + n], &mut out[3 * at..3 * (at + n)]);
                        let t = &thresholds[at % DITHER_SIDE..];
                        if all_bare(run) {
                            bare_run666(o, t, value, step);
                        } else {
                            for (&s, p) in run.iter().zip(o.chunks_exact_mut(3)) {
                                expand666(s, p);
                            }
                            resolve_run666(run, o, t, value, &step);
                        }
                        value = core::array::from_fn(|c| value[c].wrapping_add(step[c].wrapping_mul(n as u32)));
                        at += n;
                    }
                });
            }
            Self::Spline(field) => resolve666_fresh_spline(field, y, x0, x1, ui, out),
        }
    }

    /// What [`Self::resolve565`] writes at (`x`, `y`) for the key `key`.
    #[inline]
    pub(super) fn sample565(self, x: u32, y: u32, key: u16) -> u16 {
        match self {
            Self::Flat(flat) => flat565(flat, key),
            Self::Field(field) => field565(field.at(x, y), key, dither_row(y)[x as usize % DITHER_SIDE]),
            Self::Spline(field) => sample565_spline(field, x, y, key),
        }
    }

    /// The bare ground at (`x`, `y`) at 11-bit precision. A flat colour sits
    /// on the 565 grid, so quantising it back changes nothing.
    #[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
    pub(super) fn q11_at(self, x: u32, y: u32) -> [u32; 3] {
        match self {
            Self::Flat(flat) => {
                let p = u32::from(raw565!(flat));
                [(p >> 11) << 6, ((p >> 5) & 0x3F) << 5, (p & 0x1F) << 6]
            }
            Self::Field(field) => field.at(x, y),
            Self::Spline(field) => q11_spline(field, x, y),
        }
    }

    /// Resolves the key pixels among columns `x0..x1` of `row`, the whole
    /// panel row `y`.
    #[inline]
    pub(super) fn resolve565(self, y: u32, x0: u32, x1: u32, row: &mut [u16]) {
        match self {
            Self::Flat(flat) => {
                for o in row[x0 as usize..x1 as usize].iter_mut().filter(|o| is_key(**o)) {
                    *o = flat565(flat, *o);
                }
            }
            Self::Field(field) => {
                let thresholds = dither_row(y);
                field.for_row(y, x0, x1, |x, q| {
                    let o = &mut row[x as usize];
                    if is_key(*o) {
                        *o = field565(q, *o, thresholds[x as usize % DITHER_SIDE]);
                    }
                });
            }
            Self::Spline(field) => resolve565_spline(field, y, x0, x1, row),
        }
    }

    /// Writes the bare ground into columns `x0..x1` of `row`, the whole panel
    /// row `y`: what [`Self::resolve565`] makes of [`KEY_FIELD`] there.
    #[inline]
    pub(super) fn fill_row565(self, y: u32, x0: u32, x1: u32, row: &mut [u16]) {
        match self {
            Self::Flat(flat) => row[x0 as usize..x1 as usize].fill(flat565(flat, KEY_FIELD)),
            Self::Field(field) => {
                let thresholds = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
                field.for_cells(y, x0, x1, |x, len, value, step| {
                    let (mut at, end) = (x as usize, (x + len) as usize);
                    let mut value = value;
                    while at < end {
                        let n = (end - at).min(RUN_MAX);
                        fill_run(&mut row[at..at + n], &thresholds[at % DITHER_SIDE..], value, step);
                        value = core::array::from_fn(|c| value[c].wrapping_add(step[c].wrapping_mul(n as u32)));
                        at += n;
                    }
                });
            }
            Self::Spline(field) => fill_row565_spline(field, y, x0, x1, row),
        }
    }

    /// Applies `lift` to columns `x0..x1` of the already resolved `row`, the
    /// whole panel row `y`, of a field ground. A pixel still holding the bare
    /// ground is lifted at the field's precision, as its lift key would have
    /// been; anything else takes [`Lift::over`]. A flat ground only does the
    /// latter.
    #[inline]
    pub(super) fn lift_row565(self, y: u32, x0: u32, x1: u32, lift: Lift, row: &mut [u16]) {
        match self {
            Self::Flat(_) => {
                for o in &mut row[x0 as usize..x1 as usize] {
                    *o = lift.over(*o);
                }
            }
            Self::Field(field) => {
                let thresholds = thresholds13(y);
                let (keep, [ar, ag, ab]) = lift.terms();
                field.for_cells(y, x0, x1, |x, len, [mut r, mut g, mut b], [dr, dg, db]| {
                    for (phase, o) in (x as usize..).zip(&mut row[x as usize..(x + len) as usize]) {
                        let t = thresholds[phase % DITHER_SIDE];
                        *o = if *o == pack13(r, g, b, t) {
                            // The lifted 11-bit value back on the accumulators' scale.
                            let raised = |v: u32, add: u32| (((v >> 13) * keep + add) >> 16) << 13;
                            pack13(raised(r, ar), raised(g, ag), raised(b, ab), t)
                        } else {
                            lift.over(*o)
                        };
                        r = r.wrapping_add(dr);
                        g = g.wrapping_add(dg);
                        b = b.wrapping_add(db);
                    }
                });
            }
            Self::Spline(field) => lift_row565_spline(field, y, x0, x1, lift, row),
        }
    }

    /// [`Self::resolve565`] into 3-byte panel pixels; `ui` and `out` are the
    /// whole row.
    #[inline]
    #[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
    pub(super) fn resolve666(self, y: u32, x0: u32, x1: u32, ui: &[u16], out: &mut [u8]) {
        match self {
            Self::Flat(flat) => {
                for x in x0 as usize..x1 as usize {
                    if is_key(ui[x]) {
                        expand666(flat565(flat, ui[x]), &mut out[3 * x..3 * x + 3]);
                    }
                }
            }
            Self::Field(field) => {
                let thresholds = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
                field.for_cells(y, x0, x1, |x, len, value, step| {
                    let (mut at, end) = (x as usize, (x + len) as usize);
                    let mut value = value;
                    while at < end {
                        let n = (end - at).min(RUN_MAX);
                        resolve_run666(&ui[at..at + n], &mut out[3 * at..3 * (at + n)], &thresholds[at % DITHER_SIDE..], value, &step);
                        value = core::array::from_fn(|c| value[c].wrapping_add(step[c].wrapping_mul(n as u32)));
                        at += n;
                    }
                });
            }
            Self::Spline(field) => resolve666_spline(field, y, x0, x1, ui, out),
        }
    }
}

// The aurora's ground paths. Free functions, never inlined, so the shared
// `GroundRef` methods (house, cover and flat grounds) compile to what they were
// before the spline existed: no code or registers of theirs are spent on it.

/// [`GroundRef::resolve666_fresh`] of a spline ground.
#[inline(never)]
#[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
fn resolve666_fresh_spline(field: &SplineField, y: u32, x0: u32, x1: u32, ui: &[u16], out: &mut [u8]) {
    let thresholds = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
    field.for_cells2(y, x0, x1, |x, len, value, step, step2| {
        let (mut at, end) = (x as usize, (x + len) as usize);
        let (mut value, mut step) = (value, step);
        while at < end {
            let n = (end - at).min(RUN_MAX);
            let (run, o) = (&ui[at..at + n], &mut out[3 * at..3 * (at + n)]);
            let t = &thresholds[at % DITHER_SIDE..];
            if all_bare(run) {
                bare_run666_q(o, t, value, step, &step2);
            } else {
                for (&s, p) in run.iter().zip(o.chunks_exact_mut(3)) {
                    expand666(s, p);
                }
                resolve_run666_q(run, o, t, value, step, step2);
            }
            at += n;
            if at < end {
                value = advance(value, step, step2, n as u32);
                step = advance_step(step, step2, n as u32);
            }
        }
    });
}

/// [`GroundRef::resolve666`] of a spline ground.
#[inline(never)]
fn resolve666_spline(field: &SplineField, y: u32, x0: u32, x1: u32, ui: &[u16], out: &mut [u8]) {
    let thresholds = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
    field.for_cells2(y, x0, x1, |x, len, value, step, step2| {
        let (mut at, end) = (x as usize, (x + len) as usize);
        let (mut value, mut step) = (value, step);
        while at < end {
            let n = (end - at).min(RUN_MAX);
            resolve_run666_q(&ui[at..at + n], &mut out[3 * at..3 * (at + n)], &thresholds[at % DITHER_SIDE..], value, step, step2);
            value = advance(value, step, step2, n as u32);
            step = advance_step(step, step2, n as u32);
            at += n;
        }
    });
}

/// [`GroundRef::resolve565`] of a spline ground.
#[inline(never)]
fn resolve565_spline(field: &SplineField, y: u32, x0: u32, x1: u32, row: &mut [u16]) {
    let thresholds = dither_row(y);
    field.for_row(y, x0, x1, |x, q| {
        let o = &mut row[x as usize];
        if is_key(*o) {
            *o = field565(q, *o, thresholds[x as usize % DITHER_SIDE]);
        }
    });
}

/// [`GroundRef::fill_row565`] of a spline ground.
#[inline(never)]
fn fill_row565_spline(field: &SplineField, y: u32, x0: u32, x1: u32, row: &mut [u16]) {
    let thresholds = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
    field.for_cells2(y, x0, x1, |x, len, value, step, step2| {
        let (mut at, end) = (x as usize, (x + len) as usize);
        let (mut value, mut step) = (value, step);
        while at < end {
            let n = (end - at).min(RUN_MAX);
            fill_run_q(&mut row[at..at + n], &thresholds[at % DITHER_SIDE..], value, step, &step2);
            at += n;
            if at < end {
                value = advance(value, step, step2, n as u32);
                step = advance_step(step, step2, n as u32);
            }
        }
    });
}

/// [`GroundRef::lift_row565`] of a spline ground. Cold (the saver lifts
/// nothing): per pixel from the closed form.
#[inline(never)]
fn lift_row565_spline(field: &SplineField, y: u32, x0: u32, x1: u32, lift: Lift, row: &mut [u16]) {
    let thresholds = thresholds13(y);
    let (keep, [ar, ag, ab]) = lift.terms();
    for x in x0..x1 {
        let [r, g, b] = field.acc_at(x, y);
        let t = thresholds[x as usize % DITHER_SIDE];
        let o = &mut row[x as usize];
        *o = if *o == pack13(r, g, b, t) {
            let raised = |v: u32, add: u32| (((v >> 13) * keep + add) >> 16) << 13;
            pack13(raised(r, ar), raised(g, ag), raised(b, ab), t)
        } else {
            lift.over(*o)
        };
    }
}

/// [`GroundRef::sample565`] of a spline ground.
#[inline(never)]
fn sample565_spline(field: &SplineField, x: u32, y: u32, key: u16) -> u16 {
    field565(field.at(x, y), key, dither_row(y)[x as usize % DITHER_SIDE])
}

/// [`GroundRef::q11_at`] of a spline ground.
#[inline(never)]
fn q11_spline(field: &SplineField, x: u32, y: u32) -> [u32; 3] {
    field.at(x, y)
}

/// What lies behind the UI layer.
#[derive(Debug, Clone)]
pub enum Ground {
    Flat(Rgb565),
    Field(ArtField),
    /// The aurora: a mutable node grid read through a quadratic B-spline.
    Spline(SplineField),
}

impl Ground {
    /// Whether the ground is a field (bilinear or spline) rather than a flat colour.
    #[must_use]
    pub const fn is_field(&self) -> bool {
        matches!(self, Self::Field(_) | Self::Spline(_))
    }
}

/// The ground, the accent that goes with it, and their repaint key.
#[derive(Debug, Clone)]
pub struct Backdrop {
    ground: Ground,
    accent: Rgb8,
    key: PaintKey,
    /// Cut from the image the field came from, so it shares its key.
    thumbnail: Option<Vec<u16>>,
}

impl Backdrop {
    fn new(ground: Ground, ground_key: PaintKey, accent: Rgb8) -> Self {
        let key = accent.iter().fold(PaintKey::of(SEED_BACKDROP).fold_key(ground_key), |k, &c| k.fold(u64::from(c)));
        Self { ground, accent, key, thumbnail: None }
    }

    /// A single colour, with the house accent.
    #[must_use]
    pub fn flat(colour: Rgb565) -> Self {
        Self::new(Ground::Flat(colour), PaintKey::of(SEED_FLAT).fold_color(colour), HOUSE_ACCENT)
    }

    /// A field with its own accent ([`ArtField::house`] or
    /// [`ArtField::build`]).
    #[must_use]
    pub fn field(field: ArtField) -> Self {
        let (key, accent) = (field.key(), field.accent());
        Self::new(Ground::Field(field), key, accent)
    }

    /// The aurora's spline field, with its accent.
    #[must_use]
    pub fn spline(field: SplineField) -> Self {
        let (key, accent) = (field.key(), field.accent());
        Self::new(Ground::Spline(field), key, accent)
    }

    /// The field shown without art.
    #[must_use]
    pub fn house(panel_w: u32, panel_h: u32) -> Self {
        Self::field(ArtField::house(panel_w, panel_h))
    }

    /// The field and accent of an image.
    #[must_use]
    pub fn cover(art: &IdleArt<'_>, track_id: u32, panel_w: u32, panel_h: u32) -> Self {
        prof!(Cover);
        Self::field(ArtField::build(art, track_id, panel_w, panel_h))
    }

    /// The same backdrop carrying `art`'s [`THUMB_SIDE`] square thumbnail
    /// (8.7 KB). `art` must be the image the backdrop was built from.
    #[must_use]
    pub fn with_thumbnail(mut self, art: &IdleArt<'_>) -> Self {
        prof!(Thumbnail);
        self.thumbnail = thumbnail_of(art);
        self
    }

    #[must_use]
    pub fn thumbnail(&self) -> Option<&[u16]> {
        self.thumbnail.as_deref()
    }

    /// The key of the field, if the ground is one.
    #[must_use]
    pub fn field_key(&self) -> Option<PaintKey> {
        match &self.ground {
            Ground::Field(f) => Some(f.key()),
            Ground::Spline(f) => Some(f.key()),
            Ground::Flat(_) => None,
        }
    }

    /// The aurora's field, mutably (it rewrites its nodes in place). The key
    /// is unchanged: the aurora's frames are tracked by the saver, not by it.
    pub(crate) fn spline_mut(&mut self) -> Option<&mut SplineField> {
        match &mut self.ground {
            Ground::Spline(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn ground(&self) -> &Ground {
        &self.ground
    }

    #[must_use]
    pub const fn accent(&self) -> Rgb8 {
        self.accent
    }

    #[must_use]
    pub const fn key(&self) -> PaintKey {
        self.key
    }

    pub(super) fn ground_ref(&self) -> GroundRef<'_> {
        match &self.ground {
            Ground::Flat(c) => GroundRef::Flat(*c),
            Ground::Field(f) => GroundRef::Field(f),
            Ground::Spline(f) => GroundRef::Spline(f),
        }
    }
}

/// `n` copies of `v`, or `None` if the heap cannot hold them.
fn try_filled<T: Copy>(v: T, n: usize) -> Option<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(n).ok()?;
    out.resize(n, v);
    Some(out)
}

/// The centred square of `art`, box-averaged to [`THUMB_SIDE`] and
/// ordered-dithered to 565. `None` if the pixels do not match the size.
fn thumbnail_of(art: &IdleArt<'_>) -> Option<Vec<u16>> {
    let (w, h) = (usize::from(art.w), usize::from(art.h));
    let side = w.min(h);
    let out_side = THUMB_SIDE as usize;
    if side == 0 || !art.pixels.holds(w * h) {
        return None;
    }
    let (left, top) = ((w - side) / 2, (h - side) / 2);
    // The source columns or rows behind output `i`, at least one.
    let span = |i: usize| (i * side / out_side, ((i + 1) * side / out_side).max(i * side / out_side + 1));
    // Optional, so a full heap costs the thumbnail rather than the device.
    let mut out = Vec::new();
    out.try_reserve_exact(out_side * out_side).ok()?;
    if (out_side..=ROW_SCRATCH).contains(&side) {
        // Each source row is staged once and summed into per-column
        // accumulators; the spans tile `0..side` when `side >= out_side`.
        // The working set (~3.4 KB) lives on the heap, not the 8 KiB main
        // stack (fl24.2); one allocation per thumbnail, and a full heap
        // costs the thumbnail like `out` above.
        let mut cols = try_filled((0usize, 0usize), out_side)?;
        for (i, c) in cols.iter_mut().enumerate() {
            *c = span(i);
        }
        let mut s16 = try_filled(0u16, ROW_SCRATCH)?;
        let mut s8 = try_filled(0u8, 3 * ROW_SCRATCH)?;
        let mut sums = try_filled([0u32; 3], out_side)?;
        for ty in 0..out_side {
            let (y0, y1) = span(ty);
            let thresholds = dither_row(ty as u32);
            sums.fill([0u32; 3]);
            for y in top + y0..top + y1 {
                let at = y * w + left;
                match art.pixels {
                    ArtPixels::Rgb565(px) => {
                        let line = staged(&px[at..at + side], &mut s16[..]);
                        for (sum, &(x0, x1)) in sums.iter_mut().zip(&cols) {
                            for &p in &line[x0..x1] {
                                let p = u32::from(p);
                                let (r, g, b) = (p >> 11, (p >> 5) & 0x3F, p & 0x1F);
                                sum[0] += (r << 3) | (r >> 2);
                                sum[1] += (g << 2) | (g >> 4);
                                sum[2] += (b << 3) | (b >> 2);
                            }
                        }
                    }
                    ArtPixels::Rgb888(px) => {
                        let line = staged_rows(px, 3 * at, 3 * side, 3 * w, &mut s8[..]);
                        for (sum, &(x0, x1)) in sums.iter_mut().zip(&cols) {
                            for p in line[3 * x0..3 * x1].chunks_exact(3) {
                                sum[0] += u32::from(p[0]);
                                sum[1] += u32::from(p[1]);
                                sum[2] += u32::from(p[2]);
                            }
                        }
                    }
                }
            }
            for (tx, (sum, &(x0, x1))) in sums.iter().zip(&cols).enumerate() {
                let count = ((x1 - x0) * (y1 - y0)) as u32;
                let [r, g, b] = sum.map(|s| (s << 3) / count);
                let t = thresholds[tx % DITHER_SIDE];
                out.push(unkey(((quantise11(r, 5, t) << 11) | (quantise11(g, 6, t) << 5) | quantise11(b, 5, t)) as u16));
            }
        }
        return Some(out);
    }
    for ty in 0..out_side {
        let (y0, y1) = span(ty);
        let thresholds = dither_row(ty as u32);
        for tx in 0..out_side {
            let (x0, x1) = span(tx);
            let mut sum = [0u32; 3];
            for y in top + y0..top + y1 {
                for_each_rgb8(art.pixels, y * w + left + x0, x1 - x0, |c| {
                    for (s, v) in sum.iter_mut().zip(c) {
                        *s += v;
                    }
                });
            }
            let count = ((x1 - x0) * (y1 - y0)) as u32;
            let [r, g, b] = sum.map(|s| (s << 3) / count);
            let t = thresholds[tx % DITHER_SIDE];
            out.push(unkey(((quantise11(r, 5, t) << 11) | (quantise11(g, 6, t) << 5) | quantise11(b, 5, t)) as u16));
        }
    }
    Some(out)
}

/// When a frame's ground reaches the pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolve {
    /// As it is painted: the framebuffer never holds a key. For a 565 panel
    /// with no art layer.
    InPlace,
    /// Afterwards: clearing and lifting write keys, resolved by
    /// [`Compositor::compose_565`] or at blit time.
    Keys,
}

/// One frame's compositor: the backdrop, plus the art layer when one shows.
#[derive(Debug, Clone, Copy)]
pub struct Compositor<'a> {
    pub backdrop: &'a Backdrop,
    pub art: Option<ArtLayer<'a>>,
    pub resolve: Resolve,
}

impl Compositor<'_> {
    /// Resolves every key pixel in rows `y0..y1` of a 565 framebuffer `width`
    /// pixels wide: [`KEY_FIELD`] inside the art rect takes the art, every
    /// other key the ground. Other pixels are untouched.
    pub fn compose_565(&self, fb: &mut [u16], width: u32, y0: u32, y1: u32) {
        let ground = self.backdrop.ground_ref();
        for y in y0..y1 {
            let start = (y as usize).saturating_mul(width as usize);
            let Some(row) = fb.get_mut(start..start.saturating_add(width as usize)) else { break };
            let (a, b) = self.art.map_or((width, width), |l| l.tile_columns(y, width));
            ground.resolve565(y, 0, a, row);
            ground.resolve565(y, b, width, row);
            if let Some(art) = self.art {
                art.compose_keys565(ground, y, row);
                // Lift keys inside the art rect are still the ground's.
                if row[a as usize..b as usize].iter().any(|&v| is_key(v)) {
                    ground.resolve565(y, a, b, row);
                }
            }
        }
    }

    /// Fills `rows` panel rows starting at `y0` as 3 bytes per pixel (six
    /// significant bits in D7..D2): UI pixels expanded, key pixels resolved at
    /// 666. Returns the bytes written, or 0 if `out` is too small or the rows
    /// are not inside `fb`.
    pub fn compose_rows666(&self, fb: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        rows666(Some(self.backdrop.ground_ref()), self.art.as_ref(), fb, width, y0, rows, out)
    }

    /// [`Self::compose_rows666`] given only the source rows: `src` holds exactly
    /// the `rows` panel rows from `y0` and nothing else of the framebuffer
    /// (see `rows666_src`). The form core 1 uses (bead `pico-link-naq0`).
    #[cfg(any(test, feature = "compose-src"))]
    #[cfg_attr(feature = "sram-compose", inline(always))]
    pub fn compose_rows666_src(&self, src: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        super::art_layer::rows666_src(Some(self.backdrop.ground_ref()), self.art.as_ref(), src, width, y0, rows, out)
    }

    /// The frozen reference for [`Self::compose_rows666`] (bead
    /// `pico-link-737a`): the same contract, written as it was before the
    /// single-pass work. Test and `compose-oracle` builds only.
    #[cfg(any(test, feature = "compose-oracle"))]
    pub fn compose_rows666_reference(&self, fb: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        super::compose_oracle::rows666_reference(self.backdrop.ground_ref(), self.art.as_ref(), fb, width, y0, rows, out)
    }

    /// The value [`Self::compose_565`] writes at (`x`, `y`) for a pixel
    /// holding `dst`; `dst` itself when it is not a key.
    #[must_use]
    #[inline]
    pub fn sample565(&self, x: u32, y: u32, dst: u16) -> u16 {
        if !is_key(dst) {
            return dst;
        }
        let ground = self.backdrop.ground_ref();
        if dst == KEY_FIELD {
            if let Some(v) = self.art.as_ref().and_then(|art| art.sample565(ground, x, y)) {
                return v;
            }
        }
        ground.sample565(x, y, dst)
    }

    /// Whether clearing and lifting write concrete field pixels.
    #[inline]
    pub(super) fn field_in_place(&self) -> bool {
        self.resolve == Resolve::InPlace && self.art.is_none() && self.backdrop.ground.is_field()
    }

    /// The ground at (`x`, `y`) under `key`, never the art.
    #[inline]
    pub(super) fn ground565(&self, x: u32, y: u32, key: u16) -> u16 {
        self.backdrop.ground_ref().sample565(x, y, key)
    }

    /// [`GroundRef::fill_row565`] of this backdrop.
    pub(super) fn fill_row565(&self, y: u32, x0: u32, x1: u32, row: &mut [u16]) {
        self.backdrop.ground_ref().fill_row565(y, x0, x1, row);
    }

    /// [`GroundRef::lift_row565`] of this backdrop.
    pub(super) fn lift_row565(&self, y: u32, x0: u32, x1: u32, lift: Lift, row: &mut [u16]) {
        self.backdrop.ground_ref().lift_row565(y, x0, x1, lift, row);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod thumbnail_equivalence {
    use super::*;
    use alloc::vec::Vec;

    fn noise(n: usize) -> Vec<u16> {
        let mut s = 0x1234_5678u32;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 16) as u16
            })
            .collect()
    }

    /// The per-pixel box average, as it was before row staging.
    fn naive(px: &[u16], w: usize, h: usize) -> Vec<u16> {
        let side = w.min(h);
        let n = THUMB_SIDE as usize;
        let (left, top) = ((w - side) / 2, (h - side) / 2);
        let span = |i: usize| (i * side / n, ((i + 1) * side / n).max(i * side / n + 1));
        let mut out = Vec::new();
        for ty in 0..n {
            let (y0, y1) = span(ty);
            let th = dither_row(ty as u32);
            for tx in 0..n {
                let (x0, x1) = span(tx);
                let mut sum = [0u32; 3];
                for y in top + y0..top + y1 {
                    for x in left + x0..left + x1 {
                        let p = u32::from(px[y * w + x]);
                        let (r, g, b) = (p >> 11, (p >> 5) & 0x3F, p & 0x1F);
                        for (s, v) in sum.iter_mut().zip([(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]) {
                            *s += v;
                        }
                    }
                }
                let count = ((x1 - x0) * (y1 - y0)) as u32;
                let [r, g, b] = sum.map(|s| (s << 3) / count);
                let t = th[tx % DITHER_SIDE];
                out.push(unkey(((quantise11(r, 5, t) << 11) | (quantise11(g, 6, t) << 5) | quantise11(b, 5, t)) as u16));
            }
        }
        out
    }

    #[test]
    fn staged_thumbnail_matches_the_per_pixel_average() {
        for (w, h) in [(240usize, 240usize), (100, 80), (67, 90), (200, 70), (320, 300)] {
            let px = noise(w * h);
            let art = IdleArt { pixels: ArtPixels::Rgb565(&px), w: w as u16, h: h as u16, generation: 0 };
            let got = thumbnail_of(&art).expect("thumbnail");
            assert_eq!(got, naive(&px, w, h), "{w}x{h}");
            // The 888 path agrees with the 565 one on the same colours.
            let rgb: Vec<u8> = px
                .iter()
                .flat_map(|&p| {
                    let p = u32::from(p);
                    let (r, g, b) = (p >> 11, (p >> 5) & 0x3F, p & 0x1F);
                    [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8]
                })
                .collect();
            let art8 = IdleArt { pixels: ArtPixels::Rgb888(&rgb), w: w as u16, h: h as u16, generation: 0 };
            assert_eq!(thumbnail_of(&art8).expect("thumbnail"), got, "{w}x{h} 888");
        }
    }
}
