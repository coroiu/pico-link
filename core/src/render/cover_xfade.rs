//! The animated Cover transition (bead `pico-link-u4vc.8`; design
//! `.planning/design/2026-12-13-cover-transition.md`): the old cover slides
//! left and fades out while the new one slides in from the right and fades in.
//!
//! Both covers are pre-composed once into panel wire bytes (scrim and dither
//! applied) in two *slots* of a PSRAM region, interleaved row by row, so a
//! frame reads each output row of both as one DMA chunk. Per frame a row is a
//! horizontal offset, a per-byte weighted add, and the UI on top.
//!
//! Split animates its art tile only (bead `pico-link-8033`): its slots hold
//! the 8-bit art, and the dither, the rounded corners and the ring are applied
//! after the blend, at their own panel positions.
//!
//! The blend is a linear crossfade (old `1-p`, new `p`; the approved mock is
//! plus-lighter), over black where only one cover is present.

// Coordinates keep their conventional names; fixed point casts are
// range-checked by construction.
#![allow(clippy::many_single_char_names, clippy::cast_possible_truncation, clippy::inline_always)]

use super::art_layer::{
    dither_row, expand666, row666_over, span666_over, ArtLayer, ArtPlacement, Framed, KeepProfile, TileFrame, ART_KEY, DITHER_SIDE, ROW_SCRATCH,
};
use super::backdrop::{Backdrop, GroundRef};
use super::stage_dma;

/// How far the covers travel.
pub const TRAVEL_PX: u32 = 30;
/// Length of a transition.
pub const DURATION_US: u32 = 500_000;

/// A row of key pixels: prep draws the art everywhere.
static ALL_KEYS: [u16; ROW_SCRATCH] = [ART_KEY; ROW_SCRATCH];

/// The interleaved two-slot region: row `y` is `6*w` bytes, slot `s`'s row at
/// `s*3*w` in it. C's PSRAM region; a leaked `Vec` on the host.
pub struct XfadeSlots {
    buf: &'static mut [u8],
    w: u32,
    h: u32,
}

impl XfadeSlots {
    /// `None` unless `buf` holds `6*w*h` bytes and is 4-aligned, a slot row is
    /// a multiple of 4 bytes and `w` is a panel width (`TRAVEL_PX..=320`).
    #[must_use]
    pub fn new(buf: &'static mut [u8], w: u32, h: u32) -> Option<Self> {
        let need = (w as usize).checked_mul(h as usize)?.checked_mul(6)?;
        let ok = (TRAVEL_PX..=ROW_SCRATCH as u32).contains(&w) && h > 0 && (3 * w) % 4 == 0 && buf.as_ptr() as usize % 4 == 0;
        let buf = buf.get_mut(..need)?;
        ok.then_some(Self { buf, w, h })
    }

    /// Words of the scratch buffer [`compose_rows666`] and [`prep_slot`] need.
    pub(crate) fn scratch_words(&self) -> usize {
        6 * self.w as usize / 4
    }

    /// The `len` bytes of a slot-pair row at `at`, from the DMA prefetch when
    /// it is installed, else copied into `scratch`.
    #[inline(always)]
    pub(crate) fn pair<'a>(&'a self, at: usize, len: usize, scratch: &'a mut [u32]) -> &'a [u32] {
        // The DMA's buffer is 4-aligned; anything else goes through `scratch`.
        if let Some(row) = stage_dma::fetch(self.buf, 0, at, len, len).and_then(words) {
            return row;
        }
        let row = &mut scratch[..len / 4];
        bytes_mut(row).copy_from_slice(&self.buf[at..at + len]);
        row
    }

    /// Panel width and height the slots hold.
    pub(crate) fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
}

/// One transition frame: which slot is which, the offsets and the weights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XfadeParams {
    pub old: u8,
    pub new: u8,
    /// How far left the old cover has moved.
    pub dxo: u32,
    /// How far right of its place the new cover still is (`TRAVEL_PX - dxo`).
    pub dxn: u32,
    /// Old cover weight, of 256.
    pub wo: u32,
    /// New cover weight, of 256 (`wo + wn == 256`).
    pub wn: u32,
    /// The eased progress, Q15.
    pub p_q15: u32,
}

