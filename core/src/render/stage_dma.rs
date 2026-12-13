//! DMA prefetch of the next art row (bead `pico-link-u4vc.3`; measurements in
//! `u4vc.2`: the keys path of an Rgb888 Cover frame went 39.0 -> 30.5 ms).
//!
//! Art pixels live in uncached PSRAM (~24 MB/s through the CPU). The compose
//! loop stages one 960-byte row at a time and spends ~120 us of compute per
//! row; a DMA channel can fetch the *next* row while the CPU works on this
//! one. The firmware provides two hooks (start a 32-bit copy, ask whether it
//! is still running); without them (emulator, host tests, a failed channel
//! claim, a build without the capability) every call returns `None` and the
//! caller does its plain staging copy, so output is identical either way.
//!
//! Ownership: the DMA channel belongs to the C side (`firmware/src/stage_dma.c`,
//! claimed once at boot, never released); core sees two function pointers.
//! Single consumer: everything here runs on the compose core, one call at a
//! time. It is compiled out (hooks refused) with `sram-compose` (core 1
//! composes, two users would share the buffers) and `staging-probe` (the probe
//! has its own prefetch).
//!
//! Correctness rests on the tag: a prefetched row is used only if its source
//! pointer *and* length equal the request. The tag is dropped by
//! [`invalidate`] whenever art may be rewritten in place (every render, every
//! art chunk write or commit), and a prefetch is only started for a row that
//! lies wholly inside the art slice, so the DMA never reads past the buffer.

use core::cell::UnsafeCell;
use core::sync::atomic::{compiler_fence, AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};

use super::art_layer::ROW_SCRATCH;

/// Largest row staged: the cover transition's interleaved pair of Rgb888 rows
/// of the widest panel ([`super::cover_xfade`]).
pub const ROW: usize = 6 * ROW_SCRATCH;

/// Starts a 32-bit DMA copy `(dst, src, bytes)`; all three 4-byte aligned.
pub type StartFn = extern "C" fn(*mut u8, *const u8, usize);
/// True while the DMA channel is transferring.
pub type BusyFn = extern "C" fn() -> bool;

/// Debug-only production counters (bead `pico-link-u4vc.7`, feature `stage-profile`): DWT
/// cycle brackets around the real `Engine::fetch`, to split "DMA still running when the next row
/// is wanted" (wait, spins) from "compute got slower" (gap). Compiled out otherwise.
#[cfg(feature = "stage-profile")]
pub mod prof {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// Slots of [`take`], in order: fetch calls that returned a row, cycles in whole fetch,
    /// cycles in `wait_idle`, `busy()` polls that said busy, max cycles in one `wait_idle`,
    /// cycles in `start()` (kick), cycles in the miss copy, cycles between the previous kick
    /// returning and this fetch entering (compute window, hits only), fetches that found the DMA
    /// still busy on arrival.
    pub const SLOTS: usize = 9;
    const Z: AtomicU32 = AtomicU32::new(0);
    static ACC: [AtomicU32; SLOTS] = [Z; SLOTS];
    /// CYCCNT when the last kick returned (0 = none yet).
    static KICK_END: AtomicU32 = AtomicU32::new(0);

    /// Core-cycle counter (DWT CYCCNT; the firmware enables it). 0 off the device.
    #[inline(always)]
    pub fn cyc() -> u32 {
        #[cfg(target_arch = "arm")]
        {
            // SAFETY: DWT CYCCNT is an always-mapped read-only-safe M33 register.
            unsafe { core::ptr::read_volatile(0xE000_1004 as *const u32) }
        }
        #[cfg(not(target_arch = "arm"))]
        {
            0
        }
    }
    #[inline(always)]
    pub(super) fn add(i: usize, v: u32) {
        ACC[i].store(ACC[i].load(Relaxed).wrapping_add(v), Relaxed);
    }
    #[inline(always)]
    pub(super) fn max(i: usize, v: u32) {
        if v > ACC[i].load(Relaxed) {
            ACC[i].store(v, Relaxed);
        }
    }
    #[inline(always)]
    pub(super) fn kicked() {
        KICK_END.store(cyc().max(1), Relaxed);
    }
    #[inline(always)]
    pub(super) fn entered(now: u32) {
        let k = KICK_END.swap(0, Relaxed);
        if k != 0 {
            add(7, now.wrapping_sub(k));
        }
    }
    /// Copies the accumulators out; `reset` zeroes them (start of a frame).
    pub fn take(out: &mut [u32; SLOTS], reset: bool) {
        for (o, a) in out.iter_mut().zip(&ACC) {
            *o = if reset { a.swap(0, Relaxed) } else { a.load(Relaxed) };
        }
        if reset {
            KICK_END.store(0, Relaxed);
        }
    }
}

