//! Debug-only in-situ PSRAM staging probe (bead pico-link-u4vc.2, feature
//! `staging-probe`). Never compiled into shipping builds.
//!
//! Brackets the real per-row work of `ArtLayer::keys_to_art666` on the Rgb888
//! art path with the Cortex-M33 DWT cycle counter (one tick per core cycle, no
//! call overhead, unlike a `time_us_32` call): the whole row, the `staged`
//! call, and strictly the copy primitive, plus a few experiment modes
//! (aligned scratch, SRAM ldm8 copy, DMA prefetch of the next row). Output is
//! unchanged in every mode except 4 (copy skipped, debug garbage on purpose).
//!
//! Single writer (core 0 compose), so the accumulators are plain load/store
//! atomics, not read-modify-write.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

/// Accumulator slots (all cycles unless noted).
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum S {
    /// `keys_to_art666` rows that staged (count).
    Rows,
    /// Whole `keys_to_art666` body per row, summed.
    KTotal,
    /// The `staged_k` call (copy + kick + wait + bookkeeping), summed.
    KStaged,
    /// Strictly the copy (or the wait for the prefetched row), summed.
    KCopy,
    /// Second back-to-back copy of the same row (mode 6), summed.
    KCopy2,
    /// DMA kick (mode 3), summed.
    KKick,
    /// Time spent waiting for the prefetch DMA (mode 3), summed (part of `KCopy`).
    KWait,
    /// Verification compare time (verify flag), summed; excluded from KStaged/KTotal.
    KVerify,
    /// Bytes staged by `staged_k`.
    KBytes,
    /// Every caller of staged() (the old `Staged` slot): calls.
    AllCalls,
    /// Every caller: cycles inside the staged call.
    AllCyc,
    /// Every caller: bytes.
    AllBytes,
    /// Callers other than `keys_to_art666`: calls (cover build, block_means, thumbnail ...).
    OthCalls,
    /// Other callers: cycles.
    OthCyc,
    /// Per-row copy time histogram, 6 bins (edges 4500, 6750, 9000, 13500, 22500 cycles).
    H0,
    H1,
    H2,
    H3,
    H4,
    H5,
    /// Largest per-row copy time.
    CMax,
    /// Smallest per-row copy time (0 until the first row).
    CMin,
    /// Copy time of the first staged row of the frame.
    CFirst,
    /// Rows whose dst or src was not 4-byte aligned (baseline mode).
    Misal,
    /// dst address & 7 of the last baseline row (high bit 8 set when valid).
    DstLow,
    /// src address & 7 of the last baseline row.
    SrcLow,
    /// Prefetch hits / misses (mode 3).
    PfHit,
    PfMiss,
    /// Verify mismatches (rows whose staged bytes differ from the source).
    VfyBad,
}

/// Number of slots.
pub const SLOTS: usize = 32;

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicU32 = AtomicU32::new(0);
static ACC: [AtomicU32; SLOTS] = [ZERO; SLOTS];
/// 0 = probe off (original path), else `1 + mode`; bit 8 of the stored value = verify.
static MODE: AtomicU32 = AtomicU32::new(0);
/// Fallback clock (a wrapping 32-bit counter in core cycles) when DWT is dead.
/// True while a `keys_to_art666` row runs (set by its `KScope`).
static IN_KEYS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Set by `staged_k`; consumed by the row's `KScope` drop.
static STAGED_ROW: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static CLOCK: AtomicUsize = AtomicUsize::new(0);
static H_COPY: AtomicUsize = AtomicUsize::new(0);
static H_START: AtomicUsize = AtomicUsize::new(0);
static H_BUSY: AtomicUsize = AtomicUsize::new(0);

#[inline(always)]
fn add(s: S, v: u32) {
    let a = &ACC[s as usize];
    a.store(a.load(Relaxed).wrapping_add(v), Relaxed);
}

#[inline(always)]
fn put_max(s: S, v: u32) {
    let a = &ACC[s as usize];
    if v > a.load(Relaxed) {
        a.store(v, Relaxed);
    }
}

#[inline(always)]
fn put_min(s: S, v: u32) {
    let a = &ACC[s as usize];
    let c = a.load(Relaxed);
    if c == 0 || v < c {
        a.store(v, Relaxed);
    }
}