/// The frame `elapsed_us` into a transition (clamped to [`DURATION_US`]),
/// position and opacity on the same ease-out cubic.
#[must_use]
pub fn params(elapsed_us: u32, old: u8, new: u8) -> XfadeParams {
    let t15 = u64::from(elapsed_us.min(DURATION_US)) * 32768 / u64::from(DURATION_US);
    let u = 32768 - t15;
    let p15 = 32768 - ((u * u * u) >> 30) as u32;
    let dxo = (TRAVEL_PX * p15 + 16384) >> 15;
    let p8 = (p15 + 64) >> 7;
    XfadeParams { old, new, dxo, dxn: TRAVEL_PX - dxo, wo: 256 - p8, wn: p8, p_q15: p15 }
}

/// Whether `p` is the Cover placement: the whole `w`x`h` panel, square.
pub(crate) fn is_cover(p: &ArtPlacement, w: u32, h: u32) -> bool {
    (p.x, p.y, p.w, p.h) == (0, 0, w, h) && p.frame == TileFrame::SQUARE
}

/// Whether `p` is a Split tile the transition can animate on a `w`x`h` panel:
/// inside the panel, never darkened, and with slot rows of whole words.
pub(crate) fn is_tile(p: &ArtPlacement, w: u32, h: u32) -> bool {
    p.frame == TileFrame::SPLIT
        && p.keep == KeepProfile::Full
        && (TRAVEL_PX..w).contains(&p.w)
        && (3 * p.w) % 4 == 0
        && p.x + p.w <= w
        && p.y + p.h <= h
}

/// Copies the 8-bit art of a `p.w`x`p.h` tile into slot `s`, whose rows are
/// interleaved at the tile's own width. Through `scratch` (SRAM): source and
/// slot are both PSRAM.
pub(crate) fn prep_tile(px: &[u8], p: &ArtPlacement, slots: &mut XfadeSlots, s: usize, scratch: &mut [u32]) {
    let rw = 3 * p.w as usize;
    let row = &mut bytes_mut(scratch)[..rw];
    for (y, src) in px.chunks_exact(rw).take(p.h as usize).enumerate() {
        row.copy_from_slice(src);
        let at = y * 2 * rw + (s & 1) * rw;
        slots.buf[at..at + rw].copy_from_slice(row);
    }
}

/// The ordered dither of the normal art path (`(v*8 + t/8) >> 5`, which is
/// `v + t/64` cut to 6 bits), over blended 8-bit art. `span` starts at panel
/// column `x`; its phase is the panel's, so it stays put while the art slides.
/// Bytes already on the 6-bit grid come through unchanged.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
#[inline(never)]
fn dither_span(span: &mut [u8], x: u32, y: u32) {
    let row = dither_row(y);
    let add = |j: usize| row[(x as usize + j / 3) % DITHER_SIDE] >> 6;
    let one = |j: usize, b: &mut u8| *b = b.saturating_add(add(j)) & 0xFC;
    // SAFETY: any four bytes are a valid u32.
    let (head, body, tail) = unsafe { span.align_to_mut::<u32>() };
    let (h, done) = (head.len(), head.len() + 4 * body.len());
    head.iter_mut().enumerate().for_each(|(j, b)| one(j, b));
    tail.iter_mut().enumerate().for_each(|(j, b)| one(done + j, b));
    // The pattern repeats every 8 pixels: 24 bytes, six words.
    let adds: [u32; 6] = core::array::from_fn(|k| u32::from_le_bytes(core::array::from_fn(|i| add(h + 4 * k + i))));
    for six in body.chunks_mut(adds.len()) {
        for (w, a) in six.iter_mut().zip(adds) {
            let v = u32::from_le(*w);
            let lo = (v & LANES) + (a & LANES);
            let hi = ((v >> 8) & LANES) + ((a >> 8) & LANES);
            // A lane that passed 255 saturates.
            let lo = lo | (((lo >> 8) & 0x0001_0001) * 0xFF);
            let hi = hi | (((hi >> 8) & 0x0001_0001) * 0xFF);
            *w = ((lo & 0x00FC_00FC) | ((hi & 0x00FC_00FC) << 8)).to_le();
        }
    }
}