/// Polls before a DMA is declared hung (~tens of ms; a row takes ~40 us).
const SPIN_LIMIT: u32 = 2_000_000;

#[repr(align(4))]
struct Buf(#[allow(dead_code)] [u8; ROW]);

/// Independent row streams ("lanes") the engine can follow at once. Today one:
/// the Cover keys path and the cover transition, which reads both its layers
/// as one interleaved row (two lanes on one channel would serialise and stall
/// the CPU on every row).
/// Every lane has its own ping-pong buffers and its own (pointer, length) tag;
/// the single DMA channel is shared, so a lane's kick waits for the previous
/// lane's transfer (`wait_idle` in `fetch`), which is ~40 us of DMA hidden
/// behind ~120 us of per-row compute.
pub const LANES: usize = 1;

struct Lane {
    /// Source address of the row a DMA fills / has filled (0 = none).
    tag_ptr: AtomicUsize,
    tag_len: AtomicUsize,
    /// Buffer holding (or being filled with) the tagged row.
    idx: AtomicUsize,
    bufs: UnsafeCell<[Buf; 2]>,
}

impl Lane {
    const fn new() -> Self {
        Self { tag_ptr: AtomicUsize::new(0), tag_len: AtomicUsize::new(0), idx: AtomicUsize::new(0), bufs: UnsafeCell::new([Buf([0; ROW]), Buf([0; ROW])]) }
    }
}

/// The prefetcher. One static instance serves the firmware; tests build their own.
pub struct Engine<const L: usize = LANES> {
    start: AtomicUsize,
    busy: AtomicUsize,
    /// Runtime switch (debug A/B), stored inverted so the whole static is zero-initialised
    /// (.bss, not .data: no flash image of the 3.8 KB buffers).
    disabled: AtomicBool,
    lanes: [Lane; L],
    hits: AtomicU32,
    misses: AtomicU32,
}

// SAFETY: used from the single compose core only; the DMA writes the buffer the
// CPU is not reading (ping-pong) and is waited on before the CPU touches it.
unsafe impl<const L: usize> Sync for Engine<L> {}

impl<const L: usize> Engine<L> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            start: AtomicUsize::new(0),
            busy: AtomicUsize::new(0),
            disabled: AtomicBool::new(false),
            lanes: [const { Lane::new() }; L],
            hits: AtomicU32::new(0),
            misses: AtomicU32::new(0),
        }
    }

    /// Installs the DMA hooks.
    pub fn install(&self, start: StartFn, busy: BusyFn) {
        self.clear_tags();
        self.start.store(start as usize, Relaxed);
        self.busy.store(busy as usize, Relaxed);
    }

    /// Runtime A/B switch; switching drops any prefetched row.
    pub fn set_enabled(&self, on: bool) {
        self.invalidate();
        self.disabled.store(!on, Relaxed);
    }

    /// `(hits, misses, enabled and hooks present)`, counters since boot.
    pub fn stats(&self) -> (u32, u32, bool) {
        (self.hits.load(Relaxed), self.misses.load(Relaxed), self.hooks().is_some())
    }

    fn hooks(&self) -> Option<(StartFn, BusyFn)> {
        let (s, b) = (self.start.load(Relaxed), self.busy.load(Relaxed));
        if s == 0 || b == 0 || self.disabled.load(Relaxed) {
            return None;
        }
        // SAFETY: only `install` stores these, from valid function pointers of exactly these types.
        Some(unsafe { (core::mem::transmute::<usize, StartFn>(s), core::mem::transmute::<usize, BusyFn>(b)) })
    }

    /// Waits for the channel to go idle. False if it never did (hung): the
    /// engine then turns itself off for good and callers copy plainly.
    fn wait_idle(&self, busy: BusyFn) -> bool {
        let mut n = 0;
        #[cfg(feature = "stage-profile")]
        let t0 = prof::cyc();
        while busy() {
            n += 1;
            if n > SPIN_LIMIT {
                self.disabled.store(true, Relaxed);
                self.clear_tags();
                return false;
            }
        }
        compiler_fence(SeqCst);
        #[cfg(feature = "stage-profile")]
        {
            let w = prof::cyc().wrapping_sub(t0);
            prof::add(2, w);
            prof::add(3, n);
            prof::max(4, w);
            if n != 0 {
                prof::add(8, 1);
            }
        }
        true
    }

    /// Drops the prefetched row (and waits out its DMA). Call whenever the art
    /// buffer may be rewritten in place or replaced.
    pub fn invalidate(&self) {
        let mut any = false;
        for l in &self.lanes {
            any |= l.tag_ptr.swap(0, Relaxed) != 0;
        }
        if any {
            if let Some((_, busy)) = self.hooks() {
                let _ = self.wait_idle(busy);
            }
        }
    }

    fn clear_tags(&self) {
        for l in &self.lanes {
            l.tag_ptr.store(0, Relaxed);
        }
    }

    /// Row `[at, at + n)` of `px` in aligned SRAM, and a DMA prefetch of the row
    /// `stride` bytes after it (`at + stride`, also `n` long) started. `None`: not applicable (no hooks, misaligned, `n` not a
    /// multiple of 4 or over [`ROW`], out of range) -- stage the row normally.
    /// `lane` picks the row stream (< [`LANES`], else `None`); a row from lane L is
    /// valid until the next call on lane L.
    pub fn fetch<'a>(&self, px: &'a [u8], lane: usize, at: usize, n: usize, stride: usize) -> Option<&'a [u8]> {
        let (start, busy) = self.hooks()?;
        #[cfg(feature = "stage-profile")]
        let t_in = prof::cyc();
        let lane = self.lanes.get(lane)?;
        let end = at.checked_add(n)?;
        if n == 0 || n > ROW || n % 4 != 0 {
            return None;
        }
        let src = px.get(at..end)?;
        let sp = src.as_ptr() as usize;
        if sp % 4 != 0 {
            return None;
        }
        let hit = lane.tag_ptr.load(Relaxed) == sp && lane.tag_len.load(Relaxed) == n;
        #[cfg(feature = "stage-profile")]
        if hit {
            prof::entered(t_in);
        }
        if !self.wait_idle(busy) {
            return None;
        }
        let idx = lane.idx.load(Relaxed) & 1;
        let base = lane.bufs.get().cast::<Buf>();
        // SAFETY: idx and idx ^ 1 are both < 2.
        let (mine, other) = unsafe { (base.add(idx).cast::<u8>(), base.add(idx ^ 1).cast::<u8>()) };
        if hit {
            self.hits.store(self.hits.load(Relaxed).wrapping_add(1), Relaxed);
        } else {
            #[cfg(feature = "stage-profile")]
            let tc = prof::cyc();
            // SAFETY: DMA idle; `mine` has ROW >= n bytes; `src` is art, never the static buffer.
            unsafe { core::ptr::copy_nonoverlapping(src.as_ptr(), mine, n) };
            #[cfg(feature = "stage-profile")]
            prof::add(6, prof::cyc().wrapping_sub(tc));
            self.misses.store(self.misses.load(Relaxed).wrapping_add(1), Relaxed);
        }
        lane.tag_ptr.store(0, Relaxed);
        // The next row, only if it lies wholly inside the art slice.
        let nx_at = at.checked_add(stride);
        if let Some(nx) = nx_at.and_then(|a| px.get(a..a.checked_add(n)?)) {
            lane.idx.store(idx ^ 1, Relaxed);
            lane.tag_len.store(n, Relaxed);
            lane.tag_ptr.store(nx.as_ptr() as usize, Relaxed);
            compiler_fence(SeqCst);
            #[cfg(feature = "stage-profile")]
            let tk = prof::cyc();
            start(other, nx.as_ptr(), n);
            #[cfg(feature = "stage-profile")]
            {
                prof::add(5, prof::cyc().wrapping_sub(tk));
                prof::kicked();
            }
        }
        #[cfg(feature = "stage-profile")]
        {
            prof::add(0, 1);
            prof::add(1, prof::cyc().wrapping_sub(t_in));
        }
        // SAFETY: `mine` holds n initialised bytes; the DMA writes the other buffer and nothing
        // writes this one before the next call.
        Some(unsafe { core::slice::from_raw_parts(mine, n) })
    }
}