/// Core-cycle counter: DWT CYCCNT (0xE0001004) on the device, or the installed fallback.
#[inline(always)]
pub fn cyc() -> u32 {
    let c = CLOCK.load(Relaxed);
    if c != 0 {
        // SAFETY: only `set_clock` stores a non-zero value: a valid `extern "C" fn() -> u32`.
        let f: extern "C" fn() -> u32 = unsafe { core::mem::transmute(c) };
        return f();
    }
    #[cfg(target_arch = "arm")]
    {
        // SAFETY: DWT CYCCNT is a read-only-safe, always-mapped M33 register; the
        // firmware enables it (DEMCR.TRCENA, DWT_CTRL.CYCCNTENA) before turning the probe on.
        unsafe { core::ptr::read_volatile(0xE000_1004 as *const u32) }
    }
    #[cfg(not(target_arch = "arm"))]
    {
        0
    }
}

/// Installs a fallback cycle clock.
pub fn set_clock(f: extern "C" fn() -> u32) {
    CLOCK.store(f as usize, Relaxed);
}

/// Installs the C hooks: SRAM ldm8 copy, DMA start (32-bit, dst, src, bytes), DMA busy.
pub fn set_hooks(copy: extern "C" fn(*mut u8, *const u8, usize), start: extern "C" fn(*mut u8, *const u8, usize), busy: extern "C" fn() -> bool) {
    H_COPY.store(copy as usize, Relaxed);
    H_START.store(start as usize, Relaxed);
    H_BUSY.store(busy as usize, Relaxed);
}

/// Sets the mode: `None` = probe off, else (mode, verify).
pub fn set_mode(m: Option<(u32, bool)>) {
    MODE.store(m.map_or(0, |(m, v)| (1 + m) | if v { 0x100 } else { 0 }), Relaxed);
}

/// Current mode: `None` = off.
pub fn mode() -> Option<(u32, bool)> {
    let v = MODE.load(Relaxed);
    (v & 0xFF != 0).then(|| ((v & 0xFF) - 1, v & 0x100 != 0))
}

/// Copies the accumulators to `out` and zeroes them.
pub fn take(out: &mut [u32; SLOTS]) {
    for (o, a) in out.iter_mut().zip(&ACC) {
        *o = a.swap(0, Relaxed);
    }
}

const ROW: usize = 960;

/// 8-byte-aligned row buffer (the Rust `[u8; N]` scratch has alignment 1).
#[repr(align(8))]
pub struct RowBuf([u8; ROW]);

impl RowBuf {
    pub const fn new() -> Self {
        Self([0; ROW])
    }
}

impl Default for RowBuf {
    fn default() -> Self {
        Self::new()
    }
}

/// Two static, aligned buffers the prefetch DMA fills (mode 3).
struct Pf {
    buf: UnsafeCell<[RowBuf; 2]>,
    /// Source row address a DMA was started for (0 = nothing in flight / ready).
    tag: AtomicUsize,
    /// Buffer index that DMA writes / holds.
    idx: AtomicU32,
}

// SAFETY: accessed only from the single compose core; the DMA writes the buffer
// that the CPU is not reading (ping-pong, waited on before reuse).
unsafe impl Sync for Pf {}

/// The aligned scratch of modes 1 and 2.
struct Al(UnsafeCell<RowBuf>);
// SAFETY: single compose core.
unsafe impl Sync for Al {}
static AL: Al = Al(UnsafeCell::new(RowBuf::new()));

static PF: Pf = Pf { buf: UnsafeCell::new([RowBuf::new(), RowBuf::new()]), tag: AtomicUsize::new(0), idx: AtomicU32::new(0) };

fn busy() -> bool {
    let h = H_BUSY.load(Relaxed);
    if h == 0 {
        return false;
    }
    // SAFETY: stored by `set_hooks` from a valid `extern "C" fn() -> bool`.
    let f: extern "C" fn() -> bool = unsafe { core::mem::transmute(h) };
    f()
}

fn hook3(h: &AtomicUsize) -> Option<extern "C" fn(*mut u8, *const u8, usize)> {
    let v = h.load(Relaxed);
    // SAFETY: stored by `set_hooks` from a valid `extern "C" fn(*mut u8, *const u8, usize)`.
    (v != 0).then(|| unsafe { core::mem::transmute::<usize, extern "C" fn(*mut u8, *const u8, usize)>(v) })
}

fn wait_idle() {
    while busy() {}
}

fn bin(c: u32) -> S {
    match c {
        0..=4499 => S::H0,
        4500..=6749 => S::H1,
        6750..=8999 => S::H2,
        9000..=13499 => S::H3,
        13500..=22499 => S::H4,
        _ => S::H5,
    }
}

/// `keys_to_art666` row scope: adds the row's whole time to `KTotal` on drop.
pub struct KScope(u32);