/// Columns `p.x..p.x+p.w` of panel row `y` of a Split transition frame, into
/// the whole row `out`: the blended tile, its rounded corners and ring held
/// still over `ground`, then the UI of the whole framebuffer row `ui`. At
/// `p = 0` and `p = 1` byte for byte the normal path.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
fn tile_row(pair: &[u32], params: &XfadeParams, p: &ArtPlacement, ground: GroundRef<'_>, ui: &[u16], y: u32, out: &mut [u8]) {
    let (from, to) = (p.x as usize, (p.x + p.w) as usize);
    let span = &mut out[3 * from..3 * to];
    blend_row_masked::<EIGHT>(pair, p.w, params, span);
    // The frame first, while its pixels still hold the 8-bit blend. What it
    // writes is on the 6-bit grid, so the dither leaves it alone.
    for lx in p.edge_columns(y - p.y) {
        let x = p.x + lx;
        let at = 3 * x as usize;
        if ui[x as usize] != ART_KEY {
            continue;
        }
        let art = [out[at].into(), out[at + 1].into(), out[at + 2].into()];
        match p.framed_with(ground, x, y, || art) {
            Some(Framed::Edge(v)) => expand666(v, &mut out[at..at + 3]),
            Some(Framed::Outside) => ground.resolve666(y, x, x + 1, ui, out),
            None => {}
        }
    }
    // Every other frame pixel was dithered or written by the loop above.
    dither_span(&mut out[3 * from..3 * to], p.x, y);
    span666_over(ground, ui, y, from, to, out);
}

/// Panel rows `y0..y0+rows` of a Split transition frame, the tile's columns
/// only (`3*p.w` bytes a row). Returns the bytes written, or 0 if anything is
/// too small or the rows are not the tile's.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn compose_window666(
    slots: &XfadeSlots,
    params: &XfadeParams,
    p: &ArtPlacement,
    backdrop: &Backdrop,
    fb: &[u16],
    width: u32,
    y0: u32,
    rows: u32,
    scratch: &mut [u32],
    out: &mut [u8],
) -> usize {
    let w = width as usize;
    let rw = 3 * p.w as usize;
    let inside = width == slots.w && y0 >= p.y && y0.checked_add(rows).is_some_and(|end| end <= p.y + p.h) && fb.len() >= w * slots.h as usize;
    let len = (rows as usize).saturating_mul(rw);
    // The slot pair, then the row [`tile_row`] draws into, up to the tile's
    // right edge. Both live in `scratch`, off the stack.
    let (pair_words, row_bytes) = (2 * rw / 4, 3 * (p.x + p.w) as usize);
    if !inside || scratch.len() < pair_words + row_bytes.div_ceil(4) {
        return 0;
    }
    let Some(out) = out.get_mut(..len) else { return 0 };
    let ground = backdrop.ground_ref();
    let (pair_buf, full) = scratch.split_at_mut(pair_words);
    let full = &mut bytes_mut(full)[..row_bytes];
    for (i, out_row) in out.chunks_exact_mut(rw).enumerate() {
        let y = y0 + i as u32;
        let pair = slots.pair((y - p.y) as usize * 2 * rw, 2 * rw, pair_buf);
        tile_row(pair, params, p, ground, &fb[y as usize * w..][..w], y, full);
        out_row.copy_from_slice(&full[3 * p.x as usize..][..rw]);
    }
    len
}