impl<const L: usize> Default for Engine<L> {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether this build may use the prefetch at all.
pub const COMPILED: bool = cfg!(all(not(feature = "sram-compose"), not(feature = "staging-probe")));

static ENGINE: Engine = Engine::new();

/// Installs the firmware's DMA hooks. False (not installed) when this build
/// does not compile the capability.
pub fn install(start: StartFn, busy: BusyFn) -> bool {
    if COMPILED {
        ENGINE.install(start, busy);
    }
    COMPILED
}

/// See [`Engine::set_enabled`].
pub fn set_enabled(on: bool) {
    ENGINE.set_enabled(on);
}

/// See [`Engine::stats`].
pub fn stats() -> (u32, u32, bool) {
    ENGINE.stats()
}

/// Debug counters of the production engine, see [`prof::take`].
#[cfg(feature = "stage-profile")]
pub fn prof_take(out: &mut [u32; prof::SLOTS], reset: bool) {
    prof::take(out, reset);
}

/// See [`Engine::invalidate`].
#[inline]
pub fn invalidate() {
    if COMPILED {
        ENGINE.invalidate();
    }
}

/// See [`Engine::fetch`]; `None` always when the capability is compiled out.
#[inline]
pub(super) fn fetch(px: &[u8], lane: usize, at: usize, n: usize, stride: usize) -> Option<&[u8]> {
    if COMPILED {
        ENGINE.fetch(px, lane, at, n, stride)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each test has its own Engine; the hooks are plain functions, so the "DMA" state is per-test
    // via these statics only where a test needs a slow channel.
    static COPIES: AtomicU32 = AtomicU32::new(0);

    extern "C" fn start(d: *mut u8, s: *const u8, n: usize) {
        // SAFETY: test hook; the engine passes disjoint valid ranges.
        unsafe { core::ptr::copy_nonoverlapping(s, d, n) };
    }
    extern "C" fn counting_start(d: *mut u8, s: *const u8, n: usize) {
        COPIES.fetch_add(1, Relaxed);
        start(d, s, n);
    }
    extern "C" fn busy() -> bool {
        // Busy on every other poll so the wait loop runs; a copy has long finished.
        static POLL: AtomicU32 = AtomicU32::new(0);
        POLL.fetch_add(1, Relaxed) % 2 == 0
    }
    extern "C" fn hung() -> bool {
        true
    }

    fn art(rows: usize) -> Vec<u8> {
        (0..960 * rows).map(|i| (i * 7 + i / 960) as u8).collect()
    }

    fn engine() -> Engine<LANES> {
        let e = Engine::<LANES>::new();
        e.install(start, busy);
        e
    }

    #[test]
    fn sequential_rows_hit_and_equal_the_source() {
        let px = art(6);
        let e = engine();
        for r in 0..6 {
            assert_eq!(e.fetch(&px, 0, 960 * r, 960, 960).unwrap(), &px[960 * r..960 * (r + 1)], "row {r}");
        }
        assert_eq!(e.stats(), (5, 1, true));
    }

    #[test]
    fn strided_rows_prefetch_the_row_a_stride_on() {
        // Thumbnail shape: 400-byte windows of 960-byte rows.
        let px = art(6);
        let e = engine();
        for r in 0..5 {
            assert_eq!(e.fetch(&px, 0, 960 * r + 100, 400, 960).unwrap(), &px[960 * r + 100..960 * r + 500], "row {r}");
        }
        assert_eq!(e.stats(), (4, 1, true));
    }

    #[test]
    fn two_lanes_follow_two_layers_independently() {
        // The transition shape: lane 0 walks one image, lane 1 another, interleaved per row.
        let (a, b) = (art(5), art(5).iter().map(|v| !v).collect::<Vec<u8>>());
        let e = Engine::<2>::new();
        e.install(start, busy);
        for r in 0..5 {
            assert_eq!(e.fetch(&a, 0, 960 * r, 960, 960).unwrap(), &a[960 * r..960 * (r + 1)], "a {r}");
            assert_eq!(e.fetch(&b, 1, 960 * r, 960, 960).unwrap(), &b[960 * r..960 * (r + 1)], "b {r}");
        }
        assert_eq!(e.stats(), (8, 2, true));
    }

    #[cfg(feature = "stage-profile")]
    #[test]
    fn profile_counts_fetches_spins_and_waits() {
        let px = art(6);
        let e = engine();
        let mut o = [0u32; prof::SLOTS];
        prof::take(&mut o, true);
        for r in 0..6 {
            e.fetch(&px, 0, 960 * r, 960, 960).unwrap();
        }
        prof::take(&mut o, false);
        assert_eq!(o[0], 6, "fetch calls");
        assert!(o[3] >= 6, "the test busy() reports busy on alternate polls: {o:?}");
        assert!(o[8] >= 1 && o[8] <= 6, "{o:?}");
        prof::take(&mut o, true);
        prof::take(&mut o, false);
        assert_eq!(o, [0; prof::SLOTS]);
    }

    #[test]
    fn a_jump_misses_but_stays_correct() {
        let px = art(8);
        let e = engine();
        for r in [0, 1, 5, 6, 2, 3] {
            assert_eq!(e.fetch(&px, 0, 960 * r, 960, 960).unwrap(), &px[960 * r..960 * (r + 1)], "row {r}");
        }
        assert_eq!(e.stats(), (3, 3, true));
    }

    #[test]
    fn never_reads_past_the_art_buffer() {
        // Exactly 3 rows: the DMA may only be started for rows 1 and 2.
        let px = art(3);
        let e = Engine::<LANES>::new();
        e.install(counting_start, busy);
        COPIES.store(0, Relaxed);
        for r in 0..3 {
            let _ = e.fetch(&px, 0, 960 * r, 960, 960).unwrap();
        }
        assert_eq!(COPIES.load(Relaxed), 2);
    }

    #[test]
    fn invalidate_drops_a_stale_prefetch_after_an_in_place_rewrite() {
        let mut px = art(4);
        let e = engine();
        let _ = e.fetch(&px, 0, 0, 960, 960).unwrap(); // prefetches row 1
        px[960..1920].iter_mut().for_each(|b| *b = !*b); // art rewritten in place
        e.invalidate();
        let want = px[960..1920].to_vec();
        assert_eq!(e.fetch(&px, 0, 960, 960, 960).unwrap(), &want[..]);
    }

    #[test]
    fn tag_includes_the_length() {
        let px = art(4);
        let e = engine();
        let _ = e.fetch(&px, 0, 0, 960, 960).unwrap(); // tags row 1, length 960
        let got = e.fetch(&px, 0, 960, 480, 960).unwrap(); // same pointer, other length: a miss
        assert_eq!(got, &px[960..1440]);
        assert_eq!(e.stats().0, 0);
    }

    #[test]
    fn an_interleaved_slot_pair_row_is_one_transfer() {
        // The transition shape: n = stride = 1920 over a buffer of two pair rows.
        let px = art(4);
        let e = engine();
        assert_eq!(e.fetch(&px, 0, 0, 1920, 1920).unwrap(), &px[..1920]);
        assert_eq!(e.fetch(&px, 0, 1920, 1920, 1920).unwrap(), &px[1920..]);
        assert_eq!(e.stats(), (1, 1, true));
    }

    #[test]
    fn unsuitable_requests_fall_back() {
        let px = art(4);
        let e = engine();
        assert!(e.fetch(&px, 0, 0, 958, 958).is_none(), "n % 4");
        assert!(e.fetch(&px, 0, 2, 960, 960).is_none(), "misaligned source");
        assert!(e.fetch(&px, 0, 0, ROW + 4, ROW + 4).is_none(), "wider than a row");
        assert!(e.fetch(&px, 0, 960 * 3, 1920, 1920).is_none(), "out of range");
        assert!(e.fetch(&px, 0, usize::MAX - 2, 960, 960).is_none(), "overflow");
        let off = Engine::<LANES>::new();
        assert!(off.fetch(&px, 0, 0, 960, 960).is_none(), "no hooks");
        e.set_enabled(false);
        assert!(e.fetch(&px, 0, 0, 960, 960).is_none(), "disabled");
        assert!(engine().fetch(&px, LANES, 0, 960, 960).is_none(), "no such lane");
    }

    #[test]
    fn a_hung_channel_turns_the_engine_off() {
        let px = art(3);
        let e = Engine::<LANES>::new();
        e.install(start, hung);
        assert!(e.fetch(&px, 0, 0, 960, 960).is_none());
        assert!(!e.stats().2, "turned itself off");
    }
}