impl KScope {
    #[inline(always)]
    pub fn new() -> Self {
        IN_KEYS.store(true, Relaxed);
        Self(cyc())
    }
}

impl Default for KScope {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for KScope {
    #[inline(always)]
    fn drop(&mut self) {
        IN_KEYS.store(false, Relaxed);
        // Only rows that went through `staged_k` count (others never staged).
        if STAGED_ROW.swap(false, Relaxed) {
            add(S::KTotal, cyc().wrapping_sub(self.0));
        }
    }
}

/// Old-style tally of one `staged()` call by any other caller.
pub struct OthScope(u32);

impl OthScope {
    #[inline(always)]
    pub fn new() -> Self {
        Self(cyc())
    }
}

impl Default for OthScope {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for OthScope {
    #[inline(always)]
    fn drop(&mut self) {
        let d = cyc().wrapping_sub(self.0);
        add(S::AllCalls, 1);
        add(S::AllCyc, d);
        add(S::OthCalls, 1);
        add(S::OthCyc, d);
    }
}

/// The real row staging for the Rgb888 Cover path, instrumented and with the experiment modes.
/// The next art row is assumed to follow `src` contiguously (a wrong guess only costs a prefetch miss).
/// Returns the staged row.
#[allow(clippy::too_many_lines)]
fn staged_k<'a>(src: &'a [u8], scratch: &'a mut [u8]) -> &'a [u8] {
    let Some((mode, verify)) = mode() else {
        // Probe off at runtime: the plain path.
        return match scratch.get_mut(..src.len()) {
            Some(d) => {
                d.copy_from_slice(src);
                d
            }
            None => src,
        };
    };
    let n = src.len();
    if n > ROW || scratch.len() < n {
        // Not the 320-px row this probe is built for: plain path, tallied as other.
        let _o = OthScope::new();
        return match scratch.get_mut(..n) {
            Some(d) => {
                d.copy_from_slice(src);
                d
            }
            None => src,
        };
    }
    let t0 = cyc();
    let mut t_copy = 0u32;
    let line: &'a [u8] = match mode {
        // 1: aligned scratch, normal copy_from_slice. 2: aligned scratch, SRAM ldm8 hook.
        1 | 2 => {
            // SAFETY: single compose core; the static row is only handed out until the next call.
            let d = unsafe { core::slice::from_raw_parts_mut(AL.0.get().cast::<u8>(), n) };
            let c0 = cyc();
            match (mode, hook3(&H_COPY)) {
                (2, Some(f)) if n % 32 == 0 => f(d.as_mut_ptr(), src.as_ptr(), n),
                _ => d.copy_from_slice(src),
            }
            t_copy = cyc().wrapping_sub(c0);
            d
        }
        // 3: DMA-prefetched rows, ping-pong static buffers.
        3 => {
            let idx = PF.idx.load(Relaxed) as usize & 1;
            let hit = PF.tag.load(Relaxed) == src.as_ptr() as usize;
            let base = PF.buf.get().cast::<RowBuf>();
            // SAFETY: `idx` and `idx ^ 1` are both < 2.
            let (mine, other) = unsafe { (base.add(idx).cast::<u8>(), base.add(idx ^ 1).cast::<u8>()) };
            let c0 = cyc();
            wait_idle();
            if hit {
                add(S::KWait, cyc().wrapping_sub(c0));
                add(S::PfHit, 1);
            } else {
                // SAFETY: DMA idle; `mine` is a ROW-byte buffer, n <= ROW, src is a distinct slice.
                unsafe { core::ptr::copy_nonoverlapping(src.as_ptr(), mine, n) };
                add(S::PfMiss, 1);
            }
            t_copy = cyc().wrapping_sub(c0);
            let k0 = cyc();
            PF.tag.store(0, Relaxed);
            if let Some(start) = hook3(&H_START) {
                {
                    PF.idx.store((idx ^ 1) as u32, Relaxed);
                    let nx = src.as_ptr().wrapping_add(n);
                    PF.tag.store(nx as usize, Relaxed);
                    start(other, nx, n);
                }
            }
            add(S::KKick, cyc().wrapping_sub(k0));
            // Row `idx` is stable until the next call: the DMA writes the other buffer.
            // SAFETY: `mine` holds n initialised bytes; nothing writes it before the next call.
            unsafe { core::slice::from_raw_parts(mine, n) }
        }
        // 4: copy skipped (compute-only; output is stale scratch).
        4 => &scratch[..n],
        // 0 and 6: baseline copy into the original scratch; 6 repeats it back to back.
        _ => {
            let d = &mut scratch[..n];
            let (dp, sp) = (d.as_ptr() as usize, src.as_ptr() as usize);
            if (dp | sp) & 3 != 0 {
                add(S::Misal, 1);
            }
            ACC[S::DstLow as usize].store(0x8 | (dp as u32 & 7), Relaxed);
            ACC[S::SrcLow as usize].store(sp as u32 & 7, Relaxed);
            let c0 = cyc();
            d.copy_from_slice(src);
            t_copy = cyc().wrapping_sub(c0);
            if mode == 6 {
                let c1 = cyc();
                d.copy_from_slice(src);
                add(S::KCopy2, cyc().wrapping_sub(c1));
            }
            d
        }
    };
    let t1 = cyc();
    let total = t1.wrapping_sub(t0);
    let mut vfy = 0u32;
    if verify && mode != 4 {
        let v0 = cyc();
        if line != src {
            add(S::VfyBad, 1);
        }
        vfy = cyc().wrapping_sub(v0);
        add(S::KVerify, vfy);
    }
    if ACC[S::Rows as usize].load(Relaxed) == 0 {
        ACC[S::CFirst as usize].store(t_copy, Relaxed);
    }
    STAGED_ROW.store(true, Relaxed);
    add(S::Rows, 1);
    add(S::KStaged, total);
    add(S::KCopy, t_copy);
    add(S::KBytes, n as u32);
    add(S::AllCalls, 1);
    add(S::AllCyc, total);
    add(S::AllBytes, n as u32);
    add(bin(t_copy), 1);
    put_max(S::CMax, t_copy);
    put_min(S::CMin, t_copy);
    // Verification ran inside the caller's KScope: take it back out of KTotal.
    if vfy != 0 {
        add(S::KTotal, vfy.wrapping_neg());
    }
    line
}

/// Entry from `staged()` (via `prof!`): the instrumented stage for the Rgb888 row of
/// `keys_to_art666`, as a raw (pointer, len) so the caller's borrows stay simple; `None` for every
/// other caller and for non-byte rows (those are tallied as "other" by `OthScope`).
#[inline]
pub fn probe_staged<T: Copy>(src: &[T], scratch: &mut [T]) -> Option<(*const T, usize)> {
    if !IN_KEYS.load(Relaxed) || core::mem::size_of::<T>() != 1 || mode().is_none() {
        return None;
    }
    // SAFETY: T is one byte (checked), so these are the same bytes as u8 slices.
    let (s, c) = unsafe {
        (core::slice::from_raw_parts(src.as_ptr().cast::<u8>(), src.len()), core::slice::from_raw_parts_mut(scratch.as_mut_ptr().cast::<u8>(), scratch.len()))
    };
    let r = staged_k(s, c);
    Some((r.as_ptr().cast::<T>(), r.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn fake_copy(d: *mut u8, s: *const u8, n: usize) {
        // SAFETY: test-only; the caller passes valid non-overlapping ranges.
        unsafe { core::ptr::copy_nonoverlapping(s, d, n) };
    }
    extern "C" fn fake_busy() -> bool {
        false
    }

    /// Every mode except 4 returns exactly the source bytes; prefetch hits on sequential rows
    /// and misses (but stays correct) on a jump. One test: the mode is global.
    #[test]
    fn modes_return_the_source_row() {
        set_hooks(fake_copy, fake_copy, fake_busy);
        let art: Vec<u8> = (0..960 * 8).map(|i| (i * 7 + i / 960) as u8).collect();
        for mode in [0u32, 1, 2, 3, 6] {
            set_mode(Some((mode, true)));
            let mut out = [0u32; SLOTS];
            take(&mut out);
            let order = [0usize, 1, 2, 5, 6, 7, 3];
            for &r in &order {
                let src = &art[960 * r..960 * (r + 1)];
                let mut scratch = [0u8; 960];
                let _k = KScope::new();
                let line = probe_staged(src, &mut scratch[..]).map(|(p, n)| unsafe { core::slice::from_raw_parts(p, n) }).unwrap();
                assert_eq!(line, src, "mode {mode} row {r}");
            }
            take(&mut out);
            assert_eq!(out[S::Rows as usize], order.len() as u32, "mode {mode} rows");
            assert_eq!(out[S::VfyBad as usize], 0, "mode {mode} verify");
            if mode == 3 {
                // 0 miss; 1 hit; 2 hit; 5 miss (prefetched 3); 6 hit; 7 hit; 3 miss.
                assert_eq!((out[S::PfHit as usize], out[S::PfMiss as usize]), (4, 3));
            }
        }
        set_mode(None);
    }
}