/// Writes a Split transition's tile over `out`, normally composed whole panel
/// rows `y0..y0+rows`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn overlay_tile(
    slots: &XfadeSlots,
    params: &XfadeParams,
    p: &ArtPlacement,
    backdrop: &Backdrop,
    fb: &[u16],
    y0: u32,
    rows: u32,
    scratch: &mut [u32],
    out: &mut [u8],
) {
    let (w, rw) = (slots.w as usize, 3 * p.w as usize);
    let ground = backdrop.ground_ref();
    for y in y0.max(p.y)..y0.saturating_add(rows).min(p.y + p.h) {
        let pair = slots.pair((y - p.y) as usize * 2 * rw, 2 * rw, scratch);
        let row = &mut out[(y - y0) as usize * 3 * w..][..3 * w];
        tile_row(pair, params, p, ground, &fb[y as usize * w..][..w], y, row);
    }
}

/// Draws the art of `layer` (rows of the whole panel) into slot `s`, byte for
/// byte what the normal path writes into [`ART_KEY`] pixels. Composed in
/// `scratch` (SRAM), then stored in one copy per row.
pub(crate) fn prep_slot(layer: &ArtLayer<'_>, slots: &mut XfadeSlots, s: usize, scratch: &mut [u32]) {
    let (w, h) = (slots.w as usize, slots.h);
    let rw = 3 * w;
    let row = &mut bytes_mut(scratch)[..rw];
    for y in 0..h {
        layer.keys_to_art666(None, y, &ALL_KEYS[..w], row);
        let at = y as usize * 2 * rw + (s & 1) * rw;
        slots.buf[at..at + rw].copy_from_slice(row);
    }
}

// SWAR lanes: bytes 0 and 2 of a word, and bytes 1 and 3 shifted down.
const LANES: u32 = 0x00FF_00FF;
/// Half of the last bit `M` keeps, in both lanes.
const fn round<const M: u32>() -> u32 {
    if M == SIX {
        0x0200_0200
    } else {
        0x0080_0080
    }
}

/// The bytes a blend keeps: Cover's slots are dithered 6-bit already, the
/// Split tile's are the 8-bit art and are dithered after the blend.
const SIX: u32 = 0xFCFC_FCFC;
const EIGHT: u32 = 0xFFFF_FFFF;

/// Four bytes of `o*wo + n*wn`, rounded and masked by `M`. Inputs are at
/// most 255 and `wo + wn <= 256`, so a 16-bit lane cannot overflow.
#[inline(always)]
fn mix_word<const M: u32>(o: u32, n: u32, wo: u32, wn: u32) -> u32 {
    let lo = (o & LANES) * wo + (n & LANES) * wn + round::<M>();
    let hi = ((o >> 8) & LANES) * wo + ((n >> 8) & LANES) * wn + round::<M>();
    ((lo >> 8) & M & LANES) | (hi & M & !LANES)
}

/// [`mix_word`] with one source.
#[inline(always)]
fn scale_word<const M: u32>(v: u32, w: u32) -> u32 {
    let lo = (v & LANES) * w + round::<M>();
    let hi = ((v >> 8) & LANES) * w + round::<M>();
    ((lo >> 8) & M & LANES) | (hi & M & !LANES)
}

#[inline(always)]
fn mix_byte<const M: u32>(o: u8, n: u8, wo: u32, wn: u32) -> u8 {
    // The word form rounds each lane by 0x200 at 6 bits and at 8.
    (((u32::from(o) * wo + u32::from(n) * wn + (round::<M>() & 0xFFFF)) >> 8) & M & 0xFF) as u8
}

// The device target is strict-align (an unaligned word read becomes four byte
// loads), and the two covers sit at different byte offsets from the output. So
// the sources are read as aligned words and funnel-shifted into place, with the
// shift a const so each variant is a tight loop.

/// The word starting `S` bytes (1..=3) into `lo` and running into `hi`.
#[inline(always)]
fn funnel<const S: u32>(lo: u32, hi: u32) -> u32 {
    (lo >> ((8 * S) % 32)) | (hi << ((32 - 8 * S) % 32))
}

