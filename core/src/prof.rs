//! Debug-only sub-phase timers (bead pico-link-0f36, feature `art-profile`).
//!
//! `prof!(Slot::X)` times the rest of the enclosing scope into slot X, in
//! microseconds of a clock the platform installs. Without the feature the macro
//! expands to nothing, so shipping code is untouched. Output never changes.

/// What a timer measures. Slots overlap on purpose (a parent includes its
/// children); the reader subtracts.
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum Slot {
    /// `App::update_backdrop`, whole (includes the three below when a swap rebuilds).
    UpdateBackdrop,
    /// `Backdrop::cover` (ArtField::build incl. block_means and accent).
    Cover,
    /// `block_means` alone.
    BlockMeans,
    /// `Backdrop::with_thumbnail` (thumbnail_of).
    Thumbnail,
    /// `keys_to_art666`, summed over rows (includes `Staged` and the pack/dither).
    KeysToArt,
    /// `staged` bulk copies of art rows out of PSRAM, summed (compose side).
    Staged,
    /// `expand666` over the art rect of each row, summed.
    ExpandArt,
}

/// Number of slots.
pub const SLOTS: usize = 7;

#[cfg(feature = "art-profile")]
mod on {
    use super::{Slot, SLOTS};
    use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

    #[allow(clippy::declare_interior_mutable_const)]
    const ZERO: AtomicU32 = AtomicU32::new(0);
    static ACC: [AtomicU32; SLOTS] = [ZERO; SLOTS];
    static CLOCK: AtomicUsize = AtomicUsize::new(0);

    /// Installs the microsecond clock (a wrapping 32-bit counter).
    pub fn set_clock(f: extern "C" fn() -> u32) {
        CLOCK.store(f as usize, Relaxed);
    }

    fn now() -> u32 {
        let c = CLOCK.load(Relaxed);
        if c == 0 {
            return 0;
        }
        // SAFETY: only `set_clock` stores a non-zero value, and it stores a
        // valid `extern "C" fn() -> u32`.
        let f: extern "C" fn() -> u32 = unsafe { core::mem::transmute(c) };
        f()
    }

    /// Adds the elapsed time to its slot when dropped.
    pub struct Scope(Slot, u32);

    impl Drop for Scope {
        fn drop(&mut self) {
            ACC[self.0 as usize].fetch_add(now().wrapping_sub(self.1), Relaxed);
        }
    }

    pub fn scope(slot: Slot) -> Scope {
        Scope(slot, now())
    }

    /// Copies the accumulators to `out` and zeroes them.
    pub fn take(out: &mut [u32; SLOTS]) {
        for (o, a) in out.iter_mut().zip(&ACC) {
            *o = a.swap(0, Relaxed);
        }
    }
}

#[cfg(feature = "art-profile")]
pub use on::{scope, set_clock, take, Scope};

/// Times the rest of the enclosing scope into a [`Slot`](crate::prof::Slot).
#[cfg(feature = "art-profile")]
macro_rules! prof {
    ($slot:ident) => {
        let _prof = $crate::prof::scope($crate::prof::Slot::$slot);
    };    ($slot:ident, $src:ident, $scratch:ident) => {
        let _prof = $crate::prof::scope($crate::prof::Slot::$slot);
    };
}
#[cfg(all(not(feature = "art-profile"), not(feature = "staging-probe")))]
macro_rules! prof {
    ($slot:ident) => {};
    ($slot:ident, $src:ident, $scratch:ident) => {};
}
// Debug-only staging probe (bead pico-link-u4vc.2): the slots it brackets map to its scopes.
// `prof!(Staged, src, scratch)` may return early with the instrumented stage of a keys row.
#[cfg(all(not(feature = "art-profile"), feature = "staging-probe"))]
macro_rules! prof {
    (Staged, $src:ident, $scratch:ident) => {
        if let Some((p, n)) = $crate::stageprobe::probe_staged($src, $scratch) {
            // SAFETY: `probe_staged` returns a pointer to `n` initialised elements of `src`, the
            // caller's scratch or a static probe row, all valid at least until the next call.
            return unsafe { core::slice::from_raw_parts(p, n) };
        }
        let _prof = $crate::stageprobe::OthScope::new();
    };
    (KeysToArt) => {
        let _prof = $crate::stageprobe::KScope::new();
    };
    ($slot:ident) => {};
}