/// Feeds `$each` with the words of the byte stream starting `$S` bytes into
/// `$src`. With `S != 0` the stream needs one word more than it yields.
macro_rules! stream {
    ($S:ident, $src:ident) => {{
        let mut it = $src.iter();
        let mut prev = if $S == 0 { 0 } else { u32::from_le(*it.next().unwrap_or(&0)) };
        it.map(move |&w| {
            let w = u32::from_le(w);
            if $S == 0 {
                w
            } else {
                let v = funnel::<$S>(prev, w);
                prev = w;
                v
            }
        })
    }};
}

#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
#[inline(never)]
fn mix_words<const M: u32, const SO: u32, const SN: u32>(o: &[u32], n: &[u32], out: &mut [u32], wo: u32, wn: u32) {
    for ((d, o), n) in out.iter_mut().zip(stream!(SO, o)).zip(stream!(SN, n)) {
        *d = mix_word::<M>(o, n, wo, wn).to_le();
        // Keeps the loop from being unrolled, which spills.
        core::hint::black_box(());
    }
}

#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
#[inline(never)]
fn scale_words<const M: u32, const S: u32>(v: &[u32], out: &mut [u32], w: u32) {
    for (d, v) in out.iter_mut().zip(stream!(S, v)) {
        *d = scale_word::<M>(v, w).to_le();
        core::hint::black_box(());
    }
}

/// A word slice as bytes.
fn bytes(w: &[u32]) -> &[u8] {
    // SAFETY: every u32 is four valid bytes, and u8 has no alignment.
    unsafe { w.align_to::<u8>().1 }
}

fn bytes_mut(w: &mut [u32]) -> &mut [u8] {
    // SAFETY: as `bytes`, and any four bytes are a valid u32.
    unsafe { w.align_to_mut::<u8>().1 }
}

/// A 4-aligned byte row as words; `None` if it is not one.
fn words(b: &[u8]) -> Option<&[u32]> {
    // SAFETY: any four bytes are a valid u32; `align_to` splits off the rest.
    let (head, w, tail) = unsafe { b.align_to::<u32>() };
    (head.is_empty() && tail.is_empty()).then_some(w)
}

// The two sources of the overlap are `3 * TRAVEL_PX` bytes apart, so their
// shifts differ by two.
const _: () = assert!((3 * TRAVEL_PX) % 4 == 2);

/// `out = old[at_o..]*wo + new[at_n..]*wn` (byte offsets into the slot rows),
/// scalar up to a word boundary of `out` and after the last whole word.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
fn mix_span<const M: u32>(old: &[u32], at_o: usize, new: &[u32], at_n: usize, out: &mut [u8], wo: u32, wn: u32) {
    let (ob, nb) = (&bytes(old)[at_o..], &bytes(new)[at_n..]);
    // SAFETY: any four bytes are a valid u32.
    let (head, body, tail) = unsafe { out.align_to_mut::<u32>() };
    for ((d, &o), &n) in head.iter_mut().zip(ob).zip(nb) {
        *d = mix_byte::<M>(o, n, wo, wn);
    }
    let done = head.len() + 4 * body.len();
    for ((d, &o), &n) in tail.iter_mut().zip(&ob[done..]).zip(&nb[done..]) {
        *d = mix_byte::<M>(o, n, wo, wn);
    }
    let (po, pn) = (at_o + head.len(), at_n + head.len());
    let (o, n) = (&old[po / 4..], &new[pn / 4..]);
    debug_assert_eq!(pn % 4, (po + 2) % 4);
    match po % 4 {
        0 => mix_words::<M, 0, 2>(o, n, body, wo, wn),
        1 => mix_words::<M, 1, 3>(o, n, body, wo, wn),
        2 => mix_words::<M, 2, 0>(o, n, body, wo, wn),
        _ => mix_words::<M, 3, 1>(o, n, body, wo, wn),
    }
}

/// `out = row[at..]*w`: a span only one cover reaches.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
fn scale_span<const M: u32>(row: &[u32], at: usize, out: &mut [u8], w: u32) {
    let vb = &bytes(row)[at..];
    // SAFETY: any four bytes are a valid u32.
    let (head, body, tail) = unsafe { out.align_to_mut::<u32>() };
    for (d, &v) in head.iter_mut().zip(vb) {
        *d = mix_byte::<M>(v, 0, w, 0);
    }
    let done = head.len() + 4 * body.len();
    for (d, &v) in tail.iter_mut().zip(&vb[done..]) {
        *d = mix_byte::<M>(v, 0, w, 0);
    }
    let p = at + head.len();
    let v = &row[p / 4..];
    match p % 4 {
        0 => scale_words::<M, 0>(v, body, w),
        1 => scale_words::<M, 1>(v, body, w),
        2 => scale_words::<M, 2>(v, body, w),
        _ => scale_words::<M, 3>(v, body, w),
    }
}

/// One blended art row (`3*w` bytes) from a `6*w`-byte slot-pair row: old only
/// on the first `dxn` pixels, both in the middle, new only on the last `dxo`.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
pub(crate) fn blend_row(pair: &[u32], w: u32, p: &XfadeParams, out: &mut [u8]) {
    blend_row_masked::<SIX>(pair, w, p, out);
}

#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
#[inline(always)]
fn blend_row_masked<const M: u32>(pair: &[u32], w: u32, p: &XfadeParams, out: &mut [u8]) {
    let rw = 3 * w as usize;
    let old = &pair[usize::from(p.old & 1) * (rw / 4)..][..rw / 4];
    let new = &pair[usize::from(p.new & 1) * (rw / 4)..][..rw / 4];
    let out = &mut out[..rw];
    let (dxo, dxn) = (3 * p.dxo as usize, 3 * p.dxn as usize);
    let (a, b) = (dxn, rw - dxo);
    scale_span::<M>(old, dxo, &mut out[..a], p.wo);
    mix_span::<M>(old, a + dxo, new, 0, &mut out[a..b], p.wo, p.wn);
    scale_span::<M>(new, b - dxn, &mut out[b..], p.wn);
}

/// The frame fill: rows `y0..y0+rows` of a transition frame into `out` (`3*w`
/// bytes a row), the UI of the framebuffer `fb` on top of the blended covers.
/// Returns the bytes written, or 0 if anything is too small or outside.
/// Rows come from the DMA prefetch when it is installed, else through
/// `scratch`.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn compose_rows666(
    slots: &XfadeSlots,
    p: &XfadeParams,
    backdrop: &Backdrop,
    fb: &[u16],
    width: u32,
    y0: u32,
    rows: u32,
    scratch: &mut [u32],
    out: &mut [u8],
) -> usize {
    let w = slots.w as usize;
    let (rw, pair_len) = (3 * w, 6 * w);
    let inside = width == slots.w && y0.checked_add(rows).is_some_and(|end| end <= slots.h) && fb.len() >= w * slots.h as usize;
    let len = (rows as usize).saturating_mul(rw);
    if !inside || scratch.len() < pair_len / 4 {
        return 0;
    }
    let Some(out) = out.get_mut(..len) else { return 0 };
    let ground = backdrop.ground_ref();
    for (i, out_row) in out.chunks_exact_mut(rw).enumerate() {
        let y = y0 + i as u32;
        let pair = slots.pair(y as usize * pair_len, pair_len, scratch);
        blend_row(pair, slots.w, p, out_row);
        row666_over(ground, &fb[y as usize * w..][..w], y, out_row);
    }
    len
}

/// The scalar oracle of [`blend_row`], from the definition.
#[cfg(test)]
pub(crate) fn blend_row_ref(pair: &[u8], w: u32, p: &XfadeParams, out: &mut [u8]) {
    let rw = 3 * w as usize;
    let old = &pair[usize::from(p.old) * rw..][..rw];
    let new = &pair[usize::from(p.new) * rw..][..rw];
    for (j, d) in out[..rw].iter_mut().enumerate() {
        let x = (j / 3) as u32;
        let o = (x + p.dxo < w).then(|| old[j + 3 * p.dxo as usize]);
        let n = (x >= p.dxn).then(|| new[j - 3 * p.dxn as usize]);
        let sum = o.map_or(0, |o| u32::from(o) * (256 - p.wn)) + n.map_or(0, |n| u32::from(n) * p.wn);
        *d = (((sum + 512) >> 8) & 0xFC) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::art_field::ArtField;
    use crate::render::art_layer::{ArtPixels, KeepProfile};
    use crate::render::backdrop::{Compositor, Resolve, KEY_FIELD, KEY_LIFT_ALERT, KEY_LIFT_DIALOG, KEY_LIFT_PANEL, KEY_LIFT_SELECTED};
    use crate::render::idle_view::IdleArt;
    use embedded_graphics::pixelcolor::Rgb565;
    use alloc::vec;
    use alloc::vec::Vec;

    fn noise(len: usize, mut seed: u32) -> Vec<u8> {
        (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8 & 0xFC
            })
            .collect()
    }

    /// `len` noise bytes (`len % 4 == 0`) as words.
    fn noise_words(len: usize, seed: u32) -> Vec<u32> {
        noise(len, seed).chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect()
    }

    #[test]
    fn the_swar_kernel_equals_the_scalar_oracle_at_every_offset_weight_and_alignment() {
        for w in [320u32, 240] {
            let rw = 3 * w as usize;
            for dxo in 0..=TRAVEL_PX {
                for p8 in (0..=256u32).step_by(7).chain([1, 128, 255, 256]) {
                    let seed = dxo * 1000 + p8 + w;
                    let pair = noise_words(2 * rw, seed);
                    for (old, new) in [(0, 1), (1, 0)] {
                        let p = XfadeParams { old, new, dxo, dxn: TRAVEL_PX - dxo, wo: 256 - p8, wn: p8, p_q15: 0 };
                        let mut want = vec![0u8; rw];
                        blend_row_ref(bytes(&pair), w, &p, &mut want);
                        let shift = (seed as usize) % 4;
                        let mut got = vec![0xAAu8; rw + 8];
                        blend_row(&pair, w, &p, &mut got[shift..shift + rw]);
                        assert_eq!(&got[shift..shift + rw], &want[..], "w={w} dxo={dxo} p8={p8}");
                        assert!(got[..shift].iter().chain(&got[shift + rw..]).all(|&b| b == 0xAA), "wrote outside the row");
                    }
                }
            }
        }
    }

    #[test]
    fn the_extremes_cannot_overflow_a_lane_and_end_points_are_exact() {
        let pair = vec![0xFCFC_FCFCu32; 6 * 320 / 4];
        let mut out = vec![0u8; 3 * 320];
        for k in 0..=64 {
            let p = params(k * DURATION_US / 64, 0, 1);
            blend_row(&pair, 320, &p, &mut out);
            assert!(out.iter().all(|&b| b <= 252 && b & 3 == 0));
            // Both covers white: the middle stays white, a linear crossfade.
            assert_eq!(out[3 * 160], 252, "k={k}");
        }
        let pair = noise_words(6 * 320, 3);
        blend_row(&pair, 320, &params(0, 0, 1), &mut out);
        assert_eq!(out, bytes(&pair)[..960], "p=0 is the old cover");
        blend_row(&pair, 320, &params(DURATION_US, 0, 1), &mut out);
        assert_eq!(out, bytes(&pair)[960..], "p=1 is the new cover");
    }

    #[test]
    fn params_ease_out_from_zero_to_the_full_travel() {
        let start = params(0, 0, 1);
        assert_eq!((start.dxo, start.dxn, start.wo, start.wn), (0, 30, 256, 0));
        let mid = params(DURATION_US / 2, 0, 1);
        assert_eq!((mid.p_q15, mid.dxo), (28_672, 26));
        let end = params(DURATION_US, 0, 1);
        assert_eq!((end.dxo, end.dxn, end.wo, end.wn, end.p_q15), (30, 0, 0, 256, 32_768));
        assert_eq!(params(u32::MAX, 0, 1), end);
        let mut last = start;
        for t in (0..=DURATION_US).step_by(1000) {
            let p = params(t, 0, 1);
            assert!(p.dxo >= last.dxo && p.wn >= last.wn && p.wo + p.wn == 256, "t={t}");
            last = p;
        }
    }

    /// Art bytes first, then the UI on top, must equal the normal path: over a
    /// field and a flat ground, with lift keys alone, in runs and between art
    /// keys, at every row alignment.
    #[test]
    fn the_ui_over_prefilled_art_equals_the_normal_row() {
        const W: usize = 320;
        let px = noise(W * 240 * 3, 9);
        let placement = ArtPlacement { x: 0, y: 0, w: 320, h: 240, keep: KeepProfile::Full, frame: TileFrame::SQUARE }.with_scrim(100..240, 930, [6, 6, 8]);
        let layer = ArtLayer::new(placement, &IdleArt { pixels: ArtPixels::Rgb888(&px), w: 320, h: 240, generation: 1 }).unwrap();
        let lifts = [KEY_LIFT_PANEL, KEY_LIFT_DIALOG, KEY_LIFT_SELECTED, KEY_LIFT_ALERT, KEY_FIELD];
        let mut seed = 7u32;
        let mut rand = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        for backdrop in [Backdrop::field(ArtField::house(320, 240)), Backdrop::flat(Rgb565::new(3, 9, 5))] {
            for y in 0..240u32 {
                let mut ui = Vec::with_capacity(W);
                while ui.len() < W {
                    let run = 1 + rand(if y % 3 == 0 { 40 } else { 3 }) as usize;
                    let v = match rand(if y == 0 { 1 } else { 8 }) {
                        0 => ART_KEY,
                        1..=3 => lifts[rand(5) as usize],
                        4 => 0x1234,
                        _ => ART_KEY,
                    };
                    ui.extend(core::iter::repeat_n(v, run.min(W - ui.len())));
                }
                let mut fb = vec![0u16; W * 240];
                fb[y as usize * W..][..W].copy_from_slice(&ui);
                let mut want = vec![0u8; 3 * W];
                let compositor = Compositor { backdrop: &backdrop, art: Some(layer), resolve: Resolve::Keys };
                assert_eq!(compositor.compose_rows666(&fb, 320, y, 1, &mut want), 3 * W);
                let mut got = vec![0u8; 3 * W];
                layer.keys_to_art666(None, y, &ALL_KEYS, &mut got);
                row666_over(backdrop.ground_ref(), &fb[y as usize * W..][..W], y, &mut got);
                assert!(got == want, "row {y}");
            }
        }
    }

    #[test]
    fn slots_reject_a_region_that_cannot_hold_them() {
        let leak = |len: usize| -> &'static mut [u8] {
            let words = vec![0u32; len.div_ceil(4) + 1].leak();
            // SAFETY: u32 to u8 is always valid.
            unsafe { words.align_to_mut::<u8>().1 }
        };
        assert!(XfadeSlots::new(leak(6 * 320 * 240), 320, 240).is_some());
        assert!(XfadeSlots::new(&mut leak(6 * 320 * 240)[..6 * 320 * 240 - 1], 320, 240).is_none());
        assert!(XfadeSlots::new(&mut leak(6 * 320 * 240 + 4)[1..], 320, 240).is_none(), "misaligned");
        assert!(XfadeSlots::new(leak(6 * 402 * 4), 402, 4).is_none(), "wider than a row");
        assert!(XfadeSlots::new(leak(6 * 33 * 4), 33, 4).is_none(), "slot row not a multiple of 4");
        assert!(XfadeSlots::new(leak(64), 16, 0).is_none());
    }
}
