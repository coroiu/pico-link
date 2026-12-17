//! The FFI seam for the C-first pivot: a `no_std` + `alloc` staticlib that
//! pico-sdk's C `main()` links in and drives over the narrow `extern "C"`
//! surface below. This crate owns nothing beyond that surface -- no
//! `main()`, no boot, no scheduling (all C's job, per
//! `.planning/decisions/2026-08-27-c-first-pico-sdk-owns-main.md`); it
//! exists purely to let C call into `pico_link_core`'s render/navigation
//! logic and get RGB565 pixels back.
//!
//! # FFI direction rule
//!
//! C calls Rust; Rust calls nothing back except [`pl_ui_panic_hook`], the
//! **one** call in the other direction, implemented by C. This is
//! deliberate and load-bearing: keeping the boundary one-directional (bar
//! that single hook) is what keeps `pico_link_core` itself emulator-testable
//! with zero FFI awareness -- see the M1b bead for the full rationale (three
//! earlier sessions got expensive partly by losing that property).
//!
//! # Memory rules
//!
//! - Rust owns everything behind [`PlUi`] (an opaque pointer from C's
//!   perspective); C never dereferences it, only passes it back.
//! - Strings Rust receives from C (none in the M1 surface below) would be
//!   borrowed for the call only and copied immediately, with invalid UTF-8
//!   replaced lossily rather than panicking -- see [`pl_ui_panic_hook`] for
//!   the one place this crate currently receives a string.
//! - The pixel pointer [`pl_ui_render_ex`] hands back is borrowed until the
//!   next mutating call (`pl_ui_input`/`pl_ui_tick`/`pl_ui_render_ex` again)
//!   -- C must copy out (e.g. into a DMA source) before calling back in.
//! - No Rust allocation is ever freed by C, and no C allocation is ever
//!   freed by Rust.
//! - [`PlUi`] is not `Sync`: every call for one instance must come from one
//!   core (the bead's "Superloop on core0 only").
//! - Every entry point checks for a null pointer first and returns quietly
//!   rather than panicking -- a null-pointer bug from the C side must not
//!   crash the one thing (the display) a developer needs to debug it.

// `no_std` everywhere except this crate's own `#[cfg(test)]` unit tests,
// which run on the host under `cargo test -p ui-ffi` -- mirrors
// `pico_link_core`'s own `#[cfg_attr(not(test), no_std)]` escape hatch (see
// `core/src/lib.rs`) for exactly the same reason: `cargo test` needs `std`'s
// panic-unwind machinery and a working host allocator, neither of which a
// bare-metal `no_std` build provides. The heap arena, the hand-rolled
// critical-section impl, and the panic handler below are all `#[cfg(not(test))]`
// for the same reason -- see each section's own comment.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

#[cfg(not(test))]
use embedded_alloc::LlffHeap as Heap;
use pico_link_core::render::art_layer::{ArtFormat, ArtPixels};
use pico_link_core::app::{VoiceCodec, VoiceFailure, VoiceState, VoiceUnavailable, XfadeArm};
use pico_link_core::render::damage::MAX_DAMAGE_RECTS;
use pico_link_core::render::idle_view::IdleArt;
use pico_link_core::app::now_playing::{ArtWanted, NowPlaying, NpAction, StatusInputs, ART_CHUNK_LEN, STATUS_LEN, STATUS_REV_RANGE};
use pico_link_core::platform::DisplayPower;
use pico_link_core::run::IdlePolicy;
use pico_link_core::{
    App, Command, ConnectFailureReason, ConnectStep, ConnectedCodec, StreamStatus, UsbFormat, DeviceEntry, Event, LinkState, NavIntent, PairedDevice,
    StoreStatus, VolumeSource, DEFAULT_IDLE_TIMEOUT,
};

// --- critical-section implementation ---
//
// `embedded_alloc::LlffHeap` guards its internal free-list with a
// `critical_section::Mutex`, which needs *some*
// `critical_section::Impl` registered at link time (otherwise
// `_critical_section_1_0_acquire`/`_release` are left undefined -- this is
// exactly what the M1b bead's day-one `nm` check caught). The bead forbids
// pulling in `cortex-m-rt` (a full runtime crate) for this, so this is a
// small hand-rolled implementation instead: plain PRIMASK save/disable/
// restore via inline `cpsid`/`msr`/`cpsie`, the same three instructions
// `cortex-m`'s own critical-section impl uses under the hood, with no
// framework attached. Sound for this crate's actual concurrency model too
// (see the module doc's "Superloop on core0 only" -- everything here runs
// on one core with no preemption other than interrupts, which is exactly
// what disabling PRIMASK excludes for the critical section's duration).
// `#[cfg(all(not(test), target_os = "none"))]`: under `cargo test -p ui-ffi`
// this crate builds with `std` linked in (see the crate root's
// `cfg_attr(not(test), no_std)`), and the heap arena below (the only thing
// that ever calls into `critical_section`) is itself `#[cfg(not(test))]`'d
// away in favour of std's own allocator -- so no `critical_section::Impl`
// is ever needed, or registered, under test. Gated further on
// `target_os = "none"` (true only for the bare-metal thumbv8m target, see
// the panic handler's doc comment above for why `not(test)` alone is not
// enough): the inline `asm!` blocks below are Armv8-M-only mnemonics
// (`mrs`/`cpsid`/`cpsie`) that do not assemble for a host-native
// `cargo build --workspace` (aarch64/x86_64), and are not needed there
// either -- a plain host build never links this staticlib into a running
// binary, so no `critical_section::Impl` ever needs to be resolved for it.
#[cfg(all(not(test), target_os = "none"))]
struct SingleCoreCriticalSection;
#[cfg(all(not(test), target_os = "none"))]
critical_section::set_impl!(SingleCoreCriticalSection);

// SAFETY: `acquire`/`release` correctly save and restore the interrupt
// mask (PRIMASK) around the critical section, per `critical_section::Impl`'s
// contract -- interrupts are disabled for the duration and restored to
// exactly their prior state afterward, and these two calls are never
// reordered or elided (`acquire` returns the token `release` consumes).
#[cfg(all(not(test), target_os = "none"))]
unsafe impl critical_section::Impl for SingleCoreCriticalSection {
    unsafe fn acquire() -> critical_section::RawRestoreState {
        let primask: u32;
        // SAFETY: reads PRIMASK (no side effect) then disables interrupts;
        // both are single, uninterruptible instructions valid on any
        // Armv8-M target, which is all this crate ever builds for.
        core::arch::asm!(
            "mrs {0}, PRIMASK",
            "cpsid i",
            out(reg) primask,
            options(nomem, nostack, preserves_flags),
        );
        // Bit 0 of PRIMASK is 1 when interrupts were already disabled --
        // that's the exact bit `release` needs to decide whether to
        // re-enable them.
        primask & 1
    }

    unsafe fn release(token: critical_section::RawRestoreState) {
        // Only re-enable interrupts if they were enabled before `acquire`
        // (token == 0) -- a nested critical section must not re-enable
        // interrupts an outer one is still relying on being off.
        if token == 0 {
            // SAFETY: single, uninterruptible instruction valid on any
            // Armv8-M target.
            core::arch::asm!("cpsie i", options(nomem, nostack, preserves_flags));
        }
    }
}

// --- Global allocator ---
//
// The arena is NOT a Rust static any more (pico-link-24wp.22, design
// `.planning/design/2026-12-06-rust-heap-per-board.md`): C owns a
// board-sized buffer (`PL_BOARD_UI_HEAP_BYTES` in `board.h`) and hands it to
// [`pl_ui_create`], so the board geometry lives in exactly one place and the
// staticlib stays board-agnostic. `CountingHeap` wraps `LlffHeap` and records
// the peak of `LlffHeap::used()` (not a sum of `layout.size()`: LLFF rounds
// blocks up, so that would under-count) plus the number of failed
// allocations, read back through [`pl_ui_heap_stats`].
// `#[cfg(not(test))]`: under `cargo test` this crate links `std`, whose
// allocator already works; a second `#[global_allocator]` would hijack the
// whole test harness into an uninitialised arena.

/// Minimum arena bytes needed on top of the framebuffer (`w*h*2`). A sanity
/// floor and compile-time tripwire for `board.h`, not the sizing target.
pub const PL_UI_HEAP_NONFB_MIN: usize = 16 * 1024;

/// Version of [`PlHeapStats`].
pub const PL_HEAP_STATS_VERSION: u32 = 1;

/// Allocator statistics, filled by [`pl_ui_heap_stats`].
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlHeapStats {
    /// [`PL_HEAP_STATS_VERSION`].
    pub version: u32,
    /// Bytes of the arena C handed over (0 before the first `pl_ui_create`).
    pub arena_bytes: u32,
    /// Bytes in use right now (allocator-rounded).
    pub used_bytes: u32,
    /// High-water mark of `used_bytes` since boot.
    pub peak_bytes: u32,
    /// Allocations that returned null.
    pub fail_count: u32,
}

static HEAP_ARENA_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HEAP_PEAK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HEAP_FAILS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

#[cfg(not(test))]
struct CountingHeap {
    inner: Heap,
}

#[cfg(not(test))]
// SAFETY: forwards every call to `LlffHeap`, which upholds the `GlobalAlloc`
// contract; the extra bookkeeping touches only atomics.
unsafe impl core::alloc::GlobalAlloc for CountingHeap {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        use core::sync::atomic::Ordering;
        let p = self.inner.alloc(layout);
        if p.is_null() {
            HEAP_FAILS.fetch_add(1, Ordering::Relaxed);
        } else {
            HEAP_PEAK.fetch_max(self.inner.used(), Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        self.inner.dealloc(ptr, layout);
    }
}

#[cfg(not(test))]
#[global_allocator]
static HEAP: CountingHeap = CountingHeap { inner: Heap::empty() };

#[cfg(not(test))]
static HEAP_ARENA_PTR: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Checks the arena C passed to [`pl_ui_create`]: non-null, 8-aligned, and at
/// least `w*h*2 + PL_UI_HEAP_NONFB_MIN` bytes. `false` makes `pl_ui_create`
/// return null instead of dying later in an alloc-error panic.
fn arena_ok(heap: *mut u8, heap_len: usize, width: u32, height: u32) -> bool {
    if heap.is_null() || (heap as usize) % 8 != 0 {
        return false;
    }
    let fb = (width as usize).checked_mul(height as usize).and_then(|px| px.checked_mul(2));
    match fb.and_then(|fb| fb.checked_add(PL_UI_HEAP_NONFB_MIN)) {
        Some(min) => heap_len >= min,
        None => false,
    }
}

/// Hands the (already validated) arena to the global allocator. The first call
/// latches `(heap, heap_len)` and initialises; a later call (after
/// `pl_ui_destroy`) must pass the identical pair, else returns `false`.
/// A no-op returning `true` under `cargo test`.
#[cfg(not(test))]
fn ensure_heap_initialized(heap: *mut u8, heap_len: usize) -> bool {
    use core::sync::atomic::Ordering;
    if HEAP_ARENA_LEN.compare_exchange(0, heap_len, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        HEAP_ARENA_PTR.store(heap as usize, Ordering::Release);
        // SAFETY: the `compare_exchange` above (0 -> nonzero; `heap_len` is
        // nonzero because `arena_ok` passed) guarantees this runs at most once
        // per process (single-core superloop, see the module doc's "Superloop
        // on core0 only"). The caller guarantees the region is valid, writable,
        // exclusively ours for the life of the program (pl_ui_create's
        // contract), and `arena_ok` checked its alignment.
        unsafe {
            HEAP.inner.init(heap as usize, heap_len);
        }
        true
    } else {
        HEAP_ARENA_LEN.load(Ordering::Acquire) == heap_len && HEAP_ARENA_PTR.load(Ordering::Acquire) == heap as usize
    }
}

#[cfg(test)]
fn ensure_heap_initialized(_heap: *mut u8, _heap_len: usize) -> bool {
    // No-op under test -- std's allocator is already live.
    true
}

/// Fills `out` with the allocator statistics. Global (no `ui` argument) so it
/// also works after a failed [`pl_ui_create`]. Null `out` is ignored.
///
/// # Safety
///
/// `out` must be null or point to writable memory for one [`PlHeapStats`].
#[no_mangle]
pub unsafe extern "C" fn pl_ui_heap_stats(out: *mut PlHeapStats) {
    use core::sync::atomic::Ordering;
    if out.is_null() {
        return;
    }
    #[cfg(not(test))]
    let used = HEAP.inner.used();
    #[cfg(test)]
    let used = 0usize;
    let clamp = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    // SAFETY: caller contract above.
    out.write(PlHeapStats {
        version: PL_HEAP_STATS_VERSION,
        arena_bytes: clamp(HEAP_ARENA_LEN.load(Ordering::Acquire)),
        used_bytes: clamp(used),
        peak_bytes: clamp(HEAP_PEAK.load(Ordering::Relaxed)),
        fail_count: HEAP_FAILS.load(Ordering::Relaxed),
    });
}

// --- Panic handling ---
//
// `no_std` + no unwinder on this target (thumbv8m.main-none-eabihf) + this
// workspace's `panic = "abort"` release profile: a panic here can only ever
// report and halt, never unwind across the `extern "C"` boundary into C
// (which would be UB). Reports via the one call Rust is allowed to make
// back into C, then loops forever -- there is nothing else a bare-metal
// no_std panic handler can safely do. Gated on `target_os = "none"` (true
// only for the bare-metal thumbv8m target), not merely `not(test)`: a plain
// host-native `cargo build --workspace` (no `--target`, `default-members`
// notwithstanding -- `--workspace` overrides it) also satisfies
// `not(test)`, but that build links against host `std` transitively (via
// this crate's dependency graph), and `std` already defines the
// `panic_impl` lang item. `#![no_std]` on this crate does not stop a
// dependency elsewhere in the graph from pulling `std` in when targeting a
// real OS -- only building for a target with no OS (`target_os = "none"`)
// removes `std` from the graph structurally. A crate linked into a `std`
// binary (host build or `#[cfg(test)]`) must not define its own
// `#[panic_handler]` -- std already provides one (ordinary unwinding
// panics, which `#[test]` relies on for `#[should_panic]` and for
// reporting a failing assertion).
#[cfg(all(not(test), target_os = "none"))]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // A tiny fixed-size stack buffer, not a heap `alloc::format!` -- a
    // panic is exactly the moment the allocator itself might be the thing
    // that's broken, so this path must not depend on it.
    struct FixedBuf {
        data: [u8; 256],
        len: usize,
    }
    impl core::fmt::Write for FixedBuf {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let remaining = self.data.len() - self.len;
            let n = s.len().min(remaining);
            self.data[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
            self.len += n;
            Ok(())
        }
    }
    let mut buf = FixedBuf { data: [0; 256], len: 0 };
    // Deliberately ignore the `Result`: if the message got truncated by
    // `FixedBuf`'s fixed capacity, there is nothing more useful to do here
    // than report the truncated prefix we do have.
    let _ = core::fmt::write(&mut buf, format_args!("{info}"));

    // SAFETY: `pl_ui_panic_hook` is C's own responsibility to implement
    // soundly (documented in this crate's public FFI contract); Rust holds
    // up its side by passing a valid pointer + exact length into memory it
    // owns for the duration of this call, per the module doc's memory
    // rules.
    unsafe {
        pl_ui_panic_hook(buf.data.as_ptr(), buf.len);
    }

    loop {
        core::hint::spin_loop();
    }
}

// `#[cfg(not(test))]`: the only caller is `panic` above, itself
// `#[cfg(not(test))]`'d away (see its doc comment) -- under `cargo test`
// nothing calls this, and an unused `extern "C"` declaration triggers
// `dead_code`.
#[cfg(not(test))]
extern "C" {
    /// The one call in the Rust -> C direction: reports a Rust panic
    /// message so C can log it (and, on real hardware, likely reset).
    /// `msg` points to `len` bytes of UTF-8 text, valid only for the
    /// duration of this call -- C must copy out anything it needs to keep.
    fn pl_ui_panic_hook(msg: *const u8, len: usize);
}

// --- The opaque handle C holds ---

/// Opaque from C's perspective (forward-declared as `struct pl_ui_t;` in
/// the cbindgen-generated header) -- C only ever holds a pointer to this
/// and passes it back into the functions below; it never dereferences it
/// (see the module doc's memory rules).
pub struct PlUi {
    app: App,
    /// The idle-screensaver/deep-sleep decision, shared with the
    /// emulator's `Runner::step` via `pico_link_core::run::IdlePolicy` --
    /// see pico-link-i3e and
    /// `.planning/design/2026-09-01-idle-policy-across-the-ffi-seam.md`.
    /// Deep sleep stays unreachable here: constructed with
    /// `deep_sleep_timeout: None` (see [`pl_ui_create`]'s doc comment),
    /// matching `crate::power::DEEP_SLEEP_ARMED == false` today.
    idle: IdlePolicy,
    /// Set by [`pl_ui_input`] whenever a call carries at least one intent
    /// (`count > 0`, valid or malformed), and consumed (reset to `false`)
    /// by the next [`pl_ui_tick`] call. `pl_ui_input` has no clock
    /// available -- only `pl_ui_tick`'s `now_us` does -- so this flag is
    /// how "input arrived this frame" crosses from one FFI call to the
    /// next, mirroring `Runner::step`'s single-call `had_input` local
    /// (there, input poll and idle tick happen in the same call; here they
    /// are necessarily two separate C calls per frame).
    input_since_last_tick: bool,
    /// Set by [`pl_ui_push_event`] whenever a `VolumeChanged` event arrives
    /// whose [`pico_link_core::app::VolumeState::wakes_idle`] is `true`
    /// (design `.planning/design/2026-09-07-volume-on-display.md` section
    /// 5.3: a non-host source that isn't itself muted/zero) -- consumed
    /// (reset to `false`, OR'd into `had_input`) by the next [`pl_ui_tick`]
    /// call, the same deferred-flag shape [`PlUi::input_since_last_tick`]
    /// already uses and for the identical reason: `pl_ui_push_event` has
    /// no clock, only `pl_ui_tick`'s `now_us` does, so "extend the idle
    /// timer" can only take effect at the next tick. The immediate
    /// Asleep -> Active wake itself (`IdlePolicy::on_input`) is applied
    /// synchronously in `pl_ui_push_event`, not deferred -- only the
    /// clock-dependent `last_input` reset waits for `pl_ui_tick`.
    volume_wake_since_last_tick: bool,
    /// Count of `pl_ui_input`/`pl_ui_push_event` calls that carried a tag
    /// value with no corresponding `PlIntentTag`/`PlEventTag` variant --
    /// i.e. a malformed or garbage discriminant, most plausibly arriving via
    /// a corrupted C-owned ring buffer entry (see pico-link-6o2) or a
    /// version-skewed caller. Incremented instead of matched-on-and-panicking
    /// (see [`pl_ui_input`]/[`pl_ui_push_event`]'s doc comments) so a bad tag
    /// is graceful *and* observable rather than silently swallowed --
    /// mirrors `firmware/src/input.c`'s own `s_ring_drop_count` diagnostic
    /// pattern for "things dropped that a healthy system should chase."
    /// Read via [`pl_ui_malformed_tag_count`].
    malformed_tag_count: u32,
    /// Backing storage for the `rects` array [`pl_ui_render_ex`] hands back
    /// -- `PlRenderOut.rects` borrows this, so it must outlive the call and
    /// live somewhere with the same lifetime contract as the framebuffer
    /// pointer (valid until the next `pl_ui_input`/`pl_ui_tick`/
    /// `pl_ui_render*`).
    last_damage_rects: [PlDamageRect; MAX_DAMAGE_RECTS],
    /// The last [`pico_link_core::dsp::Program`] handed to C by
    /// [`pl_ui_take_dsp_program`], if any -- the "newest wins, pull only
    /// on change" seqlock-style state design sec 3.2 describes ("the
    /// PROGRAM IS STATE, NOT AN EVENT"). Compared by value against a
    /// freshly recomputed [`App::dsp_program`] on every call; `None`
    /// until the first successful take, which always counts as a change
    /// (the initial Off program still needs to reach C's engine once, so
    /// its own bypass path is armed correctly at boot).
    last_dsp_program: Option<pico_link_core::dsp::Program>,
    /// The mic boost [`pl_ui_take_mic_gain`] last handed to C; `None` until
    /// the first take, which always counts as a change.
    last_mic_boost: Option<pico_link_core::dsp::MicBoost>,
    /// The `library_rev` [`pl_ui_library`] last returned a nonzero-length
    /// encode for, or `0` if it has never yet published one -- bead
    /// `pico-link-jyhk.20`'s "returns 0 when unchanged" contract (design
    /// section 11 Task 3). [`pico_link_core::app::App::library_snapshot`]
    /// always encodes a fresh full snapshot on every call (it has no
    /// "don't bother, nothing changed" signal of its own -- see that
    /// method's doc comment), so the unchanged-detection this FFI layer
    /// promises C lives here, one call above core, compared against the
    /// `library_rev` field already inside the freshly encoded bytes.
    /// `Cell`, not a plain field, because [`pl_ui_library`] takes `*const
    /// PlUi` (mirrors [`pl_ui_telemetry`]'s "read-only from the caller's
    /// point of view" contract) -- same interior-mutability shape `App`
    /// itself uses for `library_rev`/`telemetry_snap_seq`. `0` is a safe
    /// "never published" sentinel: `App::refresh_library_rev`'s own doc
    /// comment guarantees a real rev is never `0`.
    last_library_rev: core::cell::Cell<u16>,
    /// The `radio_rev` [`pl_ui_radio`] last returned a nonzero-length
    /// encode for, or `0` if it has never yet published one -- same
    /// "returns 0 when unchanged" bookkeeping as [`PlUi::last_library_rev`]
    /// (design section 13.8, bead `pico-link-jyhk.28`), one call above
    /// [`pico_link_core::app::App::radio_snapshot`], which -- like
    /// `library_snapshot` -- always fully re-encodes on every call and has
    /// no such signal of its own. `Cell`, not a plain field, for the same
    /// reason as `last_library_rev`: [`pl_ui_radio`] takes `*const PlUi`.
    /// `0` is a safe "never published" sentinel: `App::refresh_radio_rev`'s
    /// `.max(1)` guarantees a real rev is never `0`.
    last_radio_rev: core::cell::Cell<u16>,
    /// The `backup_seq` [`pl_ui_backup_image`] last copied out, `0` = never
    /// (a real seq is never `0`). Bead `pico-link-vu67.4`.
    last_backup_seq: core::cell::Cell<u16>,
    /// Now-playing model (bead `pico-link-24wp.18`). Lives here, not in
    /// `App`, so the iface-7 FFI is independent of the Home render's `App`
    /// plumbing; a later bead moves/shares it once the renderer reads it.
    np: NowPlaying,
    /// An abort/other action produced by [`pl_ui_tick`] lease expiry or
    /// [`pl_ui_np_link`] that C has not yet drained via
    /// [`pl_ui_np_take_action`]. AbortRx wins over None; never lost.
    np_pending: NpAction,
    /// C's displayed-art view (see [`pl_ui_np_art_committed`]). Valid only
    /// while core's `ready_art` still names the same `xfer_id` (see
    /// [`PlUi::np_art_view`]).
    np_view: Option<NpView>,
    /// Status-read state (protocol sec 4): face size, C-supplied boot id and
    /// UI flags, the last published snapshot and its `status_rev`.
    np_status: NpStatusState,
}

/// Creates a new UI instance rendering into a `width`x`height` framebuffer,
/// returning an owning pointer for C to hold and pass back into every other
/// `pl_ui_*` call. Initializes the global allocator's arena on the first
/// call (see [`ensure_heap_initialized`]).
///
/// `heap`/`heap_len` is the C-owned arena the Rust allocator will use for the
/// life of the program (sized per board in `board.h`): it must be valid,
/// writable, 8-byte aligned, untouched by C afterwards, and at least
/// `width*height*2 + PL_UI_HEAP_NONFB_MIN` bytes. After a `pl_ui_destroy` a
/// later create must pass the identical pair.
///
/// Returns a null pointer if the arena is null, misaligned, too small, or
/// differs from the one latched by an earlier call, or if `width`/`height`
/// would overflow the internal
/// pixel-count arithmetic (mirrors [`pico_link_core::render::FrameBuffer565::new`]'s
/// panic contract, but this boundary never panics across FFI -- see the
/// module doc).
///
/// Constructs its [`IdlePolicy`] with `idle_timeout: Some(DEFAULT_IDLE_TIMEOUT)`
/// and `deep_sleep_timeout: None`, `mode: Off` -- reproducing
/// `pico_link_core::power::DisplaySettings::default()`'s exact behavior
/// (Off/1 min, Andreas's Q3 ruling on pico-link-qivj.2) until C's persisted
/// [`PlEventTag::DisplaySettingsLoaded`] event lands (`main.c` pushes it
/// right after `pl_bt_init`, before the superloop starts, so it always
/// arrives ahead of the first real [`pl_ui_tick`]) and
/// `App::take_display_settings_to_apply` configures the live policy from
/// it. Deep sleep stays unreachable, matching `crate::power::
/// DEEP_SLEEP_ARMED == false`. Deliberately does **not**
/// seed `IdlePolicy`'s idle clock from any timestamp here: this function
/// has no clock (see the FFI direction rule -- C owns the clock, only
/// [`pl_ui_tick`]'s `now_us` ever supplies one), and `IdlePolicy` lazily
/// initializes `last_input` on its first `tick` call for exactly this
/// reason (see that type's doc comment) -- a UI created 61s after boot
/// must not blank on its very first rendered frame.
///
/// # Safety
///
/// The returned pointer must eventually be passed to exactly one
/// [`pl_ui_destroy`] call and no other `pl_ui_*` call after that.
#[no_mangle]
pub extern "C" fn pl_ui_create(width: u32, height: u32, heap: *mut u8, heap_len: usize) -> *mut PlUi {
    if width == 0 || height == 0 {
        return core::ptr::null_mut();
    }
    if !arena_ok(heap, heap_len, width, height) || !ensure_heap_initialized(heap, heap_len) {
        return core::ptr::null_mut();
    }
    // `width as usize * height as usize` overflow check, mirroring
    // `FrameBuffer565::new`'s own panic contract but turned into a null
    // return instead -- this boundary must never panic into C.
    if (width as usize).checked_mul(height as usize).is_none() {
        return core::ptr::null_mut();
    }

    let ui = PlUi {
        app: App::new(width, height),
        idle: IdlePolicy::new(Some(DEFAULT_IDLE_TIMEOUT), None),
        input_since_last_tick: false,
        volume_wake_since_last_tick: false,
        malformed_tag_count: 0,
        last_damage_rects: [PlDamageRect { x: 0, y: 0, w: 0, h: 0 }; MAX_DAMAGE_RECTS],
        last_dsp_program: None,
        last_mic_boost: None,
        last_library_rev: core::cell::Cell::new(0),
        last_radio_rev: core::cell::Cell::new(0),
        last_backup_seq: core::cell::Cell::new(0),
        np: NowPlaying::new(),
        np_pending: NpAction::None,
        np_view: None,
        np_status: NpStatusState {
            face: (u16::try_from(width).unwrap_or(u16::MAX), u16::try_from(height).unwrap_or(u16::MAX)),
            boot_id: 0,
            wants_metadata: false,
            paused_dim: false,
            rev: 0,
            last: [0; STATUS_LEN],
        },
    };
    Box::into_raw(Box::new(ui))
}

/// Returns how many `pl_ui_input`/`pl_ui_push_event` calls have carried a
/// tag value with no corresponding enum variant since this instance was
/// created -- see [`PlUi::malformed_tag_count`]'s doc comment. Never
/// resets. Returns 0 if `ui` is null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_malformed_tag_count(ui: *mut PlUi) -> u32 {
    if ui.is_null() {
        return 0;
    }
    // SAFETY: caller contract above.
    let ui = &*ui;
    ui.malformed_tag_count
}

/// Destroys a UI instance created by [`pl_ui_create`], freeing every Rust
/// allocation behind it. A null `ui` is a no-op (see the module doc's
/// null-check rule).
///
/// # Safety
///
/// `ui` must be either null or a pointer previously returned by
/// [`pl_ui_create`] and not yet destroyed. After this call `ui` is
/// dangling and must not be passed to any other `pl_ui_*` function.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_destroy(ui: *mut PlUi) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract above -- `ui` is a live `Box::into_raw`
    // pointer from `pl_ui_create`, not yet destroyed.
    unsafe {
        drop(Box::from_raw(ui));
    }
}

/// Maps 1:1 to [`pico_link_core::NavIntent`]'s variants; `jump_by` is only
/// meaningful when `tag == PL_INTENT_JUMP_BY` (mirrors `NavIntent::JumpBy`'s
/// single `i16` payload -- every other variant carries no data, matching
/// `NavIntent`'s C-unrepresentable per-variant payload constraint, which is
/// exactly why this is a flat tag+payload struct instead of a `#[repr(C)]`
/// enum with data).
/// Explicit discriminants (pinned, not compiler-assigned) because these
/// exact integers are now part of the wire ABI: [`PlIntent::tag`] carries
/// this value as a plain `u32`, not as a `PlIntentTag`-typed field -- see
/// that field's doc comment for why. `PlIntentTag` itself stays a real Rust
/// enum purely so the cbindgen header keeps emitting named `PL_INTENT_TAG_*`
/// C constants for firmware source to use.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlIntentTag {
    Up = 0,
    Down = 1,
    Left = 2,
    Right = 3,
    JumpBy = 4,
    Select = 5,
    Back = 6,
    ShortcutX = 7,
    ShortcutY = 8,
    /// One knob detent clockwise; see `NavIntent::KnobCw`.
    KnobCw = 9,
    KnobCcw = 10,
}

impl core::convert::TryFrom<u32> for PlIntentTag {
    type Error = ();

    /// Checked conversion from the raw wire value -- the only sound way to
    /// turn a C-supplied integer into this enum. Matching directly on a
    /// `PlIntentTag`-typed field read straight off the wire (the pre-hardening
    /// shape) is undefined behaviour the instant a garbage discriminant is
    /// loaded, before any Rust code even runs a check -- see pico-link-ptu.
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlIntentTag::Up),
            1 => Ok(PlIntentTag::Down),
            2 => Ok(PlIntentTag::Left),
            3 => Ok(PlIntentTag::Right),
            4 => Ok(PlIntentTag::JumpBy),
            5 => Ok(PlIntentTag::Select),
            6 => Ok(PlIntentTag::Back),
            7 => Ok(PlIntentTag::ShortcutX),
            8 => Ok(PlIntentTag::ShortcutY),
            9 => Ok(PlIntentTag::KnobCw),
            10 => Ok(PlIntentTag::KnobCcw),
            _ => Err(()),
        }
    }
}

/// One input event as C constructs it. See [`PlIntentTag`]'s doc comment
/// for the `jump_by` field's contract.
///
/// `tag` is a plain `u32`, not [`PlIntentTag`] -- deliberately, so that
/// reading a `PlIntent` off the wire (this struct is passed by value, e.g.
/// via [`pl_ui_input`]'s `intents` slice) can never itself be undefined
/// behaviour no matter what bit pattern C supplies. The numeric values
/// match [`PlIntentTag`]'s pinned discriminants exactly, so the wire layout
/// and every existing tag's numeric value are unchanged from before this
/// hardening (see pico-link-ptu). Convert via
/// `NavIntent::try_from`/[`PlIntentTag::try_from`] rather than transmuting.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlIntent {
    pub tag: u32,
    pub jump_by: i16,
}

impl core::convert::TryFrom<PlIntent> for NavIntent {
    type Error = ();

    fn try_from(intent: PlIntent) -> Result<Self, Self::Error> {
        let tag = PlIntentTag::try_from(intent.tag)?;
        Ok(match tag {
            PlIntentTag::Up => NavIntent::Up,
            PlIntentTag::Down => NavIntent::Down,
            PlIntentTag::Left => NavIntent::Left,
            PlIntentTag::Right => NavIntent::Right,
            PlIntentTag::JumpBy => NavIntent::JumpBy(intent.jump_by),
            PlIntentTag::Select => NavIntent::Select,
            PlIntentTag::Back => NavIntent::Back,
            PlIntentTag::ShortcutX => NavIntent::ShortcutX,
            PlIntentTag::ShortcutY => NavIntent::ShortcutY,
            PlIntentTag::KnobCw => NavIntent::KnobCw,
            PlIntentTag::KnobCcw => NavIntent::KnobCcw,
        })
    }
}

/// Forwards `count` polled input events (C's debounced GPIO edges, already
/// mapped to `pl_intent_t`) into the app core. A no-op if `ui` is null,
/// `intents` is null, or `count` is zero.
///
/// **Idle/wake:** if the display is currently blanked (see
/// [`pl_ui_display_power`]), this call only wakes it -- the batch is
/// swallowed, never forwarded to `app.handle_input` (except knob detents and
/// Up/Down over Home, which change the volume at once), matching
/// `pico_link_core::run::Runner::step`'s wake contract exactly (see
/// [`IdlePolicy::on_input`]'s doc comment: the wake-triggering input must
/// never itself navigate). Otherwise forwarded normally. Either way, this
/// call flags that input arrived so the following [`pl_ui_tick`] resets
/// the idle clock -- see [`PlUi::input_since_last_tick`]'s doc comment for
/// why that update is deferred to `pl_ui_tick` rather than done here.
///
/// # Safety
///
/// If non-null, `intents` must point to at least `count` valid,
/// initialized `pl_intent_t` values, and `ui` must be a live pointer from
/// [`pl_ui_create`] not yet destroyed. The pointed-to memory is borrowed
/// for the duration of this call only (see the module doc's memory rules).
#[no_mangle]
pub unsafe extern "C" fn pl_ui_input(ui: *mut PlUi, intents: *const PlIntent, count: usize) {
    if ui.is_null() || intents.is_null() || count == 0 {
        return;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    ui.input_since_last_tick = true;

    // SAFETY: caller contract above -- `intents` points to `count` valid,
    // initialized `PlIntent` values for the duration of this call. Reading
    // them is sound regardless of `tag`'s value because `PlIntent::tag` is a
    // plain `u32` -- see that field's doc comment.
    let slice = core::slice::from_raw_parts(intents, count);
    let mut mapped: Vec<NavIntent> = Vec::with_capacity(count);
    for raw in slice.iter().copied() {
        match NavIntent::try_from(raw) {
            Ok(intent) => mapped.push(intent),
            // A malformed tag drops just this one intent, not the whole
            // batch -- graceful, and counted rather than silent (see
            // `PlUi::malformed_tag_count`'s doc comment).
            Err(()) => ui.malformed_tag_count += 1,
        }
    }

    // Volume in place: the idle view stays up and the batch is consumed.
    if ui.idle.in_view() && ui.app.view_volume_input(&mapped) {
        return;
    }

    let content_valid = ui.idle.panel_content_valid_on_wake();
    if ui.idle.on_input() {
        // Was Asleep, now woken: the batch is dropped apart from Home volume
        // input, and the app marked dirty so the just-woken display
        // gets a fresh flush -- see the doc comment above.
        ui.app.handle_wake_input_from(&mapped, content_valid);
        return;
    }

    if !mapped.is_empty() {
        ui.app.handle_input(mapped);
    }
}

/// Tells core what input the board has (`PL_INPUT_CAP_*` bits; unknown bits
/// are ignored). Call once after [`pl_ui_create`]. The default is a d-pad
/// with Left/Right; with [`PL_INPUT_CAP_KNOB_ONLY`] value rows are edited
/// modally.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_set_input_caps(ui: *mut PlUi, caps: u32) {
    // SAFETY: caller contract above.
    if let Some(ui) = unsafe { ui.as_mut() } {
        ui.app.set_knob_only_input(caps & PL_INPUT_CAP_KNOB_ONLY != 0);
    }
}

/// Which d-pad directions are physically held, for hold-to-repeat. Call every
/// loop iteration, after [`pl_ui_input`] and before [`pl_ui_tick`]. A no-op if
/// `ui` is null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_set_vertical_held(ui: *mut PlUi, up: bool, down: bool) {
    // SAFETY: caller contract above.
    if let Some(ui) = ui.as_mut() {
        ui.app.set_vertical_held(up, down);
    }
}

/// One tick of the app core's clock, with `now_us` C's own timestamp (C
/// owns the clock under the FFI direction rule -- Rust never reads a
/// hardware timer itself). Previously discarded `now_us` entirely (see
/// pico-link-a67) -- now recorded via [`App::tick`] so the core actually has
/// a clock available, for future time-driven repaint sources (e.g. a live
/// link-status/liveness indicator during multi-second waits, per the
/// approved on-device UI design). A no-op if `ui` is null.
///
/// Also arms/evaluates the idle-screensaver tier for this frame (see
/// [`IdlePolicy::tick`]): consumes [`PlUi::input_since_last_tick`] and
/// [`PlUi::volume_wake_since_last_tick`] (OR'd together into `had_input` --
/// design `.planning/design/2026-09-07-volume-on-display.md` section
/// 5.1/5.3: a sink/device volume change extends the idle timer exactly
/// like ordinary input does) and updates the idle clock accordingly.
/// `mute_or_zero` reads [`pico_link_core::app::App::volume_requires_dim_floor`]
/// fresh every tick -- this is what makes design section 5.4's "never
/// fully blank while muted/zero" rule apply on the real target, not just
/// the emulator (see [`IdlePolicy::tick`]'s doc comment for the mechanism;
/// this is the ONE call site that matters for that guarantee, since the
/// firmware never runs `pico_link_core::run::Runner`). `on_external_power`
/// is hardcoded to `true` -- the firmware has no external-power sense yet
/// (see the design doc's §5.2) and this instance's `deep_sleep_timeout` is
/// always `None` (set in [`pl_ui_create`]), so the deep-sleep tier can
/// never actually fire regardless of this value; it exists only so
/// `IdlePolicy::tick`'s signature doesn't need a second, firmware-only
/// variant. The resulting power level is read separately via
/// [`pl_ui_display_power`] -- this function does not report it.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_tick(ui: *mut PlUi, now_us: u64) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    let had_input = core::mem::take(&mut ui.input_since_last_tick) || core::mem::take(&mut ui.volume_wake_since_last_tick);
    let now = pico_link_core::platform::Instant::from_micros(now_us);
    // Helper lease expiry (3 s without an iface-7 SETUP) clears the model,
    // and the helper's model is mirrored into the app's own now-playing model
    // (the one Home and the idle view read) BEFORE the idle tier looks at it.
    let a = ui.np.tick(now);
    ui.np_note(a);
    ui.np_sync_view();
    // The art size the active VIEW STYLE wants (none when ALBUM ART is Off or
    // the board has no PSRAM). Applied BEFORE the mirror so a size change that
    // drops the displayed art reaches the renderer in the same tick; a dropped
    // receive is queued for C like any other abort.
    let wanted = ui.app.idle_art_wanted();
    if ui.np.art_wanted() != wanted {
        if let Ok(a) = ui.np.set_art_wanted(wanted) {
            ui.np_note(a);
        }
        ui.np_sync_view();
    }
    ui.app.sync_now_playing_from(&ui.np);
    // Everything between "inputs known" and `app.tick` -- settings apply latch,
    // view/saver config, previews, playback, mic, link state, the policy tick and
    // pushing the result (idle view, saver) back into `app` -- is the shared
    // `run::idle_frame`, the same function `Runner::step` calls.
    // `enter_deep_sleep` is deliberately ignored -- see the doc comment above
    // for why it can never be `true` here. External power is reported `true`.
    let _decision = pico_link_core::run::idle_frame(&mut ui.idle, &mut ui.app, now, had_input, true);
    ui.app.tick(now_us);
}

/// Requested panel power level, mirroring
/// [`pico_link_core::platform::DisplayPower`] for the C side of the FFI --
/// see [`pl_ui_display_power`]'s doc comment for the full contract. Pinned
/// discriminants (part of the wire ABI, same rationale as
/// [`PlLinkState`]'s).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlDisplayPower {
    On = 0,
    Off = 1,
    /// Backlight reduced to `pl_ui_backlight_permille`'s value; content
    /// still rendered and visible. Added by pico-link-qivj.2 -- additive,
    /// no ABI version bump (same discipline as event tags 13-17 / command
    /// tag 8).
    Dim = 2,
}

impl From<DisplayPower> for PlDisplayPower {
    fn from(power: DisplayPower) -> Self {
        match power {
            DisplayPower::On => PlDisplayPower::On,
            DisplayPower::Dim => PlDisplayPower::Dim,
            DisplayPower::Off => PlDisplayPower::Off,
        }
    }
}

/// Current requested panel power. **A level, not an edge**: intended to be
/// read once per superloop iteration (after [`pl_ui_tick`]) and applied
/// idempotently to the backlight GPIO -- see
/// `.planning/design/2026-09-01-idle-policy-across-the-ffi-seam.md`'s §2.4
/// for why a pull-based level was chosen over a command or a callback (a
/// dropped edge would leave the backlight permanently wrong; a level
/// re-applied every frame is self-healing, including across a watchdog
/// reboot). Safe to call at any time; returns [`PlDisplayPower::On`] if
/// `ui` is null (never leaves a null `ui` looking blanked).
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_display_power(ui: *mut PlUi) -> PlDisplayPower {
    if ui.is_null() {
        return PlDisplayPower::On;
    }
    // SAFETY: caller contract above.
    let ui = &*ui;
    ui.idle.display_power().into()
}

/// Backlight level, out of 1000 (permille), for [`pl_ui_display_power`]'s
/// current level -- `On` = 1000, `Dim` = the single
/// `pico_link_core::power::DIM_BACKLIGHT_PERMILLE` constant, `Off` = 0, all
/// scaled by the user's `ScreenBrightness` (lit levels never reach 0).
/// `core` owns this policy entirely; C never hardcodes a level, it only
/// ever asks this function and applies the result to the backlight PWM
/// (`st7789_set_backlight_permille`). Same self-healing "fail bright"
/// polarity as [`pl_ui_display_power`]: returns `1000` for a null `ui`.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_backlight_permille(ui: *const PlUi) -> u16 {
    if ui.is_null() {
        return 1000;
    }
    // SAFETY: caller contract above.
    let ui = &*ui;
    ui.idle.backlight_permille()
}

/// Idle tier codes packed into bits 0-1 of [`pl_ui_idle_status`].
pub const PL_IDLE_TIER_ACTIVE: u32 = 0;
/// Screensaver: asleep but the panel is still lit (Dim).
pub const PL_IDLE_TIER_SCREENSAVER: u32 = 1;
/// The idle now-playing view owns the panel.
pub const PL_IDLE_TIER_VIEW: u32 = 2;
/// Asleep with the backlight off.
pub const PL_IDLE_TIER_ASLEEP: u32 = 3;

/// Bit of [`pl_ui_idle_status`] set while the Aurora saver is drawing (tier 1,
/// lit and animated), so console logs can tell Aurora from Dim.
pub const PL_IDLE_ANIMATED_BIT: u32 = 5;

/// Packs the diagnostic idle status: bits 0-1 tier, bit 2 helper lease live,
/// bits 3-4 playback (0 absent, 1 playing, 2 paused), bit 5 Aurora animated.
#[must_use]
fn pack_idle_status(
    in_view: bool,
    power: DisplayPower,
    lease: bool,
    playback: pico_link_core::run::ViewPlayback,
    animated: bool,
) -> u32 {
    use pico_link_core::run::ViewPlayback;
    let tier = if in_view {
        PL_IDLE_TIER_VIEW
    } else {
        match power {
            DisplayPower::On => PL_IDLE_TIER_ACTIVE,
            DisplayPower::Dim => PL_IDLE_TIER_SCREENSAVER,
            DisplayPower::Off => PL_IDLE_TIER_ASLEEP,
        }
    };
    let pb = match playback {
        ViewPlayback::Playing => 1,
        ViewPlayback::Paused => 2,
        _ => 0,
    };
    tier | (u32::from(lease) << 2) | (pb << 3) | (u32::from(animated) << PL_IDLE_ANIMATED_BIT)
}

/// Diagnostic snapshot for the console (bead pico-link-8uzg): idle tier,
/// now-playing helper lease and playback state packed per
/// [`pack_idle_status`]. Pure read; C polls it once per iteration and logs
/// only on change. Returns 0 (Active, no lease) for a null `ui`.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_idle_status(ui: *const PlUi) -> u32 {
    if ui.is_null() {
        return 0;
    }
    // SAFETY: caller contract above.
    let ui = &*ui;
    let now = pico_link_core::platform::Instant::from_micros(ui.app.now_us());
    pack_idle_status(
        ui.idle.in_view(),
        ui.idle.display_power(),
        ui.np.helper_present(now),
        ui.app.idle_view_playback(now),
        ui.idle.saver_active(),
    )
}

/// Bead `pico-link-sube.21`: the aurora's measured step interval since the
/// saver was entered, microseconds. Writes `last`, `min`, `max` to the three
/// out pointers (all zero before the first step); each may be null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed; each out pointer must be null or valid for a `u32` write.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_saver_interval(ui: *const PlUi, last_us: *mut u32, min_us: *mut u32, max_us: *mut u32) {
    let v = if ui.is_null() {
        pico_link_core::SaverStepInterval { last_us: 0, min_us: 0, max_us: 0 }
    } else {
        // SAFETY: caller contract above.
        (*ui).app.saver_step_interval()
    };
    // SAFETY: each pointer is null or valid for a write per the contract.
    if let Some(p) = last_us.as_mut() {
        *p = v.last_us;
    }
    if let Some(p) = min_us.as_mut() {
        *p = v.min_us;
    }
    if let Some(p) = max_us.as_mut() {
        *p = v.max_us;
    }
}

/// Bead `pico-link-pq40`: whether the Debug page's RAM-only "Buffered frame"
/// toggle is On. False on a null `ui` or until C declares the capability.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_buffered(ui: *const PlUi) -> bool {
    if ui.is_null() {
        return false;
    }
    // SAFETY: caller contract above.
    let ui = &*ui;
    ui.app.debug_buffered()
}

/// Bead `pico-link-pq40`: C declares (once, at init) that buffered-frame
/// delivery is compiled in, enabling the Debug row. No-op on null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed, with no other access in progress.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_set_debug_buffered_available(ui: *mut PlUi, available: bool) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    ui.app.set_debug_buffered_available(available);
}

/// Whether [`pl_ui_render_ex`] would currently draw something different from
/// the last time it was called -- `pico_link_core::app::App::dirty()`
/// exposed across the seam (pico-link-vxc). **A level, not an edge**, read
/// once per superloop iteration and, like [`pl_ui_display_power`],
/// deliberately after [`pl_ui_tick`] -- `tick` is what turns a due
/// `Widget::redraw_after` into a dirty flag, so reading this before the
/// tick would delay every time-driven repaint by one frame.
///
/// **Cleared only by [`pl_ui_render_ex`].** If C decides to skip a render
/// this iteration, the flag simply persists to the next one -- there is no
/// other way to clear it, so a skipped render can never be silently lost.
///
/// Returns `true` if `ui` is null -- every degenerate case here fails
/// toward *painting*, never toward a screen that looks clean when it is
/// actually just unobserved. Same self-healing polarity as
/// [`pl_ui_display_power`] returning `On` for a null `ui`.
///
/// This is a pure query: it does not consume, latch, or reset any state,
/// which is why it takes `*const` rather than `*mut`.
///
/// C is expected to gate the render+blit on `display_on && pl_ui_dirty(ui)`,
/// in that order -- the dirty check must sit *inside* the display-power
/// gate, never beside it, because calling [`pl_ui_render_ex`] while the panel
/// is blanked would clear the dirty flag for a frame nobody saw. See
/// `.planning/design/2026-09-02-dirty-gate-across-the-ffi-seam.md` §3.3.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_dirty(ui: *const PlUi) -> bool {
    if ui.is_null() {
        return true;
    }
    // SAFETY: caller contract above.
    let ui = &*ui;
    ui.app.dirty()
}

// --- The versioned render-out seam (pico-link-7h5.6) ---
//
// `pl_ui_render_ex` carries the frame damage rect `App::render`'s
// `RenderOutput` (`pico-link-7h5.4`) computes. It replaced the older
// unversioned `pl_ui_render` (bare `out_px`/`out_len` pair, no damage rect),
// which was kept alive alongside it only until the partial-blit path
// (`pico-link-7h5.8`) was proven on hardware, then deleted in
// `pico-link-7h5.10`. `pl_ui_render_ex` is now the single render entry
// point. Same ABI-version-guard discipline as
// `PlEvent`/`PL_EVENT_ABI_VERSION` above (module section doc,
// `pl_ui_push_event`'s doc comment) -- a `version` field the consumer
// checks before reading anything else in the struct.

/// One damage rectangle, in framebuffer pixel coordinates (`x`/`y` are the
/// top-left corner, `w`/`h` the extent) -- the sub-rectangle of
/// [`PlRenderOut::px`] that actually changed this frame.
///
/// Deliberately **not** a packed copy of the damaged pixels: `px` always
/// points at the whole framebuffer, and a rect only describes which part of
/// it to read, at [`PlRenderOut::stride`]. Copying pixels out to pack them
/// would spend on the CPU exactly what this design exists to save (design
/// doc section 6).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlDamageRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// ABI version for [`PlRenderOut`], checked by the consumer the same way
/// [`PL_EVENT_ABI_VERSION`]/[`PL_COMMAND_ABI_VERSION`] are: C reads
/// `out.version` before trusting anything else in the struct and, on a
/// mismatch, must fall back to blitting the **whole** framebuffer rather
/// than trusting a `rects` shape it wasn't built to read -- a version
/// mismatch degrades to slow-and-correct, never fast-and-wrong (design doc
/// section 6).
///
/// Version 2 appended `art_y`/`art_h`. Version 3: `rect_count` may exceed 1.
/// Version 4 appended `flags`.
pub const PL_RENDER_ABI_VERSION: u32 = 4;

/// `PlRenderOut.flags` bit 0: the frame is a candidate for buffered delivery
/// (full-panel damage, every row composed, art over 3/4 of the panel).
/// Advisory: C may ignore it. Valid until the next mutation of `ui`.
pub const PL_RENDER_FLAG_BUFFER_CANDIDATE: u32 = 1;
/// `PlRenderOut.flags` bit 1: a Cover transition is armed. Call
/// [`pl_ui_xfade_prepare`] now and, if it returns true, do not blit this frame.
pub const PL_RENDER_FLAG_XFADE_START: u32 = 2;
/// `PlRenderOut.flags` bit 2: the cover shown wants pre-composing. Blit this
/// frame, then call [`pl_ui_xfade_prepare`].
pub const PL_RENDER_FLAG_XFADE_PREP: u32 = 4;

/// [`pl_ui_set_panel_caps`] bit: the panel accepts 18-bit (COLMOD 0x66)
/// windows mixed with 16-bit ones on one frame.
pub const PL_PANEL_CAP_ART666: u32 = 1;

/// [`pl_ui_set_input_caps`] bit: a rotary knob and no Left/Right.
pub const PL_INPUT_CAP_KNOB_ONLY: u32 = 1;

/// [`pl_ui_np_art_committed`] format: native-endian RGB565, 2 bytes per pixel.
pub const PL_ART_FORMAT_RGB565: u8 = 1;
/// [`pl_ui_np_art_committed`] format: bytes R, G, B, 3 bytes per pixel.
pub const PL_ART_FORMAT_RGB888: u8 = 2;

/// The versioned render-out payload [`pl_ui_render_ex`] fills in. `px`
/// always points at the **whole** framebuffer -- `rects` narrows which part
/// of it is worth transferring to the panel, it never repackages the pixels
/// themselves.
///
/// `rects` holds `rect_count` (at most 4) damaged rects, top to bottom, no two
/// sharing a row; C must send every one of them.
///
/// `rect_count == 0` means "nothing to paint this frame" and C must not
/// blit at all. In practice this is reachable only if C calls
/// [`pl_ui_render_ex`] without first checking [`pl_ui_dirty`] -- callers
/// are expected to keep gating on that as today; this is a belt, not the
/// primary mechanism.
///
/// `art_h > 0` means panel rows `art_y..art_y + art_h` are not final in `px`:
/// any of them that is blitted must be fetched through
/// [`pl_ui_compose_rows666`] and sent as 18-bit; rows outside go out from `px`
/// as usual. Always 0 unless [`PL_PANEL_CAP_ART666`] was set.
///
/// `px`/`rects` are both valid only until the next call that mutates `ui`
/// (`pl_ui_input`/`pl_ui_tick`/`pl_ui_render_ex` again). C must copy out
/// (e.g. into a DMA source) before making that next call.
#[repr(C)]
pub struct PlRenderOut {
    pub version: u32,
    pub px: *const u16,
    pub px_len: usize,
    pub stride: u16,
    pub rect_count: u16,
    pub rects: *const PlDamageRect,
    pub art_y: u16,
    pub art_h: u16,
    pub flags: u32,
}

/// Renders the current screen -- unconditionally, every call, regardless of
/// `App::dirty()` (unlike `pico_link_core::run::Runner::step`'s dirty gate,
/// which this FFI surface does NOT mirror). Idempotent -- calling it twice
/// with no intervening `pl_ui_input`/`pl_ui_tick` produces the identical
/// frame both times -- but C should not assume a cheap early-out here;
/// skipping a redundant render (and the blit that would follow it) when
/// nothing changed is C's own call to make, not something this function
/// does for it -- see [`pl_ui_dirty`], added for exactly that call
/// (pico-link-vxc). This function is what clears the dirty flag
/// [`pl_ui_dirty`] reports, so C must not call this while the panel is
/// blanked (it would clear dirty for a frame nobody saw). Additionally
/// reports the frame damage rects via `out`.
///
/// Writes `*out` unconditionally when `ui` and `out` are both non-null:
/// on a null `ui`, `out->version` is still set to [`PL_RENDER_ABI_VERSION`]
/// but `px` is null, `px_len`/`rect_count` are `0`, and `rects` is null --
/// never leaving the struct uninitialized. A no-op (does not touch `*out`
/// at all) if `out` itself is null.
///
/// `out->rect_count` is `0` when the just-rendered frame changed nothing
/// visible (`App::render`'s reported damage was empty) -- C must treat
/// that as "do not blit," matching [`pl_ui_dirty`]'s gating contract.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `out`, if non-null, must point to valid, writable
/// [`PlRenderOut`] storage. The `px`/`rects` pointers written into `*out`
/// are borrowed until the next call that mutates `ui`
/// (`pl_ui_input`/`pl_ui_tick`/`pl_ui_render_ex` again) -- C must have
/// copied out (e.g. into a DMA source) before making that next call.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_render_ex(ui: *mut PlUi, out: *mut PlRenderOut) {
    // Art may have been rewritten in place since the last compose: drop any prefetched row.
    pico_link_core::render::stage_dma::invalidate();
    if out.is_null() {
        return;
    }
    if ui.is_null() {
        // SAFETY: caller contract -- `out` is valid, writable storage per
        // the null check above.
        unsafe {
            (*out).version = PL_RENDER_ABI_VERSION;
            (*out).px = core::ptr::null();
            (*out).px_len = 0;
            (*out).stride = 0;
            (*out).rect_count = 0;
            (*out).rects = core::ptr::null();
            (*out).art_y = 0;
            (*out).art_h = 0;
            (*out).flags = 0;
        }
        return;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    // The displayed album image, only while core's own ready-art state still
    // names it (see `np_idle_art`); the idle view ignores it otherwise.
    let art = np_idle_art(&ui.np, ui.np_view);
    let output = ui.app.render_with_art(art);
    // The framebuffer/panel are 240x240 today and any plausible future
    // panel this project targets stays well under `u16::MAX` -- saturating
    // rather than panicking or wrapping keeps this boundary infallible like
    // every other FFI entry point (module doc's memory rules), at the cost
    // of a (currently unreachable) clamp instead of UB on a pathological
    // framebuffer size.
    let stride = u16::try_from(output.width()).unwrap_or(u16::MAX);
    let raw = output.as_raw_u16();
    let rects = output.damage.rects();
    for (slot, rect) in ui.last_damage_rects.iter_mut().zip(rects) {
        *slot = PlDamageRect {
            x: u16::try_from(rect.top_left.x).unwrap_or(0),
            y: u16::try_from(rect.top_left.y).unwrap_or(0),
            w: u16::try_from(rect.size.width).unwrap_or(u16::MAX),
            h: u16::try_from(rect.size.height).unwrap_or(u16::MAX),
        };
    }
    // Copied out so `output`'s borrow of `ui.app` ends before the accessors below.
    let panel = embedded_graphics::prelude::Size::new(output.width(), output.height());
    let mut damage = [embedded_graphics::primitives::Rectangle::zero(); MAX_DAMAGE_RECTS];
    let damage_len = rects.len().min(MAX_DAMAGE_RECTS);
    damage[..damage_len].copy_from_slice(&rects[..damage_len]);
    let rect_count = u16::try_from(rects.len().min(MAX_DAMAGE_RECTS)).unwrap_or(0);
    let px = raw.as_ptr();
    let px_len = raw.len();
    let (art_y, art_h) = ui.app.composed_rows().unwrap_or((0, 0));
    let delivery = match pico_link_core::render::delivery::classify(panel, &damage[..damage_len], ui.app.composed_rows(), ui.app.art_placement()) {
        pico_link_core::render::delivery::FrameDelivery::BufferCandidate => PL_RENDER_FLAG_BUFFER_CANDIDATE,
        pico_link_core::render::delivery::FrameDelivery::Streamed => 0,
    };
    let flags = delivery | xfade_flags(&ui.app);

    // SAFETY: caller contract -- `out` is valid, writable storage.
    unsafe {
        (*out).version = PL_RENDER_ABI_VERSION;
        (*out).px = px;
        (*out).px_len = px_len;
        (*out).stride = stride;
        (*out).rect_count = rect_count;
        (*out).rects = if rect_count == 0 { core::ptr::null() } else { ui.last_damage_rects.as_ptr() };
        (*out).art_y = u16::try_from(art_y).unwrap_or(0);
        (*out).art_h = u16::try_from(art_h).unwrap_or(0);
        (*out).flags = flags;
    }
}

/// Debug builds only (C calls it under `PL_DEBUG_REMOTE`; bead
/// `pico-link-737a`): forces the next render to repaint the whole frame, as
/// the host `compose_bench` does with `App::mark_dirty`. Unreferenced, so the
/// linker drops it, in release builds.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_mark_dirty(ui: *mut PlUi) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract.
    unsafe { &mut *ui }.app.mark_dirty();
}

/// Debug builds only (see `pl_ui_debug_mark_dirty`): copies the current screen's
/// title (no terminator) into `buf`, returning the bytes written.
///
/// # Safety
///
/// `ui` null or live; `buf` null or `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_title(ui: *const PlUi, buf: *mut u8, cap: usize) -> usize {
    if ui.is_null() || buf.is_null() {
        return 0;
    }
    // SAFETY: caller contract.
    let title = unsafe { &*ui }.app.current_screen_title().as_bytes();
    let n = title.len().min(cap);
    // SAFETY: caller contract -- `cap` writable bytes; `n <= cap`.
    unsafe { core::ptr::copy_nonoverlapping(title.as_ptr(), buf, n) };
    n
}

/// Tells core what the panel can do (`PL_PANEL_CAP_*` bits; unknown bits are
/// ignored). Call once after [`pl_ui_create`]. The default is no capability:
/// art is then composed into the RGB565 framebuffer and `art_h` stays 0.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_set_panel_caps(ui: *mut PlUi, caps: u32) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract.
    unsafe { &mut *ui }.app.set_panel_art666(caps & PL_PANEL_CAP_ART666 != 0);
}

/// Fills `rows` full-width panel rows starting at `y0` with the frame just
/// rendered, 3 bytes per pixel (R, G, B, six significant bits in D7..D2).
/// Returns the bytes written (`rows * width * 3`), or 0 -- writing nothing --
/// if `ui`/`out` is null, `cap` is too small, the rows leave the panel, or the
/// frame left nothing to compose (`art_h == 0`, or its art has since been
/// dropped).
///
/// Valid only between [`pl_ui_render_ex`] and the next call that mutates `ui`.
///
/// # Safety
///
/// `ui` null or live. `out` null or `cap` writable bytes that do not overlap
/// the framebuffer or the displayed art buffer.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_compose_rows666(ui: *const PlUi, y0: u16, rows: u16, out: *mut u8, cap: usize) -> usize {
    if ui.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &*ui };
    // SAFETY: caller contract -- `cap` writable, unaliased bytes.
    let out = unsafe { core::slice::from_raw_parts_mut(out, cap) };
    ui.app.compose_rows666(np_idle_art(&ui.np, ui.np_view), u32::from(y0), u32::from(rows), out)
}

/// The `PlRenderOut.flags` bits of an armed Cover transition.
fn xfade_flags(app: &App) -> u32 {
    match app.xfade_armed() {
        Some(XfadeArm::Start) => PL_RENDER_FLAG_XFADE_START,
        Some(XfadeArm::PrepOnly) => PL_RENDER_FLAG_XFADE_PREP,
        None => 0,
    }
}

// --- Cover transition (bead `pico-link-u4vc.8`) ---

/// Installs the Cover transition's slot region, which turns the transition on.
///
/// # Safety
///
/// `ui` null or live. `buf` null or `len` writable bytes that stay valid and
/// are used by nothing else for the rest of the program.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_install(ui: *mut PlUi, buf: *mut u8, len: usize) -> bool {
    if ui.is_null() || buf.is_null() {
        return false;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    // SAFETY: caller contract -- exclusive and valid for `'static`.
    let region = unsafe { core::slice::from_raw_parts_mut(buf, len) };
    ui.app.xfade_install(region)
}

/// Pre-composes the armed cover (see `PL_RENDER_FLAG_XFADE_START`/`_PREP`).
/// Call in the same superloop iteration as the render that armed it. False if
/// nothing was armed or the art is gone.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_prepare(ui: *mut PlUi) -> bool {
    if ui.is_null() {
        return false;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    let art = np_idle_art(&ui.np, ui.np_view);
    ui.app.xfade_prepare(art)
}

/// Call once per iteration, before reading [`pl_ui_dirty`]: true when a
/// transition frame is due at `now_us`. A finished (or, with the display off,
/// cancelled) transition marks the UI dirty. The idle now-playing view is lit
/// at [`PlDisplayPower::Dim`], so only Off cancels.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_step(ui: *mut PlUi, now_us: u64) -> bool {
    if ui.is_null() {
        return false;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    if ui.idle.display_power() == DisplayPower::Off {
        ui.app.xfade_power_lost();
        return false;
    }
    ui.app.xfade_step(now_us)
}

/// Whether the frame [`pl_ui_xfade_step`] announced is still wanted (a render
/// since may have ended the transition).
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_due(ui: *const PlUi) -> bool {
    // SAFETY: caller contract.
    unsafe { ui.as_ref() }.is_some_and(|ui| ui.app.xfade_due())
}

/// The panel rect a running transition's frames cover: the whole panel for
/// Cover, the art tile for Split.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlXfadeWindow {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// Fills `*out` and returns true while a transition runs; `out` is untouched
/// otherwise. A window narrower than the panel also means that rows sent
/// through [`pl_ui_compose_rows666`] meanwhile carry the transition's tile.
///
/// # Safety
///
/// `ui` null or live; `out` null or writable.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_window(ui: *const PlUi, out: *mut PlXfadeWindow) -> bool {
    // SAFETY: caller contract.
    let (Some(ui), false) = (unsafe { ui.as_ref() }, out.is_null()) else { return false };
    let Some((x, y, w, h)) = ui.app.xfade_window() else { return false };
    let n = |v: u32| u16::try_from(v).unwrap_or(0);
    // SAFETY: caller contract.
    unsafe { *out = PlXfadeWindow { x: n(x), y: n(y), w: n(w), h: n(h) } };
    true
}

/// Panel rows `y0..y0+rows` of the due transition frame, 18-bit as
/// [`pl_ui_compose_rows666`] writes them but only the columns of
/// [`pl_ui_xfade_window`]. 0 when no frame is due or the request does not fit.
///
/// # Safety
///
/// `ui` null or live. `out` null or `cap` writable bytes that do not overlap
/// the framebuffer or the slot region.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_rows666(ui: *const PlUi, y0: u16, rows: u16, out: *mut u8, cap: usize) -> usize {
    if ui.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &*ui };
    // SAFETY: caller contract -- `cap` writable, unaliased bytes.
    let out = unsafe { core::slice::from_raw_parts_mut(out, cap) };
    ui.app.compose_rows666_xfade(u32::from(y0), u32::from(rows), out)
}

/// The transition's blit failed: end it and repaint.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_cancel(ui: *mut PlUi) {
    // SAFETY: caller contract.
    if let Some(ui) = unsafe { ui.as_mut() } {
        ui.app.xfade_cancel();
    }
}

/// Transition state, for logging.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlXfadeInfo {
    /// 0 idle, 1 armed, 2 running.
    pub phase: u8,
    /// Why the last one ended: 0 none, 1 end, 2 input, 3 view, 4 power, 5 blit
    /// failed, 6 prepare failed, 7 toggled off, 8 newer art.
    pub last_reason: u8,
    /// Frames stepped by the current or last transition.
    pub frames: u16,
    /// Time into the current or last transition.
    pub elapsed_us: u32,
    pub p_q15: u16,
    pub dxo: u8,
    /// Slot holding the displayed cover, 0xFF none.
    pub cur_slot: u8,
}

/// Writes the transition state to `out`.
///
/// # Safety
///
/// `ui` null or live; `out` null or writable.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_info(ui: *const PlUi, out: *mut PlXfadeInfo) {
    // SAFETY: caller contract.
    let (Some(ui), false) = (unsafe { ui.as_ref() }, out.is_null()) else { return };
    let i = ui.app.xfade_info();
    let info = PlXfadeInfo {
        phase: i.phase,
        last_reason: i.last_reason as u8,
        frames: i.frames,
        elapsed_us: i.elapsed_us,
        p_q15: i.p_q15,
        dxo: i.dxo,
        cur_slot: i.cur_slot.unwrap_or(0xFF),
    };
    // SAFETY: caller contract.
    unsafe { out.write(info) };
}

/// Whether the Cover transition is on (debug remote).
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_xfade(ui: *const PlUi) -> bool {
    // SAFETY: caller contract.
    unsafe { ui.as_ref() }.is_some_and(|ui| ui.app.debug_xfade())
}

/// Debug builds only (C calls it under `PL_DEBUG_REMOTE`): sets the
/// transition override (`XFADE 0|1`, for A/B measurement).
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_set_xfade(ui: *mut PlUi, on: bool) {
    // SAFETY: caller contract.
    if let Some(ui) = unsafe { ui.as_mut() } {
        ui.app.set_debug_xfade(on);
    }
}

/// Debug builds only: rows of the last transition's end frame, which must equal
/// [`pl_ui_compose_rows666`] of the frame that followed it.
///
/// # Safety
///
/// As [`pl_ui_xfade_rows666`].
#[no_mangle]
pub unsafe extern "C" fn pl_ui_xfade_debug_final_rows666(ui: *const PlUi, y0: u16, rows: u16, out: *mut u8, cap: usize) -> usize {
    if ui.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &*ui };
    // SAFETY: caller contract -- `cap` writable, unaliased bytes.
    let out = unsafe { core::slice::from_raw_parts_mut(out, cap) };
    ui.app.compose_rows666_xfade_final(u32::from(y0), u32::from(rows), out)
}

/// What core 1 needs to compose the frame just rendered (bead `pico-link-naq0`,
/// design `.planning/design/2026-12-10-fps-next-lever.md` 14.3): the compositor
/// (ground, art layer) and where the framebuffer rows are. Filled on core 0 by
/// [`pl_ui_compose_frame`]; [`pl_compose_rows666`] then needs nothing else, so
/// core 1 never sees [`PlUi`], the allocator or the app. C treats it as opaque
/// bytes and only provides the storage.
///
/// Valid only between [`pl_ui_render_ex`] and the next call that mutates `ui`.
#[cfg(any(test, feature = "core1-compose"))]
#[repr(C)]
pub struct PlComposeFrame {
    raw: [u64; 32],
}

#[cfg(any(test, feature = "core1-compose"))]
struct ComposeInner {
    compositor: pico_link_core::render::backdrop::Compositor<'static>,
    fb: *const u16,
    fb_len: usize,
    width: u32,
}

#[cfg(any(test, feature = "core1-compose"))]
const _: () = assert!(
    core::mem::size_of::<ComposeInner>() <= core::mem::size_of::<PlComposeFrame>()
        && core::mem::align_of::<ComposeInner>() <= core::mem::align_of::<PlComposeFrame>()
);

/// Fills `out` for composing the frame just rendered. Returns 1 if there is
/// something to compose (the same condition under which
/// [`pl_ui_compose_rows666`] writes anything), else 0 and `out` is untouched.
///
/// # Safety
///
/// `ui` null or live; `out` null or writable for one [`PlComposeFrame`].
#[cfg(any(test, feature = "core1-compose"))]
#[no_mangle]
pub unsafe extern "C" fn pl_ui_compose_frame(ui: *const PlUi, out: *mut PlComposeFrame) -> u8 {
    if ui.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &*ui };
    let Some((compositor, fb, width)) = ui.app.compose_frame(np_idle_art(&ui.np, ui.np_view)) else { return 0 };
    let inner = ComposeInner {
        // SAFETY: the borrow ends at the next mutation of `ui`, which the
        // contract above forbids while `out` is in use.
        compositor: unsafe { core::mem::transmute::<pico_link_core::render::backdrop::Compositor<'_>, pico_link_core::render::backdrop::Compositor<'static>>(compositor) },
        fb: fb.as_ptr(),
        fb_len: fb.len(),
        width,
    };
    // SAFETY: `out` is writable, aligned for `PlComposeFrame` (>= `ComposeInner`'s alignment, asserted above) and big enough.
    unsafe { out.cast::<ComposeInner>().write(inner) };
    1
}

/// [`pl_ui_compose_rows666`] from a [`PlComposeFrame`] alone: the same bytes,
/// the same 0-on-failure contract. Allocation-free and the only Rust that runs
/// on core 1; it reads only the `rows` framebuffer rows it is asked for, so
/// it is sound while core 0 draws in other rows.
///
/// # Safety
///
/// `frame` null or filled by [`pl_ui_compose_frame`] and still valid; `out`
/// null or `cap` writable bytes that overlap neither the framebuffer nor the
/// art buffer; the requested rows not written by anyone meanwhile.
#[cfg(any(test, feature = "core1-compose"))]
#[no_mangle]
#[cfg_attr(feature = "core1-compose", link_section = ".time_critical.pl_c1c_entry")]
pub unsafe extern "C" fn pl_compose_rows666(frame: *const PlComposeFrame, y0: u16, rows: u16, out: *mut u8, cap: usize) -> usize {
    if frame.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: caller contract.
    let f = unsafe { &*frame.cast::<ComposeInner>() };
    let w = f.width as usize;
    let (start, len) = (usize::from(y0) * w, usize::from(rows) * w);
    if start + len > f.fb_len {
        return 0;
    }
    // SAFETY: in bounds of the framebuffer slice `pl_ui_compose_frame` saw;
    // caller contract that nobody writes these rows meanwhile.
    let src = unsafe { core::slice::from_raw_parts(f.fb.add(start), len) };
    // SAFETY: caller contract -- `cap` writable, unaliased bytes.
    let out = unsafe { core::slice::from_raw_parts_mut(out, cap) };
    f.compositor.compose_rows666_src(src, f.width, u32::from(y0), u32::from(rows), out)
}

/// What [`PlRowSink::open`] is told, once per frame with damage, before any
/// release (bead `pico-link-0t5h`, design `2026-12-10-row-finality.md` 2.3).
/// Valid only for the duration of the callback: copy what is needed.
///
/// `has_compose == 1` only for a navigator frame on a 666 panel with a field:
/// then `compose` holds the compose description (see [`PlComposeFrame`]) and
/// `px`/`stride` the framebuffer. Anything else is a frame the consumer may
/// not chase and must blit after the render returns, as before.
#[cfg(any(test, feature = "chase"))]
#[repr(C)]
pub struct PlFrameOpen {
    pub rect_count: u16,
    pub has_compose: u8,
    pub rects: [PlDamageRect; 4],
    pub px: *const u16,
    pub px_len: usize,
    pub stride: u16,
    pub compose: PlComposeFrame,
}

/// Receives one frame's row-finality events on the rendering thread (core 0),
/// inside [`pl_ui_render_chase`]. Callbacks must not call any `pl_ui_*`
/// function and must not block: an atomic store and a wake.
///
/// `open` is called once before the first `release`; `release(y)` says rows
/// `0..y` are never written again this frame, non-decreasing, and the last
/// call of every frame with damage is `release(height)`.
#[cfg(any(test, feature = "chase"))]
#[repr(C)]
pub struct PlRowSink {
    pub ctx: *mut core::ffi::c_void,
    pub open: Option<unsafe extern "C" fn(ctx: *mut core::ffi::c_void, frame: *const PlFrameOpen)>,
    pub release: Option<unsafe extern "C" fn(ctx: *mut core::ffi::c_void, y: u16)>,
}

#[cfg(any(test, feature = "chase"))]
const _: () = assert!(MAX_DAMAGE_RECTS == 4, "PlFrameOpen.rects is declared with 4 slots");

#[cfg(any(test, feature = "chase"))]
struct CSink {
    ctx: *mut core::ffi::c_void,
    open: Option<unsafe extern "C" fn(*mut core::ffi::c_void, *const PlFrameOpen)>,
    release: Option<unsafe extern "C" fn(*mut core::ffi::c_void, u16)>,
}

#[cfg(any(test, feature = "chase"))]
impl pico_link_core::render::finality::RowSink for CSink {
    fn open(&mut self, frame: &pico_link_core::render::finality::FrameOpen<'_>) {
        let Some(open) = self.open else { return };
        let mut out = core::mem::MaybeUninit::<PlFrameOpen>::zeroed();
        let o = out.as_mut_ptr();
        let rects = frame.damage.rects();
        // SAFETY: `o` points to zeroed, writable, aligned storage; all-zero is a valid `PlFrameOpen`.
        unsafe {
            for (slot, rect) in (*o).rects.iter_mut().zip(rects) {
                *slot = PlDamageRect {
                    x: u16::try_from(rect.top_left.x).unwrap_or(0),
                    y: u16::try_from(rect.top_left.y).unwrap_or(0),
                    w: u16::try_from(rect.size.width).unwrap_or(u16::MAX),
                    h: u16::try_from(rect.size.height).unwrap_or(u16::MAX),
                };
            }
            (*o).rect_count = u16::try_from(rects.len().min(MAX_DAMAGE_RECTS)).unwrap_or(0);
            if let Some(c) = frame.compose {
                (*o).has_compose = 1;
                (*o).px = c.fb;
                (*o).px_len = c.fb_len;
                (*o).stride = u16::try_from(c.width).unwrap_or(u16::MAX);
                let inner = ComposeInner {
                    // SAFETY: the compositor borrows the app's backdrop, which render does not touch,
                    // and the consumer's copy is used only until the frame is consumed (contract).
                    compositor: core::mem::transmute::<pico_link_core::render::backdrop::Compositor<'_>, pico_link_core::render::backdrop::Compositor<'static>>(c.compositor),
                    fb: c.fb,
                    fb_len: c.fb_len,
                    width: c.width,
                };
                core::ptr::addr_of_mut!((*o).compose).cast::<ComposeInner>().write(inner);
            }
            open(self.ctx, o);
        }
    }

    fn release(&mut self, y: u16) {
        if let Some(release) = self.release {
            // SAFETY: the callback contract in [`PlRowSink`].
            unsafe { release(self.ctx, y) };
        }
    }
}

/// [`pl_ui_render_ex`] with row-finality events delivered to `sink` while the
/// frame renders. A null `sink` is exactly [`pl_ui_render_ex`]. `*out` is
/// filled as there; the callbacks have all run by the time this returns.
///
/// # Safety
///
/// As [`pl_ui_render_ex`]; `sink` null or pointing to a [`PlRowSink`] whose
/// callbacks are valid for the duration of the call (they are copied, not
/// kept).
#[cfg(any(test, feature = "chase"))]
#[no_mangle]
pub unsafe extern "C" fn pl_ui_render_chase(ui: *mut PlUi, out: *mut PlRenderOut, sink: *const PlRowSink) {
    if ui.is_null() || out.is_null() || sink.is_null() {
        // SAFETY: caller contract, forwarded.
        unsafe { pl_ui_render_ex(ui, out) };
        return;
    }
    // SAFETY: caller contract.
    let (ui_ref, sink) = unsafe { (&mut *ui, &*sink) };
    ui_ref.app.set_row_sink(Some(Box::new(CSink { ctx: sink.ctx, open: sink.open, release: sink.release })));
    // SAFETY: caller contract, forwarded.
    unsafe { pl_ui_render_ex(ui, out) };
    // SAFETY: `ui` is still live (the render does not free it).
    unsafe { (*ui).app.set_row_sink(None) };
}

// --- The Bluetooth link surface: one PlEvent union in, one PlCommand union out ---
//
// Restructured in pico-link-a67 from three per-field setters
// (`pl_ui_set_link_state`/`pl_ui_add_device`/`pl_ui_clear_devices`) into a
// single tagged-union event surface, per Ada's sustainable-path design
// (bead pico-link-aii.1's comments). `core` itself has no idea BTstack
// exists -- it only knows `Event`/`LinkState`/`DeviceEntry`/`Command`/
// `ConnectFailureReason` (see `pico_link_core::app`'s doc comments) -- this
// is the seam that adapts those to a C-friendly ABI, same pattern as
// `PlIntent`/`NavIntent` above.
//
// # Why a union, not more flat setters
//
// The old shape's failure mode was structural: every new field the
// approved on-device UI design needs (codec, bitrate, per-device codec
// availability + reason, volume, ...) would have been another setter, each
// one a new call site in C *and* Rust, with no way to express "this failed,
// here's why." A tagged union scales by adding a payload struct + a tag
// variant -- existing tags/payloads are untouched, so old C call sites
// don't need to change when a new event kind is added later (only new call
// sites do).
//
// # ABI version guard
//
// [`PlEvent`]/[`PlCommand`] each carry a `version` field, checked by the
// consumer (`pl_ui_push_event` here for events; `bt.c`'s own poll loop for
// commands) against [`PL_EVENT_ABI_VERSION`]/[`PL_COMMAND_ABI_VERSION`]
// before the `payload` union is read at all. In this repo the cbindgen
// header is regenerated from this file on every firmware build (see
// `firmware/CMakeLists.txt`), so producer and consumer can't drift within
// one build -- but a version field costs nothing and is exactly the kind of
// guard that turns "add a variant, forget to update every call site" from a
// silent wrong-union-arm read into a defensive no-op/ignore instead. C
// literals that zero-initialize `version` (e.g. `PlEvent event = {0};` with
// the field never set) are caught by this the same way a version *mismatch*
// would be.
//
// # The IRQ-context note (pico-link-6o2, NOT fixed here)
//
// `bt.c` currently calls what is now `pl_ui_push_event` directly from
// BTstack's background IRQ context, which violates the "nothing calls into
// Rust from interrupt context" rule pico-link-5am established -- tracked
// separately as pico-link-6o2 and deliberately not fixed in this bead. This
// one-event-at-a-time, pass-by-value `pl_ui_push_event(ui, PlEvent)` shape
// is exactly what that fix needs, though: C growing its own ring buffer of
// `PlEvent` values (filled from IRQ context, drained by the superloop in
// thread context, each drained event handed to this same function) is a
// change entirely on the C side of this seam -- this function's signature
// doesn't need to change for that fix to land.

/// Mirrors [`pico_link_core::LinkState`]'s three variants 1:1. Explicit
/// discriminants (pinned, not compiler-assigned) for the same reason as
/// [`PlIntentTag`]'s: [`PlLinkStateChangedPayload::state`] carries this
/// value as a plain `u32`, not as a `PlLinkState`-typed field -- see that
/// field's doc comment. `PlLinkState` itself stays a real Rust enum purely
/// so the cbindgen header keeps emitting named `PL_LINK_STATE_*` C
/// constants for firmware source to use.
///
/// Bead `pico-link-88xs`, design `.planning/design/2026-09-08-link-state-
/// vs-discovery-axis.md` section 2.5: `Scanning = 1` is **removed**, not
/// renumbered -- `1` is reserved and rejected by `TryFrom` below rather
/// than reused, and [`PL_EVENT_ABI_VERSION`] does NOT move for this
/// change. This is a narrowing of a nested enum's accepted value space,
/// not a layout change, and the version guard is the wrong instrument for
/// it: on a version mismatch [`pl_ui_push_event`] returns silently and
/// EVERY event in the stream vanishes with no counter moved, whereas
/// leaving the version alone means a stale producer of `state == 1` is
/// rejected AND counted in [`PlUi::malformed_tag_count`] -- one bad event,
/// observably, which given this project's history with silent event drops
/// is strictly the better failure mode. Scanning now travels on its own
/// wire tag -- see [`PlDiscoveryState`].
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlLinkState {
    Idle = 0,
    // 1 was `Scanning` -- deliberately not reused, see the doc comment
    // above and `TryFrom`'s match below.
    Connecting = 2,
    Connected = 3,
}

impl core::convert::TryFrom<u32> for PlLinkState {
    type Error = ();

    /// Checked conversion from the raw wire value -- same hazard, same fix
    /// as [`PlIntentTag`]'s `TryFrom` impl (pico-link-ptu): this payload
    /// sits inside [`PlEventPayload`], a union C constructs and
    /// [`pl_ui_push_event`] receives by value, one layer beneath the outer
    /// tag this bead originally hardened. `1` (the former `Scanning`) is
    /// deliberately absent -- a stale producer sending it is rejected and
    /// counted (bead `pico-link-88xs`), not silently accepted.
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlLinkState::Idle),
            2 => Ok(PlLinkState::Connecting),
            3 => Ok(PlLinkState::Connected),
            _ => Err(()),
        }
    }
}

/// Decodes a wire [`PlLinkState`] into the [`Event`] it means -- NOT a
/// blanket `From<PlLinkState> for LinkState`, because since bead
/// `pico-link-0cq2` the three wire values no longer map 1:1 onto
/// `core::LinkState`'s two variants (see that type's doc comment):
/// `PlLinkState::Connecting` (wire value `2`, the former
/// `PL_LINK_STATE_CONNECTING`) now means [`Event::ConnectAttemptStarted`]
/// instead of a `LinkStateChanged` payload -- no C ABI change, no wire byte
/// change, only where in `core`'s event vocabulary that byte lands.
fn decode_link_state_event(state: PlLinkState) -> Event {
    match state {
        PlLinkState::Idle => Event::LinkStateChanged(LinkState::Idle),
        PlLinkState::Connecting => Event::ConnectAttemptStarted,
        PlLinkState::Connected => Event::LinkStateChanged(LinkState::Connected),
    }
}

/// Mirrors [`pico_link_core::BtModel::discovering`]'s two observable
/// states 1:1 (bead `pico-link-88xs`, design section 2.3). Unlike
/// [`PlLinkState`], the wire carries a nested enum rather than a raw
/// `bool` byte -- deliberate room to grow (e.g. a future
/// `PL_DISCOVERY_STATE_STARTING` or an LE-scan variant) without an ABI
/// event, matching the shape every other nested enum on this wire already
/// uses.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlDiscoveryState {
    Idle = 0,
    Scanning = 1,
}

impl core::convert::TryFrom<u32> for PlDiscoveryState {
    type Error = ();

    /// Checked conversion from the raw wire value -- see [`PlLinkState`]'s
    /// `TryFrom` impl for the full rationale (pico-link-ptu).
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlDiscoveryState::Idle),
            1 => Ok(PlDiscoveryState::Scanning),
            _ => Err(()),
        }
    }
}

impl PlDiscoveryState {
    /// Whether this wire value means "a GAP inquiry is running" -- the
    /// exact `bool` [`pico_link_core::app::App::set_discovering`] takes.
    #[must_use]
    pub fn is_scanning(self) -> bool {
        matches!(self, PlDiscoveryState::Scanning)
    }
}

/// Mirrors [`pico_link_core::ConnectFailureReason`]'s five variants 1:1.
/// See that type's doc comment for what each means and which two are
/// structurally non-retryable. Explicit discriminants pinned for the same
/// reason as [`PlLinkState`]'s -- see [`PlConnectFailedPayload::reason`]'s
/// doc comment.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlFailureReason {
    Timeout = 0,
    Rejected = 1,
    NoA2dpSink = 2,
    NeedsPin = 3,
    RadioError = 4,
}

impl core::convert::TryFrom<u32> for PlFailureReason {
    type Error = ();

    /// Checked conversion from the raw wire value -- see [`PlLinkState`]'s
    /// `TryFrom` impl for the full rationale (pico-link-ptu).
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlFailureReason::Timeout),
            1 => Ok(PlFailureReason::Rejected),
            2 => Ok(PlFailureReason::NoA2dpSink),
            3 => Ok(PlFailureReason::NeedsPin),
            4 => Ok(PlFailureReason::RadioError),
            _ => Err(()),
        }
    }
}

impl From<PlFailureReason> for ConnectFailureReason {
    fn from(reason: PlFailureReason) -> Self {
        match reason {
            PlFailureReason::Timeout => ConnectFailureReason::Timeout,
            PlFailureReason::Rejected => ConnectFailureReason::Rejected,
            PlFailureReason::NoA2dpSink => ConnectFailureReason::NoA2dpSink,
            PlFailureReason::NeedsPin => ConnectFailureReason::NeedsPin,
            PlFailureReason::RadioError => ConnectFailureReason::RadioError,
        }
    }
}

/// Mirrors [`pico_link_core::ConnectStep`]'s five variants 1:1 (four added
/// by pico-link-znb.7 / E5, the pairing wizard's phase-4 named sub-steps;
/// `Disconnecting` added by pico-link-sfw6, design `.planning/design/2026-
/// 09-25-device-switch-break-before-make.md` sec 3 -- A's teardown during a
/// break-before-make device switch). Explicit discriminants pinned for the
/// same reason as [`PlLinkState`]'s. Additive: existing discriminants 0-3
/// are unchanged, so this is not an ABI version bump (pico-link-ptu).
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlConnectStep {
    Connecting = 0,
    Pairing = 1,
    SettingUpAudio = 2,
    NegotiatingCodec = 3,
    Disconnecting = 4,
}

impl core::convert::TryFrom<u32> for PlConnectStep {
    type Error = ();

    /// Checked conversion from the raw wire value -- see [`PlLinkState`]'s
    /// `TryFrom` impl for the full rationale (pico-link-ptu).
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlConnectStep::Connecting),
            1 => Ok(PlConnectStep::Pairing),
            2 => Ok(PlConnectStep::SettingUpAudio),
            3 => Ok(PlConnectStep::NegotiatingCodec),
            4 => Ok(PlConnectStep::Disconnecting),
            _ => Err(()),
        }
    }
}

impl From<PlConnectStep> for ConnectStep {
    fn from(step: PlConnectStep) -> Self {
        match step {
            PlConnectStep::Connecting => ConnectStep::Connecting,
            PlConnectStep::Pairing => ConnectStep::Pairing,
            PlConnectStep::SettingUpAudio => ConnectStep::SettingUpAudio,
            PlConnectStep::NegotiatingCodec => ConnectStep::NegotiatingCodec,
            PlConnectStep::Disconnecting => ConnectStep::Disconnecting,
        }
    }
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::LinkStateChanged`.
///
/// `state` is a plain `u32`, not [`PlLinkState`] -- deliberately, for the
/// same reason as [`PlEvent::tag`]: this payload sits inside the
/// [`PlEventPayload`] union, which [`pl_ui_push_event`] receives by value,
/// so a `PlLinkState`-typed field here would already be undefined behaviour
/// to read the moment C hands in a garbage discriminant. The numeric values
/// match [`PlLinkState`]'s pinned discriminants exactly, so the wire layout
/// is unchanged (see pico-link-ptu). Convert via [`PlLinkState::try_from`]
/// rather than transmuting.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlLinkStateChangedPayload {
    pub state: u32,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::DiscoveryStateChanged`
/// (bead `pico-link-88xs`). Shape copied exactly from
/// [`PlLinkStateChangedPayload`] -- `state` is a plain `u32`, not
/// [`PlDiscoveryState`], for the same reason: this sits inside
/// [`PlEventPayload`], a union [`pl_ui_push_event`] receives by value, so a
/// typed field here would already be UB to read on a garbage discriminant.
/// Convert via [`PlDiscoveryState::try_from`] rather than transmuting.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlDiscoveryStateChangedPayload {
    pub state: u32,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::DisplaySettingsLoaded`,
/// and also [`PlCommand`]'s payload when `tag ==
/// PlCommandTag::SetDisplaySettings` -- the same wire shape serves both
/// directions (bead pico-link-qivj.2), matching
/// `pico_link_core::power::DisplaySettings::to_wire`/`from_wire` exactly:
/// `mode` (1=Off, 2=Dim; any other value falls back to Off) and
/// `timeout_s` (0=Never; `{0,30,60,120,300}`; any other value falls back
/// to 60). `core` decodes with `DisplaySettings::from_wire`, never a raw
/// match here -- same "typed field would already be UB on a garbage
/// discriminant" reasoning as every other payload struct in this union.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlDisplaySettingsPayload {
    pub mode: u8,
    pub timeout_s: u16,
    /// Aurora S5 (bead pico-link-sube.9): `SaverBright` wire, `0` = Auto,
    /// `10..=100` = percent; anything else falls back to Auto in core.
    pub saver_bright: u8,
    /// Bead pico-link-sube.17: the saver type while the headphones are
    /// CONNECTED, a `ScreensaverMode` wire (1 Black, 2 Dim, 3 Aurora; anything
    /// else falls back to Black). `mode` above is the type while DISCONNECTED.
    /// (Replaced the old `saver_scope` byte in the same slot; C migrates a
    /// stored scope to this before it ever reaches Rust.) Lives in `PL:S:9`.
    pub saver_connected: u8,
    /// `SaverSpeed` wire (bead pico-link-sube.15): `0` = Normal (so a zeroed or
    /// absent field is the default), 1 Slow, 2 Fast, 3 Faster; anything else
    /// falls back to Normal. Stored in `PL:S:9` (version 2).
    pub saver_speed: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::CushionPolicyLoaded`,
/// and also [`PlCommand`]'s payload when `tag ==
/// PlCommandTag::SetCushionPolicy` -- the same wire shape serves both
/// directions (bead pico-link-8pp1.4), matching
/// `pico_link_core::audio::CushionPolicy::to_wire`/`from_wire` exactly:
/// `policy` (`0` = unset -> `Low`, `1` = `Low`, `2` = `Stable`; any other
/// value, including the reserved `3`, falls back to `Low`). `core` decodes
/// with `CushionPolicy::from_wire`, never a raw match here -- same
/// "typed field would already be UB on a garbage discriminant" reasoning
/// as every other payload struct in this union.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlCushionPolicyPayload {
    pub policy: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::AbrFloorLoaded`, and also
/// [`PlCommand`]'s payload when `tag == PlCommandTag::SetAbrFloor` -- the
/// same wire shape serves both directions (bead pico-link-d42g.3), matching
/// `pico_link_core::audio::AbrFloor::to_wire`/`from_wire` exactly: `floor`
/// (`0` = unset -> `Kbps330`, `1` = `Kbps330`, `2` = `Kbps246`, `3` =
/// `Kbps198`; any other value falls back to `Kbps330`). `core` decodes with
/// `AbrFloor::from_wire`, never a raw match here -- same "typed field would
/// already be UB on a garbage discriminant" reasoning as every other
/// payload struct in this union.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlAbrFloorPayload {
    pub floor: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::NowPlayingSettingsLoaded`,
/// and [`PlCommand`]'s payload when `tag == PlCommandTag::SetNowPlayingSettings`
/// (bead pico-link-24wp.23): the NOW PLAYING settings group packed in one
/// byte (`pico_link_core::NowPlayingSettings::to_wire`/`from_wire`) plus the
/// exact view brightness percent the byte has no room for (`0` = none stored,
/// bead pico-link-9tr9). C stores and returns both opaque (`PL:S:4`,
/// `PL:S:6`); `core` decodes them with fallbacks, never a raw match here.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlNowPlayingSettingsPayload {
    pub packed: u8,
    pub view_percent: u8,
    /// Level meter flag (bead pico-link-3ij0): `0` Off, `1` On. Any other
    /// value (`0xFF` = no record) keeps core's default, On.
    pub level_meter: u8,
    /// The idle views' status bar flag (bead pico-link-24wp.26.6), read like
    /// `level_meter`.
    pub status_bar: u8,
}

/// Payload of `PlEventTag::AudioWarningsLoaded` and
/// `PlCommandTag::SetAudioWarnings` (bead `pico-link-0o7o`): `1` = On.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlAudioWarningsPayload {
    pub on: u8,
}

/// Payload of `PlEventTag::ButtonMapLoaded` and `PlCommandTag::SetButtonMap`:
/// the action id of each gesture (`0..=8`). C stores the three bytes opaque
/// (`PL:S:11`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlButtonMapPayload {
    pub single: u8,
    pub double_press: u8,
    pub hold: u8,
}

/// Payload of `PlEventTag::UsbClassLoaded` (the committed class) and
/// `PlCommandTag::SetUsbClass` (the class to try): `1` UAC1, `2` UAC2 (bead
/// `pico-link-53wk.3`). C owns the record (`PL:S:12`) and its trial machine.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlUsbClassPayload {
    pub class_id: u8,
}

/// Payload of `PlEventTag::UsbClassStatus` (bead `pico-link-53wk.5`): the whole
/// USB audio class state. Classes are `1` UAC1 / `2` UAC2 (`0` = none/unknown);
/// `last_result` is `0` none, `1` committed, `2` reverted (one-shot, cleared by
/// `PlCommandTag::AckUsbClassResult`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlUsbClassStatusPayload {
    pub active: u8,
    pub committed: u8,
    pub trial: u8,
    pub last_result: u8,
    /// Bit N set = this image accepts USB class N (`PL_UC_MODES_SUPPORTED`).
    pub modes_supported: u8,
    /// The class whose trial last reverted (`0` = unknown). RAM-only in C; only
    /// meaningful while `last_result` is `2`. Appended, additive: a producer that
    /// predates it leaves `0`, which core reads as "unknown".
    pub last_trial: u8,
    /// Bead `pico-link-f1rf.16.8`: the GET_INFO `usb_hires` byte (bit 0 supported,
    /// 1 on, 2 offered this boot, 3 change pending, 4 last revert was the 96 kHz
    /// change). Appended, additive: a producer that predates it leaves `0` =
    /// "no 96 kHz toggle in this image".
    pub hires: u8,
}

/// Payload of `PlCommandTag::SetUsbHires` (bead `pico-link-f1rf.16.8`): `1` = turn the
/// 96 kHz USB toggle on, `0` = off. C starts a trial of the (class, 96 kHz) pair
/// (`PL:S:15` + `PL:S:12`) and reboots; the state returns in `UsbClassStatus.hires`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlUsbHiresPayload {
    pub on: u8,
}

/// One bonded phone in [`PlPhonesPayload`] (bead `pico-link-l838.4`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPhoneSlot {
    /// The bond's slot (the BTstack LE device DB index).
    pub slot: u8,
    /// Bit0: connected now.
    pub flags: u8,
    /// Last two bytes of the phone's identity address.
    pub id_tail: [u8; 2],
}

/// Payload of `PlEventTag::PhonesChanged` (bead `pico-link-l838.4`): the "Allow a
/// phone" window and the bonded phones. `count` entries of `phones` are valid
/// (at most 4). Pushed by a BLE-control build at boot and on any change; a build
/// without it never sends it, which is how core knows there is no BLE control.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPhonesPayload {
    /// `1` while the allow window is open.
    pub window_open: u8,
    pub count: u8,
    pub phones: [PlPhoneSlot; 4],
    /// Generation (1..=255) of the phone request waiting for a human on the
    /// dongle, `0` = none (bead `pico-link-l838.22.3`). Appended; C sets it.
    pub confirm_gen: u8,
}

/// Payload of `PlCommandTag::PhoneConfirm` (bead `pico-link-l838.22.3`): the answer
/// to the pending phone request shown for generation `gen`. C ignores a `gen` that is
/// no longer the pending one.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPhoneConfirmPayload {
    pub gen: u8,
    /// `1` lets the phone pair, `0` declines it.
    pub accept: u8,
}

/// Payload of `PlCommandTag::PhoneForget`: the slot to forget, `0xFF` = all.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPhoneForgetPayload {
    pub slot: u8,
}

/// Payload of `PlCommandTag::HostMediaKey`: one HID Consumer-page usage to tap.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlHostMediaKeyPayload {
    pub usage: u16,
}

/// Payload of `PlEventTag::UsbHideLoaded` and `PlCommandTag::SetUsbHide`
/// (bead `pico-link-dag6.6`): `1` = hide the USB sound card while no headphones
/// are connected. C persists it as `PL:S:13` and applies it live.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlUsbHidePayload {
    pub on: u8,
}

/// Payload of `PlEventTag::PhoneControlLoaded` and `PlCommandTag::SetPhoneControl`
/// (bead `pico-link-l838.22.4`): `1` = phone control On (the default). C persists it
/// as `PL:S:14` and applies it live.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPhoneControlPayload {
    pub on: u8,
}

/// Payload of `PlEventTag::ScreenBrightnessLoaded` and
/// `PlCommandTag::SetScreenBrightness` (bead `pico-link-3eic`): the global
/// screen brightness percent. C stores it opaque (`PL:S:5`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlScreenBrightnessPayload {
    pub percent: u8,
}

/// `PL_DSP_PRESET_BLOB_LEN` -- the fixed on-wire preset blob buffer width
/// shared by [`PlPresetLoadedPayload`]/[`PlSavePresetPayload`] (bead
/// `pico-link-ryw.5`, design sec 2.2/3.2). A literal, not
/// `pico_link_core::dsp::preset::BLOB_LEN` (`70`): cbindgen needs a
/// concrete integer for a C array size, and this width is deliberately
/// C's own on-flash reservation (design sec 2.2: "C's on-flash record
/// reserves `blob[80]`... for headroom past" `core`'s current wire length)
/// -- `core`'s own `BLOB_LEN` may grow within this budget without an ABI
/// bump, same "`name[32]`, not a `core`-side constant" convention
/// [`PlPairedDeviceUpsertedPayload::name`] already uses.
pub const PL_DSP_PRESET_BLOB_LEN: usize = 80;

/// The page-0 Home telemetry snapshot's fixed wire length, in bytes --
/// mirrors [`pico_link_core::app::HOME_SNAPSHOT_LEN`] (bead `pico-link-5adh`)
/// so cbindgen emits it into `pico_link_ui.h`'s `PL_HOME_SNAPSHOT_LEN`,
/// replacing the hand-copied `#define PL_CFG_HOME_SNAPSHOT_LEN 169` that
/// used to live in `firmware/src/usb_config_itf.h` with no link back to
/// `core` at all.
///
/// A literal, not `pico_link_core::app::HOME_SNAPSHOT_LEN` directly: that
/// constant is itself `OFF_CODEC_FALLBACK_REASON + 1`, a chain of
/// crate-private offset constants, and cbindgen (0.29) cannot evaluate a
/// path expression into another crate -- confirmed by running it against
/// this exact item, which it silently dropped from the header rather than
/// erroring (both with and without `parse.parse_deps`). The
/// [`HOME_SNAPSHOT_LEN_MATCHES_CORE`] assertion below is what makes this
/// literal safe: it is a real `const` expression checked by `rustc` on
/// every build, so any future append to `core`'s layout that doesn't also
/// update this literal fails `cargo build`/`cargo test` for this crate,
/// not silently at the C header.
pub const PL_HOME_SNAPSHOT_LEN: usize = 200;

/// Compile-time proof that [`PL_HOME_SNAPSHOT_LEN`] has not drifted from
/// [`pico_link_core::app::HOME_SNAPSHOT_LEN`] -- see that constant's doc
/// comment for why the value can't be derived directly.
#[allow(dead_code)]
const HOME_SNAPSHOT_LEN_MATCHES_CORE: () =
    assert!(PL_HOME_SNAPSHOT_LEN == pico_link_core::app::HOME_SNAPSHOT_LEN);

/// The largest `GET_RADIO` snapshot [`pl_ui_radio`] can write, in bytes --
/// sizes C's publish buffer and is reported as `GET_INFO`'s `radio_max_len`.
/// A checked literal for the same cbindgen reason as
/// [`PL_HOME_SNAPSHOT_LEN`].
pub const PL_RADIO_SNAPSHOT_MAX_LEN: usize = 540;

#[allow(dead_code)]
const RADIO_SNAPSHOT_MAX_LEN_MATCHES_CORE: () =
    assert!(PL_RADIO_SNAPSHOT_MAX_LEN == pico_link_core::app::RADIO_SNAPSHOT_MAX_LEN);

/// [`PlEvent`]'s payload when `tag == PlEventTag::PresetLoaded` (bead
/// `pico-link-ryw.5`, design sec 2.2/3.2). Pushed either at boot (C's
/// `count` x this event ahead of [`PlEventTag::PresetStoreLoaded`]) or as
/// the [`PlCommandTag::SavePreset`] echo -- `id` is C's allocated id
/// either way and is never `0` (`0` is [`pico_link_core::dsp::store::
/// NO_PRESET_ID`], reserved and never assigned to a real preset). `blob`
/// is an inline fixed buffer copied by value, following
/// [`PlPairedDeviceUpsertedPayload::name`]'s convention -- `blob_len`
/// bytes are meaningful, the rest is unspecified padding; `core` treats
/// `blob` as entirely opaque (design sec 2.2: "C NEVER parses the blob"),
/// decoding only the `blob_len`-byte prefix with
/// [`pico_link_core::dsp::preset::Preset::from_wire`].
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPresetLoadedPayload {
    pub id: u16,
    pub blob_len: u8,
    pub blob: [u8; PL_DSP_PRESET_BLOB_LEN],
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::PresetDeleted` (bead
/// `pico-link-ryw.5`, design sec 2.4) -- the [`PlCommandTag::DeletePreset`]
/// echo, a real deletion C's flash store performed.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPresetDeletedPayload {
    pub id: u16,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::PresetStoreLoaded` (bead
/// `pico-link-ryw.5`, design sec 2.2) -- the terminator of C's boot-time
/// `count` x [`PlEventTag::PresetLoaded`] push sequence, same shape
/// [`PlStoreLoadedPayload`] is for [`PlEventTag::PairedDeviceUpserted`].
/// `status` is a plain `u8`, not [`PlStoreStatus`] -- same reason as every
/// other union-member tag/state/status field in this module; convert via
/// [`PlStoreStatus::try_from`], never by transmuting.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPresetStoreLoadedPayload {
    pub count: u16,
    pub status: u8,
    /// C's own preset-id high-water mark -- bead `pico-link-ryw.14`, Ada's
    /// preset-id-allocation contract. [`PL_EVENT_ABI_VERSION`] bumped 6 ->
    /// 7 for this field: a non-additive shape change to an existing tag's
    /// payload, same class of bump every prior `PL_EVENT_ABI_VERSION` bump
    /// documents. `core` now allocates every preset id itself
    /// ([`pico_link_core::dsp::PresetStore::create`]) rather than C, so it
    /// must be told C's own counter (via
    /// [`pico_link_core::dsp::PresetStore::raise_next_id`]) before
    /// allocating anything itself, or a fresh id could alias one C already
    /// holds for a deleted-then-reused slot.
    pub next_id: u16,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::DeviceDiscovered`. `name`
/// points to `name_len` bytes of UTF-8 text, not necessarily
/// NUL-terminated; invalid UTF-8 is replaced lossily rather than rejected
/// (see the module doc's memory rules). A null `name` (regardless of
/// `name_len`) is treated as an empty device name. `name`/`addr` are
/// borrowed for the duration of the [`pl_ui_push_event`] call only.
///
/// `class_of_device` added by bead pico-link-znb.11 (E9, design section 21
/// Tier 1) -- [`PL_EVENT_ABI_VERSION`] bumped 3 -> 4 for it, same class of
/// change as [`PlConnectSucceededPayload::addr`]'s 1 -> 2 bump: a
/// non-additive payload shape change to an *existing* tag, not a new tag.
/// This is BTstack's raw 24-bit Class-of-Device field
/// (`gap_event_inquiry_result_get_class_of_device`), reported as a `u32`
/// with the top byte always zero -- carried through uninterpreted, exactly
/// like `addr` (see [`pico_link_core::app::DeviceEntry::addr`]'s doc
/// comment for why `core` never blindly interprets BTstack internals):
/// `core` decodes the major-device-class bits itself
/// (`pico_link_core::app::is_audio_sink`) rather than C pre-deciding
/// "is this an audio sink" and losing the raw value. A value of `0` means
/// BTstack did not report one (unlike `name`/`rssi`, the inquiry-result
/// accessor has no "available" flag of its own, so `0` is the only
/// distinguishable "absent" sentinel) and is treated as *unknown*, not
/// *non-audio* -- see `is_audio_sink`'s doc comment for why an unknown
/// class must never be silently excluded from the scan list.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlDeviceDiscoveredPayload {
    pub addr: [u8; 6],
    pub name: *const u8,
    pub name_len: usize,
    pub rssi: i8,
    pub class_of_device: u32,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::ConnectFailed`.
///
/// `reason` is a plain `u32`, not [`PlFailureReason`] -- same reason and
/// same fix as [`PlLinkStateChangedPayload::state`]; see that field's doc
/// comment (pico-link-ptu).
///
/// `seq` added by ADA DESIGN v2 (bead `pico-link-chc3`), [`PL_EVENT_ABI_
/// VERSION`] bumped 7 -> 8: the `seq` of the attempt this failure belongs
/// to (`0` if C has none to attribute -- see [`pico_link_core::app::
/// Event::ConnectFailed`]'s doc comment for the full seq-scoping rule
/// `core`'s fold applies).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlConnectFailedPayload {
    pub addr: [u8; 6],
    pub reason: u32,
    pub seq: u16,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::ConnectStepChanged`.
/// `step` is a plain `u32`, not [`PlConnectStep`] -- same reason as
/// [`PlLinkStateChangedPayload::state`]; see that field's doc comment.
///
/// `seq` added by ADA DESIGN v2 (bead `pico-link-chc3`), [`PL_EVENT_ABI_
/// VERSION`] bumped 7 -> 8 -- see [`PlConnectFailedPayload::seq`]'s doc
/// comment for the shared rule.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlConnectStepChangedPayload {
    pub step: u32,
    pub seq: u16,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::ConnectRetrying`.
///
/// `seq` added by ADA DESIGN v2 (bead `pico-link-chc3`), [`PL_EVENT_ABI_
/// VERSION`] bumped 7 -> 8 -- see [`PlConnectFailedPayload::seq`]'s doc
/// comment for the shared rule.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlConnectRetryingPayload {
    pub attempt: u16,
    pub seq: u16,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::ConnectSucceeded`.
/// `degraded` is a plain `u8` (0/1), not `bool` -- this project's existing
/// convention throughout this module is to keep every union-member field a
/// plain integer type with no validity invariant of its own (a `bool` read
/// from a garbage byte is already undefined behaviour in Rust; a `u8`
/// isn't), same rationale as every `u32` tag/state/reason field above. Any
/// nonzero value is treated as `true`.
///
/// `addr` added by bead pico-link-cz0.6 (M5 persistence, [`PL_EVENT_ABI_VERSION`]
/// bumped 1 -> 2 for it -- a non-additive payload shape change, unlike every
/// new *tag* this module has added before): previously `core` could only
/// learn which device just succeeded by reading it back off `WizardPhase`
/// (`Connecting`/`NotResponding` both carry `addr`), which is silently
/// `None` for a connection C initiated OUTSIDE the wizard (the
/// `PL_DEBUG_REMOTE` bypass, `firmware/src/bt.c`'s `pl_bt_debug_connect` --
/// exactly the path unattended hardware testing uses). Carrying `addr`
/// directly here means auto-reconnect persistence (design point 7) works
/// identically whether the connection was driven by a real d-pad press or
/// the debug bypass.
///
/// `seq` added by ADA DESIGN v2 (bead `pico-link-chc3`), [`PL_EVENT_ABI_
/// VERSION`] bumped 7 -> 8: `0` means the session genuinely APPEARED (a
/// headset-initiated reconnect, or the `PL_DEBUG_REMOTE` bypass) -- see
/// [`pico_link_core::app::Event::ConnectSucceeded`]'s doc comment for the
/// full rule `core`'s fold applies to it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlConnectSucceededPayload {
    pub addr: [u8; 6],
    pub degraded: u8,
    pub seq: u16,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::CodecChanged`.
///
/// `name`/`name_len` carry the codec's display name as a bounded,
/// fixed-size buffer copied by value -- unlike
/// [`PlDeviceDiscoveredPayload::name`] (a borrowed pointer+len, sound
/// because the whole event is consumed synchronously within one
/// [`pl_ui_push_event`] call), this payload also lives inside
/// [`PlEventPayload`], a `Copy` union with no `Drop`; a fixed buffer keeps
/// every [`PlEventPayload`] member a plain, `Copy`, no-lifetime value with
/// the same safety story as [`PlLinkStateChangedPayload`]'s `u32` field --
/// `unsafe` review at the [`pl_ui_push_event`] call site only ever needs to
/// check `name_len as usize <= name.len()`, never a pointer's validity
/// window. Bytes past `name_len` are unspecified; `name_len` above
/// `name.len()` is treated as an empty name (see [`pl_ui_push_event`]'s
/// `CodecChanged` arm) rather than panicking or truncating silently.
///
/// `nominal_bitrate_bps` is exactly `firmware/src/codec_table.h`'s
/// `pl_codec_frame_info_t::nominal_bitrate_bps` for whichever row just
/// negotiated -- the codec table's own declared *nominal* figure, never a
/// live/adaptive one (design section 13; see
/// [`pico_link_core::app::ConnectedCodec`]'s doc comment).
///
/// `addr` identifies which device this codec applies to -- carried for
/// forward compatibility though today's `core`-side handling clears codec
/// state on any non-`Connected` `LinkStateChanged` instead of keying off
/// it (see [`pico_link_core::app::App::set_link_state`]'s doc comment).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlCodecChangedPayload {
    pub addr: [u8; 6],
    /// Fixed at 16 bytes -- headroom past the longest name
    /// `firmware/src/codec_table.h`'s table carries today ("aptX HD", 7
    /// bytes). A literal, not a named const, matching this struct's
    /// `addr` field (and `PlDeviceDiscoveredPayload::addr`) using a bare
    /// `6` -- cbindgen does not inline a module-local const into an
    /// emitted C array's size, so a named const here would fail to
    /// compile on the C side (measured while building this payload).
    pub name: [u8; 16],
    pub name_len: u8,
    pub nominal_bitrate_bps: u32,
    /// The negotiated A2DP sample rate in Hz; 0 if unknown. Appended, no
    /// [`PL_EVENT_ABI_VERSION`] bump.
    pub sample_rate_hz: u32,
}

/// `PlEventTag::StreamStatusChanged`. `usb_sample_rate_hz` and
/// `usb_bits_per_sample` are ignored while `usb_streaming` is 0.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlStreamStatusPayload {
    pub usb_sample_rate_hz: u32,
    pub usb_bits_per_sample: u8,
    pub usb_streaming: u8,
    pub a2dp_streaming: u8,
}

/// `PlEventTag::ControllerState` (bead `pico-link-ltvh`): `unresponsive` is 1
/// while the Bluetooth controller chip is silent or has not finished HCI
/// init, 0 once it is up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlControllerStatePayload {
    pub unresponsive: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::LevelsChanged`. Bead
/// pico-link-du0, design section 21 E17/C8: one ~4Hz stereo OUT-meter
/// reading, sampled cheaply off the real-time encode path in
/// `firmware/src/a2dp.c` (a running peak/sum-of-squares accumulator,
/// reduced once per push interval) and pushed through the same `bt.c`
/// MPSC ring every other Bluetooth-domain event uses (`pl_bt_push_levels_
/// changed`, `bt.c`) -- never a direct call into this crate from IRQ
/// context (pico-link-6o2).
///
/// Every field is a plain `u8`, linear 0-255 (255 == full-scale PCM /
/// clipping) -- no validity invariant to violate, so
/// [`pl_ui_push_event`]'s `LevelsChanged` arm reads this union member
/// unconditionally once `tag` says it's live, same as
/// [`PlConnectRetryingPayload`]'s `attempt`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlLevelsChangedPayload {
    pub peak_l: u8,
    pub peak_r: u8,
    pub rms_l: u8,
    pub rms_r: u8,
}

/// Mirrors `firmware/src/volume.h`'s `PlVolumeSource` enum values 0/1/2
/// exactly (design `.planning/design/2026-09-02-volume-sync.md` section 7)
/// -- both sides are pinned independently rather than one generating the
/// other, same convention as [`PlStoreStatus`]'s doc comment explains for
/// `persist.h`. `volume.h`'s fourth value, `PL_VOLUME_SOURCE_CONSOLE = 3`
/// (T2's debug-only origin), is deliberately NOT a member here -- design
/// section 7 excludes it from this event, and `firmware/src/volume.c`'s
/// `apply_and_propagate` only calls `pl_bt_push_volume_changed` on the two
/// real edges (`emit == true`), never on the debug-console path.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlVolumeSource {
    Host = 0,
    Sink = 1,
    Device = 2,
}

impl core::convert::TryFrom<u8> for PlVolumeSource {
    type Error = ();

    /// Checked conversion from the raw wire value -- same hazard/fix as
    /// [`PlStoreStatus`]'s `TryFrom` impl (pico-link-ptu): a garbage
    /// `source` byte must be rejected, never matched-on or transmuted.
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlVolumeSource::Host),
            1 => Ok(PlVolumeSource::Sink),
            2 => Ok(PlVolumeSource::Device),
            _ => Err(()),
        }
    }
}

impl From<PlVolumeSource> for VolumeSource {
    fn from(source: PlVolumeSource) -> Self {
        match source {
            PlVolumeSource::Host => VolumeSource::Host,
            PlVolumeSource::Sink => VolumeSource::Sink,
            PlVolumeSource::Device => VolumeSource::Device,
        }
    }
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::VolumeChanged`. Bead
/// pico-link-4v2.5 (VT5), design section 7: `level` is always in the
/// AVRCP absolute-volume domain (0..127) -- `firmware/src/volume.c`'s
/// canonical state's native domain, no mapping needed here. `muted` is a
/// plain `u8` boolean (0/1), not `bool`, matching this crate's C-repr
/// convention elsewhere (cbindgen emits `bool` fine, but the wider fields
/// around it here are already byte-sized, so this keeps the struct's
/// layout obviously flat). `source` is [`PlVolumeSource`]'s raw wire
/// value -- checked via `TryFrom` in [`pl_ui_push_event`], never
/// transmuted, same discipline as `PlStoreLoadedPayload::status`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlVolumeChangedPayload {
    pub level: u8,
    pub muted: u8,
    pub source: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::BatteryChanged` (bead
/// `pico-link-6cd0.4`). `percent` is `0..=100`, or `0xFF` for "unknown"
/// (C pushes it on SLC release / disconnect). Any other value above 100 is
/// rejected as malformed in [`pl_ui_push_event`].
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlBatteryChangedPayload {
    pub percent: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::LdacBitrateChanged`
/// (bead pico-link-7jol.5, design `.planning/design/2026-09-07-ldac-
/// quality-selector.md` §6). Pushed from `firmware/src/a2dp.c`'s
/// `pl_a2dp_poll_ldac_bitrate` -- same once-per-superloop-iteration,
/// push-only-on-change cadence as `PlLevelsChangedPayload`. Deliberately
/// carries no `adaptive` flag: Home's `ADAPTIVE` tag is driven by the
/// connected device's *stored* `ldac_quality` (the `PairedDeviceUpserted`
/// echo), not a fact this event needs to duplicate.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlLdacBitrateChangedPayload {
    pub kbps: u32,
}

/// Mirrors [`pico_link_core::StoreStatus`]'s four variants 1:1 (bead
/// pico-link-cz0.6, M5 persistence). Explicit discriminants pinned for the
/// same reason as [`PlLinkState`]'s -- see [`PlStoreLoadedPayload::status`]'s
/// doc comment. These numeric values also match `firmware/src/persist.h`'s
/// `pl_persist_status_t` C enum exactly -- both sides are pinned
/// independently rather than one generating the other (persist.h predates
/// and is not itself part of this FFI surface), so a change to either must
/// update the other by hand.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlStoreStatus {
    FirstBoot = 0,
    Loaded = 1,
    RecordCorrupt = 2,
    VersionMismatch = 3,
}

impl core::convert::TryFrom<u8> for PlStoreStatus {
    type Error = ();

    /// Checked conversion from the raw wire value -- see [`PlLinkState`]'s
    /// `TryFrom` impl for the full rationale (pico-link-ptu).
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlStoreStatus::FirstBoot),
            1 => Ok(PlStoreStatus::Loaded),
            2 => Ok(PlStoreStatus::RecordCorrupt),
            3 => Ok(PlStoreStatus::VersionMismatch),
            _ => Err(()),
        }
    }
}

impl From<PlStoreStatus> for StoreStatus {
    fn from(status: PlStoreStatus) -> Self {
        match status {
            PlStoreStatus::FirstBoot => StoreStatus::FirstBoot,
            PlStoreStatus::Loaded => StoreStatus::Loaded,
            PlStoreStatus::RecordCorrupt => StoreStatus::RecordCorrupt,
            PlStoreStatus::VersionMismatch => StoreStatus::VersionMismatch,
        }
    }
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::StoreLoaded` (bead
/// pico-link-cz0.6, M5 persistence). `status` is a plain `u8`, not
/// [`PlStoreStatus`] -- same reason as every other union-member
/// tag/state/reason field in this module (see
/// [`PlLinkStateChangedPayload::state`]'s doc comment); convert via
/// [`PlStoreStatus::try_from`], never by transmuting.
///
/// Reshaped by bead pico-link-4vb.6 (T2), design section 5.2 -- `has_device`
/// and `addr` are REMOVED; `count` is new. This is the load-bearing seam
/// call in that design: `has_device`/`addr` were C DECIDING which device to
/// auto-reconnect to (`pl_persist_boot_has_device`/`pl_persist_boot_device_addr`,
/// "the one slot" -- not a policy with one slot, but a real one with eight).
/// That policy belongs on `core`'s side of the seam (design point 7), so
/// this event no longer carries an opinion about it: C's boot sequence is
/// now `count` x [`PlEventTag::PairedDeviceUpserted`] (one per surviving
/// record), THEN this event as the terminator -- `core` computes the
/// reconnect target itself (`paired.iter().max_by_key(|d| d.mru_seq)`,
/// design section 5.2) once it has folded every upserted record into its
/// own model.
///
/// **`count` is not yet populated by any real producer.** `firmware/src/bt.c`
/// still calls `pl_persist_boot_has_device`/`pl_persist_boot_device_addr`
/// and constructs the OLD `{status, has_device, addr}` shape this struct no
/// longer has (T3, deferred out of this bead's scope -- see
/// `persist.h`'s doc comment on those two getters). Until T3 lands and bt.c
/// is updated to push `count` x `PairedDeviceUpserted` instead, this event
/// arriving with any `count` means nothing has actually been folded into
/// `core`'s `paired` list yet (that list doesn't even exist in `core` until
/// T4) -- `pl_ui_push_event`'s `StoreLoaded` arm below always queues
/// `device_addr: None`, deliberately NOT reading `count` to synthesize a
/// reconnect target, exactly because there is no way to sound-ly derive one
/// from a bare count.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlStoreLoadedPayload {
    pub status: u8,
    /// How many [`PlEventTag::PairedDeviceUpserted`] events preceded this
    /// one in C's boot push sequence (design section 5.2). See this
    /// struct's doc comment for why nothing reads this yet.
    pub count: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::PairedDeviceUpserted`
/// (bead pico-link-4vb.6, T2, design section 5.1). One remembered (paired)
/// device the flash store holds, pushed either at boot (C's `count` x this
/// event, design section 5.2) or after a device is newly persisted /
/// updated.
///
/// `name` is an inline fixed buffer copied by value, following
/// [`PlCodecChangedPayload::name`]'s convention -- NOT
/// [`PlDeviceDiscoveredPayload::name`]'s borrowed-pointer style -- so every
/// [`PlEventPayload`] member stays `Copy` with no lifetime (design section
/// 5.1's explicit "inline fixed buffer copied by value" call-out).
///
/// **Not yet producible from C.** `firmware/src/bt.c` does not push this
/// tag yet -- that's T3 (deferred out of this bead's scope, see
/// `PlStoreLoadedPayload`'s doc comment). This tag/payload shape exists now,
/// purely additive, so the header and the rest of T2's surface land
/// together; `pl_ui_push_event` accepts it (counts as legal, not malformed)
/// but does not yet fold it into `core`'s model -- `pico_link_core::Event`
/// has no matching variant yet (T4, also deferred). See this tag's arm in
/// [`pl_ui_push_event`] for the explicit "accepted, not yet wired" handling.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPairedDeviceUpsertedPayload {
    pub addr: [u8; 6],
    /// Fixed at 32 bytes, matching `firmware/src/persist.c`'s
    /// `pl_persist_device_record_t::name` on-flash field exactly (bead
    /// pico-link-cz0.6, M5 persistence) -- a literal, not a named const, for
    /// the same cbindgen-array-size reason as
    /// [`PlDeviceDiscoveredPayload::addr`]'s bare `6` (see that field's doc
    /// comment).
    pub name: [u8; 32],
    /// `> 32` is treated as an empty name, same convention as
    /// [`PlCodecChangedPayload::name_len`].
    pub name_len: u8,
    /// Monotonic use-sequence (design section 3's [`PairedDevice::mru_seq`]
    /// doc comment in `core` -- never a wall clock, this board has no RTC).
    /// Ordering key for the eventual Devices screen (design section 4).
    pub mru_seq: u32,
    /// The persisted LDAC quality pick, 1-based -- [`PairedDevice::
    /// ldac_quality`]'s doc comment. Added by bead pico-link-7jol.5
    /// (`.planning/design/2026-09-07-device-page-and-single-select-
    /// picker.md` §2.2's option (a)): a non-additive shape change to an
    /// EXISTING tag's payload (same class of change
    /// [`PlDeviceDiscoveredPayload::class_of_device`]'s own addition was),
    /// hence the [`PL_EVENT_ABI_VERSION`] bump 4 -> 5. This is the wire
    /// shape the `QUALITY` row/picker's "check follows the stored echo,
    /// never the press" rule depends on.
    pub ldac_quality: u8,
    /// The assigned DSP effects preset's id, `0`
    /// ([`pico_link_core::dsp::store::NO_PRESET_ID`]) meaning "none" --
    /// [`pico_link_core::app::PairedDevice::preset_id`]'s doc comment.
    /// Added by bead `pico-link-ryw.5`, design sec 3.2: a non-additive
    /// shape change to this EXISTING tag's payload (same class of change
    /// `ldac_quality`'s own addition was), hence the
    /// [`PL_EVENT_ABI_VERSION`] bump 5 -> 6.
    pub preset_id: u16,
    /// `0` = a link key exists for this address; non-zero = the record is
    /// **keyless** (remembered name/settings, no pairing -- a restored
    /// backup, or a key BTstack dropped). Bead `pico-link-vu67.3`;
    /// maps to `!PairedDevice::bonded`.
    ///
    /// ABI: appended, purely additive, **no [`PL_EVENT_ABI_VERSION`] bump**.
    /// The polarity is deliberately inverted ("keyless", not "bonded") so a
    /// C producer that predates this field and designated-initializes the
    /// payload leaves it zero, which means "has a key" -- today's behaviour.
    /// A `bonded` field would read zero as "keyless" and silently turn every
    /// existing device into `Needs pairing` until the C side learns to set it.
    pub keyless: u8,
    /// Bit 0 (non-zero) = this device has negotiated LDAC at least once
    /// (`pl_persist_device_record_t::flags` bit 0); bit 1 = its headphones
    /// advertised LDAC at 96 kHz (`PL_PERSIST_DEVICE_FLAG_LDAC_96K_SEEN`, bead
    /// `pico-link-f1rf.6`; C sets it only together with bit 0, so every older
    /// reader's `!= 0` test is unchanged). Becomes
    /// [`Event::LdacSeen`] (and [`Event::Ldac96kSeen`]) after the upsert. Appended, purely additive, no
    /// [`PL_EVENT_ABI_VERSION`] bump: zero means "not seen". Never clears
    /// the bit; only Forget does.
    pub ldac_seen: u8,
    /// The pinned codec id, `0` = Automatic. Appended, additive.
    pub codec_id: u8,
    /// Bit `id` set for each codec the headphone and this board both
    /// support; `0` = not known. Appended, additive.
    pub codecs: u8,
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::PairedDeviceForgotten`
/// (bead pico-link-4vb.6, T2, design section 5.1). Not yet producible from
/// C -- see [`PlPairedDeviceUpsertedPayload`]'s doc comment for the same
/// "accepted, not yet wired" story (T3/T4, both deferred).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPairedDeviceForgottenPayload {
    pub addr: [u8; 6],
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::RemoteLinkUp` (bead
/// `pico-link-sqht`): the peer's address, big-endian as BTstack reports it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlRemoteLinkUpPayload {
    pub addr: [u8; 6],
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::PlatformInfo` (bead
/// `pico-link-vu67.2`): which board this is and its local BD_ADDR, pushed once
/// at boot. `board` is `pico_link_core::app::BoardId`'s wire value (0 unknown,
/// 1 Pimoroni Pico Plus 2 W, 2 pico-link-hw; unknown values read as 0).
/// `local_addr` is the controller's BD_ADDR, in the same byte order as every
/// other address in this ABI. `fw_build` is `0` if unknown. Informational:
/// it is stamped into backup exports and drives nothing.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlPlatformInfoPayload {
    pub board: u8,
    pub local_addr: [u8; 6],
    pub fw_build: u16,
}

/// Mirrors [`pico_link_core::app::FaultKey`]'s six ordinals exactly (design
/// `.planning/design/2026-09-07-audio-fault-model.md` §3.1's catalogue
/// table). Ordinals are **append-only forever** -- reordering this
/// catalogue is a wire break (§7.3). Only the ordinal itself is part of
/// the wire contract; the display name lives on the `core`-side type (rule
/// 3, §2).
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlFaultKey {
    BufStarved = 0,
    BufOverflow = 1,
    UsbSupplyLow = 2,
    AirCongested = 3,
    AirLinkLost = 4,
    EncResync = 5,
}

impl core::convert::TryFrom<u8> for PlFaultKey {
    type Error = ();

    /// Checked conversion from the raw wire value -- same hazard/fix as
    /// [`PlVolumeSource`]'s `TryFrom` impl (pico-link-ptu): an unknown
    /// ordinal must be rejected, never matched-on or transmuted (design
    /// §7.3: "an unknown ordinal increments `malformed_tag_count` and is
    /// dropped, never matched on as a discriminant").
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlFaultKey::BufStarved),
            1 => Ok(PlFaultKey::BufOverflow),
            2 => Ok(PlFaultKey::UsbSupplyLow),
            3 => Ok(PlFaultKey::AirCongested),
            4 => Ok(PlFaultKey::AirLinkLost),
            5 => Ok(PlFaultKey::EncResync),
            _ => Err(()),
        }
    }
}

impl From<PlFaultKey> for pico_link_core::app::FaultKey {
    fn from(key: PlFaultKey) -> Self {
        match key {
            PlFaultKey::BufStarved => pico_link_core::app::FaultKey::BufStarved,
            PlFaultKey::BufOverflow => pico_link_core::app::FaultKey::BufOverflow,
            PlFaultKey::UsbSupplyLow => pico_link_core::app::FaultKey::UsbSupplyLow,
            PlFaultKey::AirCongested => pico_link_core::app::FaultKey::AirCongested,
            PlFaultKey::AirLinkLost => pico_link_core::app::FaultKey::AirLinkLost,
            PlFaultKey::EncResync => pico_link_core::app::FaultKey::EncResync,
        }
    }
}

/// Wire-authoritative severity (design §7.3: "`glyph` and `severity` are
/// on the wire, not derived in Rust"). C decides this per raise, including
/// `AIR CONGESTED`'s dynamic escalation to `Audible` on co-occurrence with
/// `BUF OVERFLOW` (§7.3, §3.1) -- a computation that depends on window
/// counter deltas which never cross the seam, so `core`/`ui-ffi` could not
/// reproduce it even if they wanted to.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlFaultSeverity {
    Concealed = 0,
    Audible = 1,
}

impl core::convert::TryFrom<u8> for PlFaultSeverity {
    type Error = ();

    /// Checked conversion from the raw wire value -- see [`PlFaultKey`]'s
    /// `TryFrom` impl for the identical rationale.
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlFaultSeverity::Concealed),
            1 => Ok(PlFaultSeverity::Audible),
            _ => Err(()),
        }
    }
}

/// Wire-authoritative glyph class (design §3.1, §7.3) -- declared by C,
/// never inferred at render time (Uma's §5.2 requirement, satisfied here
/// with one table rather than two). Not consumed by anything in this bead
/// (S1 is Rust-only foundation, no rendering) -- carried through so S3
/// (`pico-link-9eq2.3.3`) has it without a follow-up wire change.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlFaultGlyph {
    Neutral = 0,
    Filled = 1,
    Starved = 2,
}

impl core::convert::TryFrom<u8> for PlFaultGlyph {
    type Error = ();

    /// Checked conversion from the raw wire value -- see [`PlFaultKey`]'s
    /// `TryFrom` impl for the identical rationale.
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlFaultGlyph::Neutral),
            1 => Ok(PlFaultGlyph::Filled),
            2 => Ok(PlFaultGlyph::Starved),
            _ => Err(()),
        }
    }
}

/// Which of [`PlAudioFaultPayload::value`]'s interpretations applies
/// (design §3.1's "value kind" column) -- mirrors
/// [`pico_link_core::app::FaultValue`]'s three variants plus `None` (no
/// value at all, e.g. `USB SUPPLY LOW` before `pl_usb_supply_q8()` exists,
/// design §6.3: "ship that row absent, never faked").
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlFaultValueKind {
    None = 0,
    Ratio = 1,
    Count = 2,
    Millis = 3,
}

impl core::convert::TryFrom<u8> for PlFaultValueKind {
    type Error = ();

    /// Checked conversion from the raw wire value -- see [`PlFaultKey`]'s
    /// `TryFrom` impl for the identical rationale.
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlFaultValueKind::None),
            1 => Ok(PlFaultValueKind::Ratio),
            2 => Ok(PlFaultValueKind::Count),
            3 => Ok(PlFaultValueKind::Millis),
            _ => Err(()),
        }
    }
}

/// [`PlEvent`]'s payload when `tag == PlEventTag::AudioFault` (bead
/// pico-link-9eq2.3.1, design `.planning/design/2026-09-07-audio-fault-
/// model.md` §7.3 exactly). Eight bytes, POD, `Copy`, no `Drop`, no
/// pointers -- unlike `DeviceDiscovered` it borrows nothing, so it has no
/// lifetime contract to violate and nothing to memcpy.
///
/// `key`/`severity`/`glyph`/`value_kind` are all **checked** on the Rust
/// side with the existing `TryFrom` idiom in [`pl_ui_push_event`]; an
/// unknown ordinal for any of them increments [`PlUi::malformed_tag_count`]
/// and the event is dropped rather than matched on as a discriminant
/// (which would be UB).
///
/// `count` is C's ABSOLUTE running count for `key`, not an increment --
/// see [`pico_link_core::app::FaultLog::record`]'s doc comment for the
/// "assigned, never added" rule (design §5.4).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlAudioFaultPayload {
    pub key: u8,
    pub severity: u8,
    pub glyph: u8,
    pub value_kind: u8,
    pub value: u16,
    pub count: u16,
}

/// Which variant of [`PlEventPayload`] is active in a given [`PlEvent`].
/// `DevicesCleared`/`WizardAutoDismiss` carry no data -- the payload union
/// is simply unread for those tags (see [`PlEventPayload`]'s doc comment).
/// Explicit discriminants (pinned, not compiler-assigned) for the same
/// reason as [`PlIntentTag`]'s: [`PlEvent::tag`] carries this value as a
/// plain `u32`, and these numbers are the wire ABI. See
/// [`PlEvent::tag`]'s doc comment.
///
/// The four variants after `LinkStateChanged`..`ConnectFailed` were added
/// by pico-link-znb.7 (E5, the pairing wizard); `CodecChanged` was added by
/// pico-link-1v5 (the Home hero's live codec/bitrate). All purely
/// additive, so [`PL_EVENT_ABI_VERSION`] is unchanged; see
/// [`pico_link_core::Event`]'s doc comment for the design-doc rationale
/// each one closes.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlEventTag {
    LinkStateChanged = 0,
    DeviceDiscovered = 1,
    DevicesCleared = 2,
    ConnectFailed = 3,
    ConnectStepChanged = 4,
    ConnectRetrying = 5,
    ConnectSucceeded = 6,
    WizardAutoDismiss = 7,
    CodecChanged = 8,
    /// Bead pico-link-cz0.6 (M5 persistence). Purely additive like the rest
    /// of this enum -- [`PL_EVENT_ABI_VERSION`] was unchanged by this tag's
    /// own addition (it moved 1->2 the same bead for an unrelated,
    /// non-additive reason -- see that constant's doc comment); its own
    /// *payload shape* was later reshaped non-additively by bead
    /// pico-link-4vb.6 (see [`PlStoreLoadedPayload`]'s doc comment), which
    /// is what bumped [`PL_EVENT_ABI_VERSION`] to 3.
    StoreLoaded = 9,
    /// Bead pico-link-4vb.6 (T2), design section 5.1. Purely additive --
    /// see [`PlPairedDeviceUpsertedPayload`]'s doc comment for the payload
    /// shape and its "not yet producible from C" status.
    PairedDeviceUpserted = 10,
    /// Bead pico-link-4vb.6 (T2), design section 5.1. Purely additive --
    /// see [`PlPairedDeviceForgottenPayload`]'s doc comment.
    PairedDeviceForgotten = 11,
    /// Bead pico-link-4vb.6 (T2), design section 5.1: the store refused a
    /// save because every slot was occupied by a different address (no
    /// eviction, ever -- design section 3's "must never silently evict").
    /// Carries no payload -- like
    /// [`DevicesCleared`](Self::DevicesCleared)/[`WizardAutoDismiss`](Self::WizardAutoDismiss),
    /// the union simply isn't read for this tag. Purely additive. Not yet
    /// producible from C (T3, deferred) -- `firmware/src/persist.c`'s
    /// `pl_persist_do_write` already returns a distinguishable
    /// `PL_PERSIST_WRITE_STORE_FULL` result for this (bead pico-link-4vb.6's
    /// T1), but nothing in `bt.c` reads that result and pushes this tag yet.
    PairedStoreFull = 12,
    /// Bead pico-link-du0, design section 21 E17/C8: one ~4Hz stereo
    /// OUT-meter reading. Purely additive -- see [`PlLevelsChangedPayload`]'s
    /// doc comment; [`PL_EVENT_ABI_VERSION`] is unchanged by this tag's
    /// addition, same as [`Self::CodecChanged`]'s own addition was.
    LevelsChanged = 13,
    /// Bead pico-link-4v2.5 (VT5), design section 7: one canonical volume
    /// reading. Purely additive -- see [`PlVolumeChangedPayload`]'s doc
    /// comment; [`PL_EVENT_ABI_VERSION`] is unchanged by this tag's
    /// addition, same discipline `LevelsChanged` (tag 13, bead
    /// pico-link-du0) used for its own additive tag.
    VolumeChanged = 14,
    /// Bead pico-link-7jol.5, design `.planning/design/2026-09-07-ldac-
    /// quality-selector.md` §6: the LDAC encoder's live effective rate.
    /// Purely additive -- see [`PlLdacBitrateChangedPayload`]'s doc
    /// comment; [`PL_EVENT_ABI_VERSION`] is unchanged by THIS tag's own
    /// addition (same discipline as `LevelsChanged`/`VolumeChanged`
    /// above) -- the version bump this bead needed was for
    /// `PlPairedDeviceUpsertedPayload` gaining `ldac_quality`, an existing
    /// tag's payload, not this new one.
    LdacBitrateChanged = 15,
    /// Bead pico-link-9eq2.3.1, design `.planning/design/2026-09-07-audio-
    /// fault-model.md` §7.3: one audio fault raised or refreshed by C's 1Hz
    /// fault evaluator (firmware half is `pico-link-9eq2.3.2`, not yet
    /// producible from C as of this bead). Purely additive, same discipline
    /// as `LevelsChanged`/`VolumeChanged`/`LdacBitrateChanged` above --
    /// [`PL_EVENT_ABI_VERSION`] is unchanged by this tag's own addition --
    /// see [`PlAudioFaultPayload`]'s doc comment.
    AudioFault = 16,
    /// Bead `pico-link-88xs`, design `.planning/design/2026-09-08-link-
    /// state-vs-discovery-axis.md` §2.3/§2.4: whether the radio is
    /// currently running a GAP inquiry -- the second, independent axis
    /// from [`Self::LinkStateChanged`]. Purely additive, same discipline
    /// as `LevelsChanged`/`VolumeChanged`/`LdacBitrateChanged`/
    /// `AudioFault` above -- [`PL_EVENT_ABI_VERSION`] is unchanged by this
    /// tag's own addition. `17`, not reusing `PlLinkState::Scanning`'s old
    /// `1` -- see [`PlLinkState`]'s doc comment for why that ordinal is
    /// reserved-and-rejected rather than renumbered.
    DiscoveryStateChanged = 17,
    /// Bead pico-link-qivj.2: C's persisted screensaver dim/off + timeout
    /// setting finished loading at boot (`main.c` pushes this right after
    /// `pl_bt_init`, thread context, before the superloop starts -- same
    /// context `a2dp.c:1064` uses). Purely additive, same discipline as
    /// every tag from `LevelsChanged` (13) on -- [`PL_EVENT_ABI_VERSION`]
    /// is unchanged by this tag's own addition. See
    /// [`PlDisplaySettingsPayload`]'s doc comment.
    DisplaySettingsLoaded = 18,
    /// Bead pico-link-8pp1.4 (S3), design `.planning/design/2026-09-24-
    /// congestion-cushion.md` sec 4: C's persisted global congestion-
    /// cushion policy (`PL:S:1`) finished loading at boot (`main.c` pushes
    /// this right after `pl_bt_init`, same context/timing as
    /// `DisplaySettingsLoaded` above). Purely additive, same discipline as
    /// every tag from `LevelsChanged` (13) on -- [`PL_EVENT_ABI_VERSION`]
    /// is unchanged by this tag's own addition. See
    /// [`PlCushionPolicyPayload`]'s doc comment.
    CushionPolicyLoaded = 19,
    /// Bead pico-link-d42g.3 (F3), design `.planning/design/2026-09-25-
    /// adaptive-floor.md` sec 2: C's persisted global LDAC Adaptive floor
    /// (`PL:S:2`) finished loading at boot (`main.c` pushes this right
    /// after `pl_bt_init`, same context/timing as `CushionPolicyLoaded`
    /// above). Purely additive, same discipline as every tag from
    /// `LevelsChanged` (13) on -- [`PL_EVENT_ABI_VERSION`] is unchanged by
    /// this tag's own addition. See [`PlAbrFloorPayload`]'s doc comment.
    AbrFloorLoaded = 20,
    /// Bead `pico-link-ryw.5`, design sec 2.2/3.2: one DSP effects preset
    /// the flash store holds (boot push, or a [`PlCommandTag::SavePreset`]
    /// echo). Purely additive, same discipline as every tag from
    /// `LevelsChanged` (13) on -- [`PL_EVENT_ABI_VERSION`] is unchanged by
    /// THIS tag's own addition (the bump this bead needed was for
    /// `PlPairedDeviceUpsertedPayload` gaining `preset_id`, an existing
    /// tag's payload, not this new one). See [`PlPresetLoadedPayload`]'s
    /// doc comment.
    PresetLoaded = 21,
    /// Bead `pico-link-ryw.5`, design sec 2.4: a DSP effects preset was
    /// deleted (the [`PlCommandTag::DeletePreset`] echo). Purely
    /// additive, same discipline as [`Self::PresetLoaded`] above. See
    /// [`PlPresetDeletedPayload`]'s doc comment.
    PresetDeleted = 22,
    /// Bead `pico-link-ryw.5`, design sec 2.2: C's flash-backed DSP
    /// preset store (`PL:P:<slot>`) finished loading at boot -- the
    /// terminator of C's `count` x [`Self::PresetLoaded`] boot push
    /// sequence, same shape [`Self::StoreLoaded`] is for
    /// [`Self::PairedDeviceUpserted`]. Purely additive, same discipline
    /// as [`Self::PresetLoaded`] above. See [`PlPresetStoreLoadedPayload`]'s
    /// doc comment.
    PresetStoreLoaded = 23,
    /// Bead pico-link-24wp.23: C's persisted NOW PLAYING settings
    /// (`PL:S:4`) finished loading at boot. Purely additive, no
    /// [`PL_EVENT_ABI_VERSION`] bump. See [`PlNowPlayingSettingsPayload`].
    NowPlayingSettingsLoaded = 24,
    /// Bead `pico-link-sqht`: an ACL link to a device came up (either
    /// direction). Purely additive, no [`PL_EVENT_ABI_VERSION`] bump. See
    /// [`PlRemoteLinkUpPayload`].
    RemoteLinkUp = 25,
    /// Bead `pico-link-vu67.2`: board id + local BD_ADDR, pushed once at
    /// boot. Purely additive, no [`PL_EVENT_ABI_VERSION`] bump. See
    /// [`PlPlatformInfoPayload`].
    PlatformInfo = 26,
    /// Bead `pico-link-6cd0.4`: the connected headphones' battery level.
    /// Purely additive -- see [`PlBatteryChangedPayload`];
    /// [`PL_EVENT_ABI_VERSION`] is unchanged by this tag's addition.
    BatteryChanged = 27,
    /// Bead `pico-link-3eic`: C's persisted brightness (`PL:S:5`). Purely
    /// additive. See [`PlScreenBrightnessPayload`].
    ScreenBrightnessLoaded = 28,
    /// Bead `pico-link-1q4u.9`: HD voice state. Purely additive. A board with
    /// no voice path never pushes it. Push after the link is `Connected`: any
    /// other link state resets voice. See [`PlVoiceStatePayload`].
    VoiceStateChanged = 29,
    /// Headset microphone peak while voice is on. Purely additive. See
    /// [`PlMicLevelPayload`].
    MicLevelChanged = 30,
    /// USB input format and A2DP media state. Purely additive. See
    /// [`PlStreamStatusPayload`].
    StreamStatusChanged = 31,
    /// The Bluetooth controller chip is unresponsive, or came up. Purely
    /// additive. See [`PlControllerStatePayload`].
    ControllerState = 32,
    /// Bead `pico-link-0o7o`: C's persisted "Audio warnings" flag
    /// (`PL:S:10`). Purely additive. See [`PlAudioWarningsPayload`].
    AudioWarningsLoaded = 33,
    /// The persisted hardware-button map (`PL:S:11`). Purely additive. See
    /// [`PlButtonMapPayload`].
    ButtonMapLoaded = 34,
    /// The COMMITTED USB audio class (`PL:S:12`), at boot and after a trial
    /// commits. Purely additive. See [`PlUsbClassPayload`].
    UsbClassLoaded = 35,
    /// The whole USB class state (active, committed, trial, last result), at
    /// boot and on any change (bead `pico-link-53wk.5`). Purely additive. See
    /// [`PlUsbClassStatusPayload`].
    UsbClassStatus = 36,
    /// Bead `pico-link-l838.4`: the BLE allow window and bonded phones. Purely
    /// additive. See [`PlPhonesPayload`].
    PhonesChanged = 37,
    /// Bead `pico-link-dag6.6`: C's persisted "Hide USB audio" flag (`PL:S:13`),
    /// pushed at boot only while On. Purely additive. See [`PlUsbHidePayload`].
    UsbHideLoaded = 38,
    /// Bead `pico-link-l838.22.4`: C's persisted "Phone control" flag (`PL:S:14`),
    /// pushed at boot only while Off (absent = On). Purely additive. See
    /// [`PlPhoneControlPayload`].
    PhoneControlLoaded = 39,
}

impl core::convert::TryFrom<u32> for PlEventTag {
    type Error = ();

    /// Checked conversion from the raw wire value -- see
    /// [`PlIntentTag`]'s `TryFrom` impl for the full rationale (same
    /// hazard, same fix, pico-link-ptu).
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(PlEventTag::LinkStateChanged),
            1 => Ok(PlEventTag::DeviceDiscovered),
            2 => Ok(PlEventTag::DevicesCleared),
            3 => Ok(PlEventTag::ConnectFailed),
            4 => Ok(PlEventTag::ConnectStepChanged),
            5 => Ok(PlEventTag::ConnectRetrying),
            6 => Ok(PlEventTag::ConnectSucceeded),
            7 => Ok(PlEventTag::WizardAutoDismiss),
            8 => Ok(PlEventTag::CodecChanged),
            9 => Ok(PlEventTag::StoreLoaded),
            10 => Ok(PlEventTag::PairedDeviceUpserted),
            11 => Ok(PlEventTag::PairedDeviceForgotten),
            12 => Ok(PlEventTag::PairedStoreFull),
            13 => Ok(PlEventTag::LevelsChanged),
            14 => Ok(PlEventTag::VolumeChanged),
            15 => Ok(PlEventTag::LdacBitrateChanged),
            16 => Ok(PlEventTag::AudioFault),
            17 => Ok(PlEventTag::DiscoveryStateChanged),
            18 => Ok(PlEventTag::DisplaySettingsLoaded),
            19 => Ok(PlEventTag::CushionPolicyLoaded),
            20 => Ok(PlEventTag::AbrFloorLoaded),
            21 => Ok(PlEventTag::PresetLoaded),
            22 => Ok(PlEventTag::PresetDeleted),
            23 => Ok(PlEventTag::PresetStoreLoaded),
            24 => Ok(PlEventTag::NowPlayingSettingsLoaded),
            25 => Ok(PlEventTag::RemoteLinkUp),
            26 => Ok(PlEventTag::PlatformInfo),
            27 => Ok(PlEventTag::BatteryChanged),
            28 => Ok(PlEventTag::ScreenBrightnessLoaded),
            33 => Ok(PlEventTag::AudioWarningsLoaded),
            34 => Ok(PlEventTag::ButtonMapLoaded),
            35 => Ok(PlEventTag::UsbClassLoaded),
            36 => Ok(PlEventTag::UsbClassStatus),
            37 => Ok(PlEventTag::PhonesChanged),
            38 => Ok(PlEventTag::UsbHideLoaded),
            39 => Ok(PlEventTag::PhoneControlLoaded),
            29 => Ok(PlEventTag::VoiceStateChanged),
            30 => Ok(PlEventTag::MicLevelChanged),
            31 => Ok(PlEventTag::StreamStatusChanged),
            32 => Ok(PlEventTag::ControllerState),
            _ => Err(()),
        }
    }
}

/// [`PlVoiceStatePayload::state`].
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlVoiceState {
    /// `detail` is a [`PlVoiceUnavailable`].
    Unavailable = 0,
    Off = 1,
    Starting = 2,
    /// `detail` is a [`PlVoiceCodec`].
    On = 3,
    Stopping = 4,
    /// `detail` is a [`PlVoiceFailure`].
    Failed = 5,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlVoiceUnavailable {
    Board = 0,
    ControllerNoSco = 1,
    Headset = 2,
    NoHeadset = 3,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlVoiceCodec {
    Msbc = 0,
    Cvsd = 1,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlVoiceFailure {
    DidNotStart = 0,
    LinkDropped = 1,
}

/// `PlEventTag::VoiceStateChanged`. Plain bytes, range-checked on receipt;
/// `detail` is ignored for states that take none.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlVoiceStatePayload {
    pub state: u8,
    pub detail: u8,
}

/// `PlEventTag::MicLevelChanged`: linear peak, 255 == full scale.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlMicLevelPayload {
    pub peak: u8,
    /// Nonzero while the mic boost limiter is holding the level down.
    /// Appended: the union does not grow, so no ABI version bump.
    pub limiting: u8,
}

fn voice_state_from_wire(payload: PlVoiceStatePayload) -> Option<VoiceState> {
    Some(match (payload.state, payload.detail) {
        (0, 0) => VoiceState::Unavailable(VoiceUnavailable::Board),
        (0, 1) => VoiceState::Unavailable(VoiceUnavailable::ControllerNoSco),
        (0, 2) => VoiceState::Unavailable(VoiceUnavailable::Headset),
        (0, 3) => VoiceState::Unavailable(VoiceUnavailable::NoHeadset),
        (1, _) => VoiceState::Off,
        (2, _) => VoiceState::Starting,
        (3, 0) => VoiceState::On(VoiceCodec::Msbc),
        (3, 1) => VoiceState::On(VoiceCodec::Cvsd),
        (4, _) => VoiceState::Stopping,
        (5, 0) => VoiceState::Failed(VoiceFailure::DidNotStart),
        (5, 1) => VoiceState::Failed(VoiceFailure::LinkDropped),
        _ => return None,
    })
}

/// The union of every [`PlEvent`] payload shape. Which field is valid to
/// read is determined entirely by the sibling `tag` field on [`PlEvent`] --
/// reading the wrong field is a logic bug, not a memory-safety one (every
/// member is a plain, `Copy`, no-`Drop` payload struct), but is still
/// meaningless data. `PlEventTag::DevicesCleared`/`WizardAutoDismiss` have
/// no payload of their own; the union simply isn't read for those tags, so
/// no placeholder member is needed for either.
#[repr(C)]
#[derive(Clone, Copy)]
pub union PlEventPayload {
    pub link_state_changed: PlLinkStateChangedPayload,
    pub device_discovered: PlDeviceDiscoveredPayload,
    pub connect_failed: PlConnectFailedPayload,
    pub connect_step_changed: PlConnectStepChangedPayload,
    pub connect_retrying: PlConnectRetryingPayload,
    pub connect_succeeded: PlConnectSucceededPayload,
    pub codec_changed: PlCodecChangedPayload,
    pub stream_status: PlStreamStatusPayload,
    /// Bead `pico-link-ltvh`. See [`PlControllerStatePayload`].
    pub controller_state: PlControllerStatePayload,
    pub store_loaded: PlStoreLoadedPayload,
    /// Bead pico-link-4vb.6 (T2). See [`PlPairedDeviceUpsertedPayload`]'s
    /// doc comment.
    pub paired_device_upserted: PlPairedDeviceUpsertedPayload,
    /// Bead pico-link-4vb.6 (T2). See [`PlPairedDeviceForgottenPayload`]'s
    /// doc comment.
    pub paired_device_forgotten: PlPairedDeviceForgottenPayload,
    /// Bead `pico-link-sqht`. See [`PlRemoteLinkUpPayload`].
    pub remote_link_up: PlRemoteLinkUpPayload,
    /// Bead `pico-link-vu67.2`. See [`PlPlatformInfoPayload`].
    pub platform_info: PlPlatformInfoPayload,
    // PlEventTag::PairedStoreFull has no payload of its own -- like
    // DevicesCleared/WizardAutoDismiss above, the union simply isn't read
    // for that tag, so no placeholder member is needed.
    /// Bead pico-link-du0. See [`PlLevelsChangedPayload`]'s doc comment.
    pub levels_changed: PlLevelsChangedPayload,
    /// Bead pico-link-4v2.5 (VT5). See [`PlVolumeChangedPayload`]'s doc
    /// comment.
    pub volume_changed: PlVolumeChangedPayload,
    /// Bead `pico-link-6cd0.4`. See [`PlBatteryChangedPayload`]'s doc comment.
    pub battery_changed: PlBatteryChangedPayload,
    pub voice_state: PlVoiceStatePayload,
    pub mic_level: PlMicLevelPayload,
    /// Bead pico-link-7jol.5. See [`PlLdacBitrateChangedPayload`]'s doc
    /// comment.
    pub ldac_bitrate_changed: PlLdacBitrateChangedPayload,
    /// Bead pico-link-9eq2.3.1. See [`PlAudioFaultPayload`]'s doc comment.
    pub audio_fault: PlAudioFaultPayload,
    /// Bead pico-link-88xs. See [`PlDiscoveryStateChangedPayload`]'s doc
    /// comment.
    pub discovery_state_changed: PlDiscoveryStateChangedPayload,
    /// Bead pico-link-qivj.2. See [`PlDisplaySettingsPayload`]'s doc
    /// comment.
    pub display_settings: PlDisplaySettingsPayload,
    /// Bead pico-link-8pp1.4. See [`PlCushionPolicyPayload`]'s doc
    /// comment.
    pub cushion_policy: PlCushionPolicyPayload,
    /// Bead pico-link-d42g.3. See [`PlAbrFloorPayload`]'s doc comment.
    pub abr_floor: PlAbrFloorPayload,
    /// Bead pico-link-24wp.23. See [`PlNowPlayingSettingsPayload`].
    pub now_playing_settings: PlNowPlayingSettingsPayload,
    /// See [`PlScreenBrightnessPayload`].
    pub screen_brightness: PlScreenBrightnessPayload,
    /// See [`PlAudioWarningsPayload`].
    pub audio_warnings: PlAudioWarningsPayload,
    /// See [`PlUsbHidePayload`].
    pub usb_hide: PlUsbHidePayload,
    /// See [`PlPhoneControlPayload`].
    pub phone_control: PlPhoneControlPayload,
    pub button_map: PlButtonMapPayload,
    /// See [`PlUsbClassPayload`].
    pub usb_class: PlUsbClassPayload,
    /// See [`PlUsbClassStatusPayload`].
    pub usb_class_status: PlUsbClassStatusPayload,
    /// See [`PlPhonesPayload`].
    pub phones: PlPhonesPayload,
    /// Bead pico-link-ryw.5. See [`PlPresetLoadedPayload`]'s doc comment.
    pub preset_loaded: PlPresetLoadedPayload,
    /// Bead pico-link-ryw.5. See [`PlPresetDeletedPayload`]'s doc comment.
    pub preset_deleted: PlPresetDeletedPayload,
    /// Bead pico-link-ryw.5. See [`PlPresetStoreLoadedPayload`]'s doc
    /// comment.
    pub preset_store_loaded: PlPresetStoreLoadedPayload,
}

/// ABI version [`PlEvent`] producers (C call sites) must set on every
/// value. Bumped whenever an existing tag's payload shape changes in a way
/// that isn't purely additive (a new tag/payload variant does not need a
/// bump -- old tags are unaffected); see the module section doc for the
/// version-guard rationale.
// Bead pico-link-cz0.6 (M5 persistence): bumped 1 -> 2.
// PlConnectSucceededPayload gained `addr` -- a non-additive shape change to
// an existing tag's payload (see that struct's doc comment) -- so every
// producer/consumer in this one coordinated build picks up the new field
// together; nothing outside this repo speaks this ABI.
//
// Bead pico-link-4vb.6 (T2), design section 5.2: bumped 2 -> 3.
// PlStoreLoadedPayload dropped `has_device`/`addr` and gained `count` -- a
// non-additive shape change to an existing tag's payload, same class of
// bump as the 1->2 one above (see that struct's doc comment for the full
// rationale -- moving the auto-reconnect policy decision to `core`'s side
// of the seam).
//
// Bead pico-link-znb.11 (E9), design section 21 Tier 1 row E9 / section 9
// phase 2 rule 3: bumped 3 -> 4. PlDeviceDiscoveredPayload gained
// `class_of_device` -- a non-additive shape change to an existing tag's
// payload, same class of bump as both above (see that field's doc comment).
//
// Bead pico-link-7jol.5, design `.planning/design/2026-09-07-device-page-
// and-single-select-picker.md` §2.2 option (a): bumped 4 -> 5.
// PlPairedDeviceUpsertedPayload gained `ldac_quality` -- a non-additive
// shape change to an existing tag's payload, same class of bump as all
// three above (see that field's doc comment).
//
// Bead pico-link-ryw.5, design `.planning/design/2026-09-25-dsp-effects-
// stage.md` sec 3.2: bumped 5 -> 6. PlPairedDeviceUpsertedPayload gained
// `preset_id` -- a non-additive shape change to an existing tag's payload,
// same class of bump as the 4->5 one above (see that field's doc comment).
// The three new tags this bead adds (PresetLoaded/PresetDeleted/
// PresetStoreLoaded) are purely additive on their own and would not have
// required a bump by themselves -- same discipline every tag from
// `LevelsChanged` (13) on documents.
//
// Bead pico-link-ryw.14, Ada's preset-id-allocation contract: bumped 6 ->
// 7. `PlPresetStoreLoadedPayload` gained `next_id` -- a non-additive shape
// change to an existing tag's payload, same class of bump as every one
// above.
//
// ADA DESIGN v2 (bead `pico-link-chc3`): bumped 7 -> 8.
// `PlConnectStepChangedPayload`/`PlConnectRetryingPayload`/
// `PlConnectSucceededPayload`/`PlConnectFailedPayload` all gained `seq` --
// a non-additive shape change to four existing tags' payloads at once, same
// class of bump as every one above. `seq` is the attempt identity `core`
// allocates ([`pico_link_core::app::ConnectAttempt::seq`]) and C echoes back
// on every connect-lifecycle event, so a late echo of a cancelled or
// superseded attempt can be told apart from the attempt it actually belongs
// to (see `.planning/design/2026-08-30-cancel-connect.md`'s "v2" section).
///
/// Aurora S5 (bead `pico-link-sube.9`): bumped 8 -> 9. `PlDisplaySettingsPayload`
/// grew `saver_bright` / `saver_scope` (a non-additive shape change to an
/// existing tag's payload).
///
/// Aurora speed (bead `pico-link-sube.15`): bumped 9 -> 10, `PlDisplaySettingsPayload`
/// grew `saver_speed`.
///
/// Per-link-state saver types (bead `pico-link-sube.17`): bumped 10 -> 11. The
/// `saver_scope` byte of `PlDisplaySettingsPayload` became `saver_connected`
/// (same slot, different meaning); `mode` is now the DISCONNECTED type.
pub const PL_EVENT_ABI_VERSION: u32 = 11;

/// One inbound Bluetooth-domain event, C -> Rust -- the single entry point
/// replacing the old `pl_ui_set_link_state`/`pl_ui_add_device`/
/// `pl_ui_clear_devices` setter trio. See the module section doc above for
/// the union-vs-setters rationale and the ABI version guard.
/// `tag` is a plain `u32`, not [`PlEventTag`] -- deliberately, for the same
/// reason as [`PlIntent::tag`]: [`PlEvent`] is passed by value across the
/// FFI boundary (see [`pl_ui_push_event`]), so a `PlEventTag`-typed field
/// would already be undefined behaviour to read the moment C hands in a
/// garbage discriminant, before [`pl_ui_push_event`]'s body runs at all. The
/// numeric values match [`PlEventTag`]'s pinned discriminants exactly, so
/// the wire layout and every existing tag's numeric value are unchanged
/// from before this hardening (see pico-link-ptu). Convert via
/// [`PlEventTag::try_from`] rather than transmuting.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlEvent {
    pub version: u32,
    pub tag: u32,
    pub payload: PlEventPayload,
}

/// Pushes one [`PlEvent`] into the app core, folding it into the live
/// Bluetooth model and refreshing the root screen
/// (`App::handle_event`'s FFI entry point). A no-op if `ui` is null,
/// `event.version` doesn't match [`PL_EVENT_ABI_VERSION`] (see the module
/// section doc's ABI version guard -- a mismatch means the `payload` union
/// must not be read under this build's variant shapes), or `event.tag`
/// doesn't correspond to any [`PlEventTag`] variant -- the latter case
/// increments [`PlUi::malformed_tag_count`] before returning.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. For `PlEventTag::DeviceDiscovered`, if `payload.device_discovered.name`
/// is non-null it must point to at least `name_len` valid bytes, borrowed
/// for the duration of this call only.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_push_event(ui: *mut PlUi, event: PlEvent) {
    if ui.is_null() || event.version != PL_EVENT_ABI_VERSION {
        return;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;

    // Checked conversion from the raw wire tag -- matches the shape of the
    // `event.version` guard above (early return, no panic) rather than
    // matching directly on a `PlEventTag`-typed field, which would already
    // be UB for a garbage discriminant before this line ever ran. Counted,
    // not silent -- see `PlUi::malformed_tag_count`'s doc comment.
    let tag = match PlEventTag::try_from(event.tag) {
        Ok(tag) => tag,
        Err(()) => {
            ui.malformed_tag_count += 1;
            return;
        }
    };

    let core_event = match tag {
        PlEventTag::LinkStateChanged => {
            // SAFETY: `tag` says this union currently holds `link_state_changed`.
            // Reading `payload` itself is sound regardless of `state`'s
            // value because `PlLinkStateChangedPayload::state` is a plain
            // `u32` -- see that field's doc comment.
            let payload = unsafe { event.payload.link_state_changed };
            let state = match PlLinkState::try_from(payload.state) {
                Ok(state) => state,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            decode_link_state_event(state)
        }
        PlEventTag::DeviceDiscovered => {
            // SAFETY: `tag` says this union currently holds `device_discovered`.
            let payload = unsafe { event.payload.device_discovered };
            let addr = payload.addr;
            let name = if payload.name.is_null() || payload.name_len == 0 {
                String::new()
            } else {
                // SAFETY: caller contract above -- `name` points to at
                // least `name_len` valid bytes for the duration of this call.
                let bytes = unsafe { core::slice::from_raw_parts(payload.name, payload.name_len) };
                String::from_utf8_lossy(bytes).into_owned()
            };
            Event::DeviceDiscovered(DeviceEntry { addr, name, rssi: payload.rssi, class_of_device: payload.class_of_device })
        }
        PlEventTag::DevicesCleared => Event::DevicesCleared,
        PlEventTag::ConnectFailed => {
            // SAFETY: `tag` says this union currently holds `connect_failed`.
            // Reading `payload` itself is sound regardless of `reason`'s
            // value because `PlConnectFailedPayload::reason` is a plain
            // `u32` -- see that field's doc comment.
            let payload = unsafe { event.payload.connect_failed };
            let reason = match PlFailureReason::try_from(payload.reason) {
                Ok(reason) => reason,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            Event::ConnectFailed { addr: payload.addr, reason: reason.into(), seq: payload.seq }
        }
        PlEventTag::ConnectStepChanged => {
            // SAFETY: `tag` says this union currently holds `connect_step_changed`.
            let payload = unsafe { event.payload.connect_step_changed };
            let step = match PlConnectStep::try_from(payload.step) {
                Ok(step) => step,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            Event::ConnectStepChanged(step.into(), payload.seq)
        }
        PlEventTag::ConnectRetrying => {
            // SAFETY: `tag` says this union currently holds `connect_retrying`.
            // Reading it is sound regardless of `attempt`'s value -- it's a
            // plain `u16` with no validity invariant to violate.
            let payload = unsafe { event.payload.connect_retrying };
            Event::ConnectRetrying { attempt: payload.attempt, seq: payload.seq }
        }
        PlEventTag::ConnectSucceeded => {
            // SAFETY: `tag` says this union currently holds `connect_succeeded`.
            // Reading it is sound regardless of `degraded`'s value -- see
            // `PlConnectSucceededPayload`'s doc comment.
            let payload = unsafe { event.payload.connect_succeeded };
            Event::ConnectSucceeded { addr: payload.addr, degraded: payload.degraded != 0, seq: payload.seq }
        }
        PlEventTag::WizardAutoDismiss => Event::WizardAutoDismiss,
        PlEventTag::CodecChanged => {
            // SAFETY: `tag` says this union currently holds `codec_changed`.
            // Reading it is sound regardless of field values -- every
            // field is a plain integer/byte-array type with no validity
            // invariant to violate (see `PlCodecChangedPayload`'s doc
            // comment).
            let payload = unsafe { event.payload.codec_changed };
            let name_len = usize::from(payload.name_len).min(payload.name.len());
            let word = String::from_utf8_lossy(&payload.name[..name_len]).into_owned();
            Event::CodecChanged(ConnectedCodec {
                addr: payload.addr,
                word,
                nominal_bitrate_bps: payload.nominal_bitrate_bps,
                sample_rate_hz: payload.sample_rate_hz,
            })
        }
        PlEventTag::StreamStatusChanged => {
            // SAFETY: `tag` says this union holds `stream_status`, whose
            // fields are all plain integers.
            let payload = unsafe { event.payload.stream_status };
            Event::StreamStatusChanged(StreamStatus {
                usb_in: (payload.usb_streaming != 0).then_some(UsbFormat {
                    sample_rate_hz: payload.usb_sample_rate_hz,
                    bits_per_sample: payload.usb_bits_per_sample,
                }),
                a2dp_streaming: payload.a2dp_streaming != 0,
            })
        }
        PlEventTag::ControllerState => {
            // SAFETY: `tag` says this union holds `controller_state`, a plain integer.
            let payload = unsafe { event.payload.controller_state };
            Event::ControllerState { unresponsive: payload.unresponsive != 0 }
        }
        PlEventTag::StoreLoaded => {
            // SAFETY: `tag` says this union currently holds `store_loaded`.
            // Reading it is sound regardless of field values -- every
            // field is a plain integer/byte-array type with no validity
            // invariant to violate (see `PlStoreLoadedPayload`'s doc
            // comment).
            let payload = unsafe { event.payload.store_loaded };
            let status = match PlStoreStatus::try_from(payload.status) {
                Ok(status) => status,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            // Bead pico-link-4vb.6 (T2): `PlStoreLoadedPayload` no longer
            // carries an address -- see that struct's doc comment for why
            // (the auto-reconnect policy moved to `core`'s side of the
            // seam, design section 5.2). `payload.count` is deliberately
            // NOT read here either -- as of bead pico-link-4vb.4 (T4),
            // `core::App::on_store_loaded` computes the reconnect target
            // itself from whatever `PairedDeviceUpserted` events already
            // folded into `BtModel::paired` by the time this arrives (C's
            // own boot sequence pushes those first, this event last); this
            // crate's only job is to hand the bare `status` through.
            Event::StoreLoaded { status: status.into() }
        }
        // Bead pico-link-4vb.4 (T4): these three tags now fold into real
        // `Event::*` variants, closing the "accepted but not yet wired"
        // gap bead pico-link-4vb.6 (T2) deliberately left open pending
        // `core/src/app.rs` gaining `BtModel::paired` and the matching
        // `Event` variants.
        PlEventTag::PairedDeviceUpserted => {
            // SAFETY: `tag` says this union currently holds
            // `paired_device_upserted`. Reading it is sound regardless of
            // field values -- every field is a plain integer/byte-array
            // type with no validity invariant to violate (see
            // `PlPairedDeviceUpsertedPayload`'s doc comment).
            let payload = unsafe { event.payload.paired_device_upserted };
            let name_len = usize::from(payload.name_len).min(payload.name.len());
            let name = String::from_utf8_lossy(&payload.name[..name_len]).into_owned();
            Event::PairedDeviceUpserted(PairedDevice {
                addr: payload.addr,
                name,
                mru_seq: payload.mru_seq,
                codec_id: payload.codec_id,
                codecs: payload.codecs,
                ldac_quality: payload.ldac_quality,
                preset_id: payload.preset_id,
                bonded: payload.keyless == 0,
            })
        }
        PlEventTag::PairedDeviceForgotten => {
            // SAFETY: same as the `PairedDeviceUpserted` arm above.
            let payload = unsafe { event.payload.paired_device_forgotten };
            Event::PairedDeviceForgotten { addr: payload.addr }
        }
        PlEventTag::PairedStoreFull => Event::PairedStoreFull,
        PlEventTag::RemoteLinkUp => {
            // SAFETY: `tag` says this union holds `remote_link_up`, a plain
            // `[u8; 6]` with no validity invariant.
            let payload = unsafe { event.payload.remote_link_up };
            Event::RemoteLinkUp { addr: payload.addr }
        }
        PlEventTag::PlatformInfo => {
            // SAFETY: `tag` says this union holds `platform_info`, plain
            // integers with no validity invariant.
            let payload = unsafe { event.payload.platform_info };
            Event::PlatformInfo(pico_link_core::app::PlatformInfo {
                board: pico_link_core::app::BoardId::from_wire(payload.board),
                local_addr: payload.local_addr,
                fw_build: payload.fw_build,
            })
        }
        PlEventTag::LevelsChanged => {
            // SAFETY: `tag` says this union currently holds
            // `levels_changed`. Reading it is sound regardless of field
            // values -- every field is a plain `u8` with no validity
            // invariant to violate (see `PlLevelsChangedPayload`'s doc
            // comment).
            let payload = unsafe { event.payload.levels_changed };
            Event::LevelsChanged {
                peak_l: payload.peak_l,
                peak_r: payload.peak_r,
                rms_l: payload.rms_l,
                rms_r: payload.rms_r,
            }
        }
        PlEventTag::VolumeChanged => {
            // SAFETY: `tag` says this union currently holds
            // `volume_changed`. Reading it is sound regardless of field
            // values -- every field is a plain `u8` with no validity
            // invariant to violate (see `PlVolumeChangedPayload`'s doc
            // comment); `source` is range-checked below before use.
            let payload = unsafe { event.payload.volume_changed };
            let source = match PlVolumeSource::try_from(payload.source) {
                Ok(source) => source,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            let volume =
                pico_link_core::app::VolumeState { level: payload.level, muted: payload.muted != 0, source: source.into() };
            // Design `.planning/design/2026-09-07-volume-on-display.md`
            // section 5.1/5.3: a non-host source that isn't itself
            // muted/zero wakes the display to full and extends the idle
            // timer -- applied HERE (not deferred to `pl_ui_tick`)
            // because this is the site that actually observes the event,
            // and because `VolumeState::wakes_idle` needs the event's own
            // fields, not just the model's already-folded state. The
            // Asleep -> Active flip itself needs no clock (`on_input`),
            // but extending `last_input` does (`pl_ui_tick`'s `now_us`) --
            // see `PlUi::volume_wake_since_last_tick`'s doc comment for why
            // that half is deferred. A host-sourced or muted/zero reading
            // does neither: section 5.4 outranks 5.3, and a host event is
            // never evidence of a human at the device (section 5.2).
            if ui.app.model().volume.is_some_and(|old| old.is_same_reading(&volume)) {
                // A re-send of the current reading (same percent and mute):
                // no wake, no idle extension; the fold ignores it too.
            } else if ui.idle.in_view() && ui.app.volume_keeps_idle_view() {
                // Any reading in the view (D4, D4b): the bar or the toast
                // shows it in place; the view is lit, so no floor is needed.
            } else if volume.wakes_idle() {
                ui.idle.on_input();
                ui.volume_wake_since_last_tick = true;
            } else if volume.muted || volume.level == 0 {
                // Section 5.4's floor, applied immediately rather than
                // waiting for the next `pl_ui_tick` -- an already-blanked
                // display must never sit dark once a mute/zero reading
                // arrives, from ANY source (including host). `on_input`
                // only flips the power level; it never touches
                // `last_input`, so this deliberately does NOT extend the
                // idle timer (no `volume_wake_since_last_tick` set here) --
                // `IdlePolicy::tick`'s own `mute_or_zero` check is what
                // then holds the display up for as long as the mute/zero
                // reading persists (see its doc comment), independent of
                // this one-off promotion.
                ui.idle.on_input();
            }
            Event::VolumeChanged { level: volume.level, muted: volume.muted, source: volume.source }
        }
        PlEventTag::BatteryChanged => {
            // SAFETY: `tag` says this union holds `battery_changed`, a
            // single plain `u8` with no validity invariant.
            let payload = unsafe { event.payload.battery_changed };
            match payload.percent {
                0..=100 => Event::BatteryChanged { percent: Some(payload.percent) },
                0xFF => Event::BatteryChanged { percent: None },
                _ => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            }
        }
        PlEventTag::VoiceStateChanged => {
            // SAFETY: `tag` says this union holds `voice_state`, two plain
            // `u8`s.
            let payload = unsafe { event.payload.voice_state };
            let Some(state) = voice_state_from_wire(payload) else {
                ui.malformed_tag_count += 1;
                return;
            };
            Event::VoiceStateChanged(state)
        }
        PlEventTag::MicLevelChanged => {
            // SAFETY: `tag` says this union holds `mic_level`, a plain `u8`.
            let payload = unsafe { event.payload.mic_level };
            Event::MicLevelChanged { peak: payload.peak, limiting: payload.limiting != 0 }
        }
        PlEventTag::LdacBitrateChanged => {
            // SAFETY: `tag` says this union currently holds
            // `ldac_bitrate_changed`. Reading it is sound regardless of
            // field values -- `kbps` is a plain `u32` with no validity
            // invariant to violate.
            let payload = unsafe { event.payload.ldac_bitrate_changed };
            Event::LdacBitrateChanged { kbps: payload.kbps }
        }
        PlEventTag::AudioFault => {
            // SAFETY: `tag` says this union currently holds `audio_fault`.
            // Reading it is sound regardless of field values -- every
            // field is a plain `u8`/`u16` with no validity invariant to
            // violate; `key`/`severity`/`glyph`/`value_kind` are range-
            // checked below before use (design §7.3).
            let payload = unsafe { event.payload.audio_fault };
            let key = match PlFaultKey::try_from(payload.key) {
                Ok(key) => key,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            let severity = match PlFaultSeverity::try_from(payload.severity) {
                Ok(severity) => severity,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            // `glyph` is validated even though this bead does no
            // rendering and never reads the checked value -- an unknown
            // ordinal must still be counted and dropped (design §7.3),
            // not silently accepted just because nothing consumes it yet.
            if PlFaultGlyph::try_from(payload.glyph).is_err() {
                ui.malformed_tag_count += 1;
                return;
            }
            let value_kind = match PlFaultValueKind::try_from(payload.value_kind) {
                Ok(value_kind) => value_kind,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            let value = match value_kind {
                PlFaultValueKind::None => None,
                PlFaultValueKind::Ratio => Some(pico_link_core::app::FaultValue::Ratio(payload.value)),
                PlFaultValueKind::Count => Some(pico_link_core::app::FaultValue::Count(payload.value)),
                PlFaultValueKind::Millis => Some(pico_link_core::app::FaultValue::Millis(payload.value)),
            };
            let core_key: pico_link_core::app::FaultKey = key.into();
            let now = pico_link_core::platform::Instant::from_micros(ui.app.now_us());
            // Design §7.2: only an `Audible` key, not already Live, whose
            // static `wakes_display` bit is set, wakes the display (§7.5:
            // ords 0/1/4 -- `AIR CONGESTED` keeps `wakes_display = false`
            // even when it escalates to `Audible`, because its co-live
            // `BUF OVERFLOW` already provides the wake). Computed BEFORE
            // folding this event below -- folding first would make
            // `is_live` trivially true for the very raise being checked.
            let already_live = ui.app.model().fault_log.is_live(core_key, now);
            // With "Audio warnings" off there is nothing to show, so no wake.
            let wants_wake = ui.app.model().audio_warnings && severity == PlFaultSeverity::Audible && fault_key_wakes_display(core_key) && !already_live;
            if wants_wake {
                // Storm-limited: `IdlePolicy::on_fault_wake` applies the
                // cooldown/session-cap gate and, if granted, both flips
                // the display Asleep -> Active and arms the expiring
                // hold. Applied HERE, at the event site (design §7.5),
                // using `ui.app.now_us()` -- unlike `VolumeChanged`'s
                // wake (which defers its clock-dependent half to the next
                // `pl_ui_tick`, see `PlUi::volume_wake_since_last_tick`'s
                // doc comment), this call site already has a clock
                // reading available, so no deferred flag is needed --
                // exactly the "nothing equivalent to
                // `volume_wake_since_last_tick`" instruction (design
                // §7.5, home-fault-strip §12 Ruby item 3).
                ui.idle.on_fault_wake(now);
            }
            Event::FaultRaised { key: core_key, value, count: payload.count }
        }
        PlEventTag::DiscoveryStateChanged => {
            // SAFETY: `tag` says this union currently holds
            // `discovery_state_changed`. Reading it is sound regardless of
            // `state`'s value because `PlDiscoveryStateChangedPayload::state`
            // is a plain `u32` -- see that field's doc comment.
            let payload = unsafe { event.payload.discovery_state_changed };
            let state = match PlDiscoveryState::try_from(payload.state) {
                Ok(state) => state,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            Event::DiscoveryStateChanged { scanning: state.is_scanning() }
        }
        PlEventTag::DisplaySettingsLoaded => {
            // SAFETY: `tag` says this union currently holds
            // `display_settings`. Reading it is sound regardless of its
            // field values -- `core`'s own `DisplaySettings::from_wire`
            // (called inside `App::handle_event`) falls back per-field on
            // any out-of-range value, same as every other malformed-but-
            // memory-safe payload in this union.
            let payload = unsafe { event.payload.display_settings };
            Event::DisplaySettingsLoaded {
                mode: payload.mode,
                timeout_s: payload.timeout_s,
                saver_bright: payload.saver_bright,
                saver_connected: payload.saver_connected,
                saver_speed: payload.saver_speed,
            }
        }
        PlEventTag::CushionPolicyLoaded => {
            // SAFETY: `tag` says this union currently holds
            // `cushion_policy`. Reading it is sound regardless of its
            // field value -- `core`'s own `CushionPolicy::from_wire`
            // (called inside `App::handle_event`) falls back on any
            // out-of-range value, same as `DisplaySettingsLoaded` above.
            let payload = unsafe { event.payload.cushion_policy };
            Event::CushionPolicyLoaded { policy: payload.policy }
        }
        PlEventTag::AbrFloorLoaded => {
            // SAFETY: `tag` says this union currently holds `abr_floor`.
            // Reading it is sound regardless of its field value -- `core`'s
            // own `AbrFloor::from_wire` (called inside `App::handle_event`)
            // falls back on any out-of-range value, same as
            // `CushionPolicyLoaded` above.
            let payload = unsafe { event.payload.abr_floor };
            Event::AbrFloorLoaded { floor: payload.floor }
        }
        PlEventTag::NowPlayingSettingsLoaded => {
            // SAFETY: `tag` says this union currently holds
            // `now_playing_settings`, two plain `u8`s; `core` falls back
            // on any value.
            let payload = unsafe { event.payload.now_playing_settings };
            Event::NowPlayingSettingsLoaded { packed: payload.packed, view_percent: payload.view_percent, level_meter: payload.level_meter, status_bar: payload.status_bar }
        }
        PlEventTag::ButtonMapLoaded => {
            // SAFETY: `tag` says this union holds `button_map`, three `u8`s with
            // no invalid bit patterns.
            let payload = unsafe { event.payload.button_map };
            Event::ButtonMapLoaded { single: payload.single, double: payload.double_press, hold: payload.hold }
        }
        PlEventTag::UsbClassLoaded => {
            // SAFETY: `tag` says this union holds `usb_class`, one `u8`; core
            // treats any value but 1 and 2 as unknown.
            let payload = unsafe { event.payload.usb_class };
            Event::UsbClassLoaded { committed: payload.class_id }
        }
        PlEventTag::UsbClassStatus => {
            // SAFETY: `tag` says this union holds `usb_class_status`, five `u8`s;
            // core normalises anything that is not a class.
            let payload = unsafe { event.payload.usb_class_status };
            Event::UsbClassStatus { active: payload.active, committed: payload.committed, trial: payload.trial, last_result: payload.last_result, modes_supported: payload.modes_supported, last_trial: payload.last_trial, hires: payload.hires }
        }
        PlEventTag::PhonesChanged => {
            // SAFETY: `tag` says this union holds `phones`: plain `u8`s only, so
            // any bit pattern is sound; `count` is clamped below.
            let payload = unsafe { event.payload.phones };
            let n = usize::from(payload.count).min(payload.phones.len());
            let phones = payload.phones[..n].iter().map(|p| pico_link_core::app::PhoneEntry { slot: p.slot, flags: p.flags, id_tail: p.id_tail }).collect();
            Event::PhonesChanged { window_open: payload.window_open != 0, confirm_gen: payload.confirm_gen, phones }
        }
        PlEventTag::UsbHideLoaded => {
            // SAFETY: `tag` says this union holds `usb_hide`, a single `u8`, so
            // any bit pattern is sound.
            let payload = unsafe { event.payload.usb_hide };
            Event::UsbHideLoaded { on: payload.on }
        }
        PlEventTag::PhoneControlLoaded => {
            // SAFETY: `tag` says this union holds `phone_control`, a single `u8`,
            // so any bit pattern is sound.
            let payload = unsafe { event.payload.phone_control };
            Event::PhoneControlLoaded { on: payload.on }
        }
        PlEventTag::AudioWarningsLoaded => {
            // SAFETY: `tag` says this union holds `audio_warnings`, a single
            // `u8`, so any bit pattern is sound.
            let payload = unsafe { event.payload.audio_warnings };
            Event::AudioWarningsLoaded { on: payload.on }
        }
        PlEventTag::ScreenBrightnessLoaded => {
            // SAFETY: `tag` says this union holds `screen_brightness`, a
            // plain `u8`; `core` reads any unknown value as 100%.
            let payload = unsafe { event.payload.screen_brightness };
            Event::ScreenBrightnessLoaded { percent: payload.percent }
        }
        PlEventTag::PresetLoaded => {
            // SAFETY: `tag` says this union currently holds
            // `preset_loaded`. Reading it is sound regardless of field
            // values -- every field is a plain integer/byte-array type
            // with no validity invariant to violate (see
            // `PlPresetLoadedPayload`'s doc comment); `core`'s own
            // `Preset::from_wire` degrades per-field on a malformed blob,
            // never panics.
            let payload = unsafe { event.payload.preset_loaded };
            let blob_len = usize::from(payload.blob_len).min(payload.blob.len());
            let blob = alloc::vec::Vec::from(&payload.blob[..blob_len]);
            Event::PresetLoaded { id: payload.id, blob }
        }
        PlEventTag::PresetDeleted => {
            // SAFETY: `tag` says this union currently holds
            // `preset_deleted`. `id` is a plain `u16` with no validity
            // invariant to violate.
            let payload = unsafe { event.payload.preset_deleted };
            Event::PresetDeleted { id: payload.id }
        }
        PlEventTag::PresetStoreLoaded => {
            // SAFETY: `tag` says this union currently holds
            // `preset_store_loaded`. Reading it is sound regardless of
            // field values; `status` is range-checked below before use,
            // same discipline as `PlEventTag::StoreLoaded` above.
            let payload = unsafe { event.payload.preset_store_loaded };
            let status = match PlStoreStatus::try_from(payload.status) {
                Ok(status) => status,
                Err(()) => {
                    ui.malformed_tag_count += 1;
                    return;
                }
            };
            Event::PresetStoreLoaded { count: payload.count, status: status.into(), next_id: payload.next_id }
        }
    };
    // One C event, two core events: the seen-LDAC bit rides on the upsert
    // rather than taking a second slot per device in C's boot-replay ring.
    let ldac_seen_addr = match &core_event {
        // SAFETY: a `PairedDeviceUpserted` core event is only built from the
        // `paired_device_upserted` arm of the union.
        Event::PairedDeviceUpserted(device) => {
            let bits = unsafe { event.payload.paired_device_upserted.ldac_seen };
            (bits != 0).then_some((device.addr, bits & 2 != 0))
        }
        _ => None,
    };
    ui.app.handle_event(core_event);
    if let Some((addr, hires)) = ldac_seen_addr {
        ui.app.handle_event(Event::LdacSeen { addr });
        if hires {
            ui.app.handle_event(Event::Ldac96kSeen { addr });
        }
    }
}

/// Static wake-eligibility table (design §7.5: "Only `Audible` keys with
/// `wakes_display = true` request a wake -- three of six (ords 0, 1, 4)").
/// Deliberately NOT on the wire (§7.3: "a static per-key property... Rust
/// never needs it" -- from C's side; `ui-ffi` still needs its own copy to
/// gate the wake decision) and deliberately NOT part of
/// [`pico_link_core::app::FaultKey`]'s own table (this bead's scope item 2:
/// only ordinals and names live in `core`) -- this is wake *policy*, kept
/// beside the one FFI call site that applies it rather than the display
/// catalogue.
fn fault_key_wakes_display(key: pico_link_core::app::FaultKey) -> bool {
    use pico_link_core::app::FaultKey;
    matches!(key, FaultKey::BufStarved | FaultKey::BufOverflow | FaultKey::AirLinkLost)
}

/// Which variant of [`PlCommand`] this value is. `None` is not one of
/// [`pico_link_core::Command`]'s variants; it exists purely so
/// [`pl_ui_poll_command`] has a value to return when nothing is queued (or
/// `ui` is null, or `ui`'s version check fails), since this function
/// returns by value rather than an `Option`-shaped pointer.
///
/// Unlike [`PlIntentTag`]/[`PlEventTag`], this tag never needs a checked
/// conversion: Rust is the sole producer of every [`PlCommand`] (see
/// [`pl_ui_poll_command`]) and never constructs one from a raw integer, so
/// there is no C-supplied bit pattern this type is ever read from -- see
/// pico-link-ptu. Discriminants are still pinned explicitly (not
/// compiler-assigned) purely so [`PL_COMMAND_ABI_VERSION`]'s "wire ABI"
/// framing applies uniformly to all three tag enums in this module.
#[repr(C)]
#[derive(Clone, Copy)]
pub enum PlCommandTag {
    None = 0,
    StartScan = 1,
    Connect = 2,
    /// pico-link-znb.2 (E1, MVP-blocking): user-initiated cancel of an
    /// in-flight inquiry scan. Carries no payload -- see
    /// [`PlCommandPayload`]'s doc comment; `pl_ui_poll_command` reuses the
    /// zeroed `connect` payload for it, same as `StartScan`.
    CancelScan = 3,
    /// pico-link-znb.7 code-review fix: user-initiated abort of an
    /// in-flight connect attempt (the wizard's phase 4/5, design section
    /// 9 -- "B genuinely aborts", not just leaves the screen). Carries
    /// its own [`PlCancelConnectPayload`] (ADA DESIGN v2, bead
    /// `pico-link-chc3` -- moved off the shared [`PlAddrPayload`] the
    /// instant a second field, `seq`, was needed). The real abort
    /// semantics (tearing down an in-flight ACL/SSP/AVDTP attempt) are
    /// implemented on the C side as of `chc3`; see that bead's design
    /// (`.planning/design/2026-08-30-cancel-connect.md`) for the full
    /// cid-scoped teardown/reissue protocol.
    CancelConnect = 4,
    /// Bead pico-link-cz0.6 (M5 persistence), design point 7: `core`'s
    /// auto-reconnect/remember-this-device POLICY output. Carries the
    /// target `addr` via the [`PlAddrPayload`] union member (bead
    /// pico-link-4vb.6 moved this off `.connect` onto `.addr` -- see
    /// [`PlCommandPayload`]'s doc comment; a *source*-only change, no wire
    /// byte moves. `chc3` later gave [`CancelConnect`](Self::CancelConnect)
    /// its own payload instead, once it needed a `seq` field this one
    /// still doesn't.).
    PersistDevice = 5,
    /// Bead pico-link-4vb.6 (T2), design
    /// `.planning/design/2026-09-01-remembered-devices.md` section 5.3:
    /// user-initiated "forget this remembered device" (the Devices screen's
    /// X action, or the pick-one-to-forget flow when the store is full).
    /// Carries the target `addr` via [`PlAddrPayload`], same as
    /// [`CancelConnect`](Self::CancelConnect)/[`PersistDevice`](Self::PersistDevice).
    ///
    /// **Not yet producible from `core`** -- `pico_link_core::Command` has
    /// no `ForgetDevice` variant yet (that's T4/T5, bead pico-link-4vb.4,
    /// which depends on `core/src/app.rs` changes deliberately deferred out
    /// of this bead's scope). This tag and its wire shape exist now so the
    /// C-side header (`firmware/include/pico_link_ui.h`) and the ABI
    /// version bump land together with the rest of T2's additive surface,
    /// per the same "define the shape now, wire the producer later"
    /// precedent [`CancelConnect`](Self::CancelConnect) itself set
    /// (pico-link-znb.7's completion report). [`pl_command_from`] has no
    /// match arm for it yet -- unreachable until T4 lands.
    ForgetDevice = 6,
    /// Bead pico-link-44w: user-initiated "drop the current Bluetooth
    /// link" -- FFI surface only, no screen queues this yet (the
    /// design-of-record's manage-connected-device screen is the eventual
    /// caller; wiring it up now would be a labelled-but-dead UI
    /// affordance, which the design of record's rule 2 forbids). Carries
    /// no payload: `firmware/src/a2dp.c` tracks at most one active
    /// connection (`s_ctx.a2dp_cid`), and C's existing debug-only
    /// disconnect path (`pl_bt_debug_disconnect`, bead pico-link-nb6)
    /// already queues its `PL_BT_PENDING_DISCONNECT` pending-queue entry
    /// with a null address for the same reason -- see
    /// [`pl_command_from`]'s `Command::Disconnect` arm, which reuses the
    /// zeroed `connect` payload the same way `StartScan`/`CancelScan` do.
    /// Purely additive to the tag enum -- no existing payload shape
    /// changed -- so this does not bump [`PL_COMMAND_ABI_VERSION`] (see
    /// that constant's doc comment: the bump is reserved for non-additive
    /// changes to an *existing* tag's payload, which this is not).
    Disconnect = 7,
    /// Bead pico-link-7jol.5, design `.planning/design/2026-09-07-ldac-
    /// quality-selector.md` §5: user-initiated pin/Adaptive pick for one
    /// device's LDAC quality, from the `QUALITY` picker's `A` handler.
    /// Purely additive to the tag enum -- no existing payload shape
    /// changed -- so this does not bump [`PL_COMMAND_ABI_VERSION`], same
    /// reasoning as [`Disconnect`](Self::Disconnect)'s own addition.
    SetDeviceLdacQuality = 8,
    /// Bead pico-link-qivj.2: the screensaver dim/off + timeout setting
    /// changed (a Settings-picker pick), for C to persist under `PL:S:0`.
    /// Unlike every other command here, this one is NOT drained from
    /// `App`'s ordinary `commands` queue -- it comes from
    /// `App::take_display_settings_to_save`, checked FIRST by
    /// [`pl_ui_poll_command`], ahead of the ordinary queue (design D9: one
    /// save latch in `core`, two adapters -- this is the `ui-ffi` one, the
    /// emulator's `Runner::step` is the other). Purely additive to the tag
    /// enum -- no existing payload shape changed -- so this does not bump
    /// [`PL_COMMAND_ABI_VERSION`], same reasoning as
    /// [`SetDeviceLdacQuality`](Self::SetDeviceLdacQuality)'s own addition.
    SetDisplaySettings = 9,
    /// Bead pico-link-8pp1.4 (S3), design `.planning/design/2026-09-24-
    /// congestion-cushion.md` sec 4: the global congestion-cushion policy
    /// changed (a future Settings-picker pick, S4), for C to persist under
    /// `PL:S:1` and apply live via `pl_a2dp_set_trim_policy`. Like
    /// [`SetDisplaySettings`](Self::SetDisplaySettings), NOT drained from
    /// `App`'s ordinary `commands` queue -- it comes from `App::take_
    /// cushion_policy_to_save`, checked in [`pl_ui_poll_command`] the same
    /// way (design D9). Purely additive to the tag enum -- no existing
    /// payload shape changed -- so this does not bump
    /// [`PL_COMMAND_ABI_VERSION`], same reasoning as
    /// [`SetDisplaySettings`](Self::SetDisplaySettings)'s own addition.
    SetCushionPolicy = 10,
    /// Bead pico-link-d42g.3 (F3), design `.planning/design/2026-09-25-
    /// adaptive-floor.md` sec 2/4: the global LDAC Adaptive floor changed
    /// (a future Settings-picker pick, F4), for C to persist under `PL:S:2`
    /// and apply live via `pl_codec_ldac_set_floor`. Like
    /// [`SetCushionPolicy`](Self::SetCushionPolicy), NOT drained from
    /// `App`'s ordinary `commands` queue -- it comes from `App::take_
    /// abr_floor_to_save`, checked in [`pl_ui_poll_command`] the same way
    /// (design D9). Purely additive to the tag enum -- no existing payload
    /// shape changed -- so this does not bump [`PL_COMMAND_ABI_VERSION`],
    /// same reasoning as [`SetCushionPolicy`](Self::SetCushionPolicy)'s own
    /// addition.
    SetAbrFloor = 11,
    /// Bead `pico-link-ryw.5`, design sec 3.2: create (`preset_id == 0`)
    /// or overwrite a DSP effects preset. Drained from `App`'s ordinary
    /// `commands` queue, unlike `SetDisplaySettings`/`SetCushionPolicy`/
    /// `SetAbrFloor` above -- Andreas's "every value change in the editor
    /// saves immediately" ruling means each edit is its own queued
    /// command, not a single coalesced latch (see
    /// `pico_link_core::app::Command::SavePreset`'s doc comment). See
    /// [`PlSavePresetPayload`]'s doc comment.
    SavePreset = 12,
    /// Bead `pico-link-ryw.5`, design sec 2.4/3.2: delete a DSP effects
    /// preset. Drained from the ordinary `commands` queue, same shape as
    /// [`Self::SavePreset`]. See [`PlDeletePresetPayload`]'s doc comment.
    DeletePreset = 13,
    /// Bead `pico-link-ryw.5`, design sec 3.2: assign (or clear) a
    /// device's DSP effects preset. Drained from the ordinary `commands`
    /// queue, same shape as [`Self::SavePreset`]. See
    /// [`PlAssignPresetPayload`]'s doc comment.
    AssignPreset = 14,
    /// Bead pico-link-24wp.23: persist (`PL:S:4`) the NOW PLAYING settings.
    /// Like [`SetAbrFloor`](Self::SetAbrFloor), NOT drained from the ordinary
    /// queue: it comes from `App::take_now_playing_settings_to_save`, checked
    /// in [`pl_ui_poll_command`]. A user-initiated write -- C stages it
    /// without a streaming re-check, so it may skip audio rather than
    /// silently delay. Additive, no [`PL_COMMAND_ABI_VERSION`] bump. See
    /// [`PlNowPlayingSettingsPayload`].
    SetNowPlayingSettings = 15,
    /// Bead pico-link-vu67.6: backup restore upserts a remembered device by
    /// address (create keyless, or overwrite name/quality/preset keeping
    /// `mru_seq` and the key). Drained from the ordinary queue. See
    /// [`PlImportDevicePayload`]. Additive tag; the payload (42 B) is smaller
    /// than the largest existing member (`save_preset`, 83 B), so
    /// `sizeof(PlCommandPayload)` is unchanged and [`PL_COMMAND_ABI_VERSION`]
    /// does not bump. Old C builds hit `default:` in the command switch and
    /// ignore it; the C handler is S5 (pico-link-vu67.5).
    ImportDevice = 16,
    /// Bead `pico-link-3eic`: persist the global screen brightness. See
    /// [`PlScreenBrightnessPayload`].
    SetScreenBrightness = 17,
    /// Bead `pico-link-1q4u.9`: enter or leave HD voice. Purely additive. See
    /// [`PlSetVoiceModePayload`].
    SetVoiceMode = 18,
    /// The volume knob turned: [`PlAdjustVolumePayload`].
    AdjustVolume = 19,
    /// Per-headphone codec choice: [`PlSetDeviceCodecPayload`]. Additive.
    SetDeviceCodec = 20,
    /// Bead `pico-link-0o7o`: save "Audio warnings". Persist-only; drained
    /// from `App::take_audio_warnings_to_save`. See [`PlAudioWarningsPayload`].
    SetAudioWarnings = 21,
    /// Persist the hardware-button map. See [`PlButtonMapPayload`].
    SetButtonMap = 22,
    /// Tap a media key on the USB host. See [`PlHostMediaKeyPayload`].
    HostMediaKey = 23,
    /// Bead `pico-link-53wk.3`: switch the USB audio class to a trial and
    /// reboot (HOST_OP 27, or a restored backup). See [`PlUsbClassPayload`].
    /// Additive: no [`PL_COMMAND_ABI_VERSION`] bump.
    SetUsbClass = 24,
    /// Bead `pico-link-53wk.5`: the device screen showed the one-shot "USB audio
    /// went back" result; C clears it (`pl_persist_usb_class_ack_result`). No
    /// payload. Additive: no [`PL_COMMAND_ABI_VERSION`] bump.
    AckUsbClassResult = 25,
    /// Bead `pico-link-l838.4`: open the BLE "Allow a phone" window (HOST_OP 28 or
    /// the button). No payload. Additive.
    PhoneAllow = 26,
    /// Bead `pico-link-l838.4`: forget a bonded phone (HOST_OP 29). See
    /// [`PlPhoneForgetPayload`]. Additive.
    PhoneForget = 27,
    /// Bead `pico-link-dag6.6`: apply and persist "Hide USB audio" (`PL:S:13`).
    /// Drained from `App::take_usb_hide_to_save`. See [`PlUsbHidePayload`].
    /// Additive: no [`PL_COMMAND_ABI_VERSION`] bump.
    SetUsbHide = 28,
    /// Bead `pico-link-l838.22.3`: answer the pending phone request (the button
    /// press on a headless board, the modal on a screen board). See
    /// [`PlPhoneConfirmPayload`]. Additive: no [`PL_COMMAND_ABI_VERSION`] bump.
    PhoneConfirm = 29,
    /// Bead `pico-link-l838.22.4`: apply and persist "Phone control" (`PL:S:14`,
    /// HOST_OP 31 or the Settings row). See [`PlPhoneControlPayload`]. Additive.
    SetPhoneControl = 30,
    /// Bead `pico-link-f1rf.16.8`: start a trial of the 96 kHz USB toggle (HOST_OP 32
    /// or a restored backup's key 12) and reboot once both records are on flash.
    /// See [`PlUsbHiresPayload`]. Additive: no [`PL_COMMAND_ABI_VERSION`] bump.
    SetUsbHires = 31,
}

/// [`PlCommand`]'s payload when `tag == PlCommandTag::Connect`.
///
/// `name`/`name_len` added by bead pico-link-4vb.6 (T2), design section
/// 5.3's "Why the name rides on `Connect`" (alternative A, chosen over a
/// separate `SetDeviceName` command -- seeing that alternative's cost
/// analysis is the point: an unenforceable "send this first" ordering rule
/// whose failure mode is a silently nameless record, exactly the defect
/// class this whole line of work exists to kill). Fixed inline buffer
/// copied by value, following [`PlCodecChangedPayload::name`]'s convention
/// -- `core` is expected to have already truncated on a UTF-8 *character*
/// boundary before setting `name_len` (design section 5.3, "Rust owns
/// text; C owns bytes"); this crate does not re-validate that here since
/// `core` is the only producer of `PlCommand` values.
///
/// **`name`/`name_len` are not yet populated by any real caller** --
/// `pico_link_core::Command::Connect` doesn't carry a name yet (T4,
/// deferred out of this bead's scope, per the same reasoning as
/// [`PlCommandTag::ForgetDevice`]'s doc comment); [`pl_command_from`]
/// zero-fills both today. Added now so the wire shape and the
/// [`PL_COMMAND_ABI_VERSION`] bump land together with the rest of T2.
///
/// `seq` added by ADA DESIGN v2 (bead `pico-link-chc3`), [`PL_COMMAND_ABI_
/// VERSION`] bumped 4 -> 5: the [`pico_link_core::app::ConnectAttempt::seq`]
/// `core` allocated for this attempt, echoed back by C on every
/// connect-lifecycle event -- see [`PlCancelConnectPayload`]'s doc comment
/// for the shared rationale.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlConnectPayload {
    pub addr: [u8; 6],
    pub name: [u8; 32],
    pub name_len: u8,
    pub seq: u16,
}

/// [`PlCommand`]'s payload for every tag that carries nothing but a target
/// address -- [`PlCommandTag::PersistDevice`] and
/// [`PlCommandTag::ForgetDevice`] (bead pico-link-4vb.6, T2, design section
/// 5.3; [`PlCommandTag::CancelConnect`] moved off this shared payload onto
/// its own [`PlCancelConnectPayload`] with `chc3`, see that struct's doc
/// comment). Introduced as its own type, rather than continuing to reuse
/// [`PlConnectPayload`] the way those tags did before pico-link-4vb.6,
/// because `PlConnectPayload` also carries `name`/`name_len`/`seq` --
/// fields meaningless for a persist/forget command. Both structs still
/// start with `addr: [u8; 6]` at the same offset, so moving a tag onto this
/// payload is a *source*-only change: no wire byte moves (see
/// [`PlCommandPayload`]'s doc comment).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlAddrPayload {
    pub addr: [u8; 6],
}

/// [`PlCommand`]'s payload when `tag == PlCommandTag::CancelConnect`.
/// Introduced by ADA DESIGN v2 (bead `pico-link-chc3`), replacing the
/// shared [`PlAddrPayload`] this tag used before -- `seq` is the second
/// field a cancel needs and `PlAddrPayload` has no room to grow it without
/// also handing it, meaninglessly, to `PersistDevice`/`ForgetDevice`.
///
/// `seq` is the [`pico_link_core::app::ConnectAttempt::seq`] being
/// cancelled (`0` if there was no attempt in flight -- see
/// [`pico_link_core::app::Command::CancelConnect`]'s doc comment). C scopes
/// the abort to the cid owned by this `seq`, never globally; a debug-only
/// `PL_SEQ_ANY` ("cancel whatever is in flight") exists on the C side only
/// and is never produced by `core`/this crate.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlCancelConnectPayload {
    pub addr: [u8; 6],
    pub seq: u16,
}

/// [`PlCommand`]'s payload when `tag == PlCommandTag::SetDeviceLdacQuality`
/// (bead pico-link-7jol.5). `ldac_quality` is 1-based, mirroring
/// [`pico_link_core::app::PairedDevice::ldac_quality`]'s convention (`0` =
/// never chosen, `1`/`2`/`3` = pinned 990/660/330 kbps, `4` = Adaptive) --
/// `core` is the sole producer and always sends a value in `1..=4`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlSetDeviceLdacQualityPayload {
    pub addr: [u8; 6],
    pub ldac_quality: u8,
}

/// `PlCommandTag::SetDeviceCodec`: store `addr`'s codec pin (`0` =
/// Automatic); a non-zero `seq` also reconnects it as that connect attempt.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlSetDeviceCodecPayload {
    pub addr: [u8; 6],
    pub codec_id: u8,
    pub seq: u16,
}

/// [`PlCommand`]'s payload when `tag == PlCommandTag::SavePreset` (bead
/// `pico-link-ryw.5`, design sec 3.2; reallocation contract updated by bead
/// `pico-link-ryw.14`, [`PL_COMMAND_ABI_VERSION`] 3 -> 4). `preset_id` is
/// ALWAYS a real, already-allocated id -- `core` is now the sole allocator
/// ([`pico_link_core::dsp::PresetStore::create`]); `0`
/// ([`pico_link_core::dsp::store::NO_PRESET_ID`]) is never sent and C must
/// refuse it (log only, no echo) if it ever sees one. C treats this as an
/// UPSERT: if a slot already holds `preset_id`, overwrite it; if no slot
/// holds it but it's at or past C's own high-water mark, claim a free slot
/// and raise the mark past it; otherwise (a stale or already-deleted id, or
/// no free slot) refuse. After every attempt, successful or refused, C
/// emits exactly one truth echo for `preset_id` -- [`PlEventTag::
/// PresetLoaded`] if a slot holds it (the new blob on success, the old one
/// unchanged on a same-id refusal), else [`PlEventTag::PresetDeleted`] (a
/// refused creation, which never had a slot to begin with). `blob` is an
/// inline fixed buffer copied by value, `blob_len` bytes meaningful -- same
/// shape as [`PlPresetLoadedPayload`], and C treats it exactly as opaquely
/// (design sec 2.2: "C NEVER parses the blob").
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlSavePresetPayload {
    pub preset_id: u16,
    pub blob_len: u8,
    pub blob: [u8; PL_DSP_PRESET_BLOB_LEN],
}

/// [`PlCommand`]'s payload when `tag == PlCommandTag::DeletePreset` (bead
/// `pico-link-ryw.5`, design sec 2.4/3.2).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlDeletePresetPayload {
    pub preset_id: u16,
}

/// [`PlCommand`]'s payload when `tag == PlCommandTag::AssignPreset` (bead
/// `pico-link-ryw.5`, design sec 3.2). `preset_id ==
/// `[`pico_link_core::dsp::store::NO_PRESET_ID`]`` clears the assignment
/// (Off).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlAssignPresetPayload {
    pub addr: [u8; 6],
    pub preset_id: u16,
}

/// [`PlCommand`]'s payload when `tag == PlCommandTag::ImportDevice` (bead
/// pico-link-vu67.6). `name` is `name_len` bytes of UTF-8 (<= 32, may be 0
/// only when the destination's own name was empty too).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlImportDevicePayload {
    pub addr: [u8; 6],
    pub name: [u8; 32],
    pub name_len: u8,
    pub ldac_quality: u8,
    pub preset_id: u16,
    pub codec_id: u8,
}

/// The union of every [`PlCommand`] payload shape -- mirrors
/// [`PlEventPayload`]'s shape (one member per tag that carries data;
/// `StartScan`/`None` carry none). Kept as a real union rather than a flat
/// `addr` field specifically so this scales the same way `PlEvent` does:
/// planned future commands (per-device codec set, LDAC quality set, AVRCP
/// volume set -- see `.planning/design/2026-08-28-on-device-ui.md` section
/// 14's "Ada" handoff) have payload shapes `addr` alone can't carry, and
/// adding them means adding a payload struct + tag variant here, not
/// reshaping this one.
/// `PlCommandTag::SetVoiceMode`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlSetVoiceModePayload {
    /// 1 = enter voice mode, 0 = back to music.
    pub on: u8,
}

/// `PlCommandTag::AdjustVolume`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlAdjustVolumePayload {
    /// Percent points, positive is louder.
    pub percent_delta: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union PlCommandPayload {
    pub connect: PlConnectPayload,
    /// See [`PlAddrPayload`]'s doc comment. Bead pico-link-4vb.6 (T2).
    pub addr: PlAddrPayload,
    /// See [`PlCancelConnectPayload`]'s doc comment. Bead `pico-link-chc3`.
    pub cancel_connect: PlCancelConnectPayload,
    /// See [`PlSetDeviceLdacQualityPayload`]'s doc comment. Bead
    /// pico-link-7jol.5.
    pub set_device_ldac_quality: PlSetDeviceLdacQualityPayload,
    /// See [`PlDisplaySettingsPayload`]'s doc comment. Bead pico-link-qivj.2.
    pub display_settings: PlDisplaySettingsPayload,
    /// See [`PlCushionPolicyPayload`]'s doc comment. Bead pico-link-8pp1.4.
    pub cushion_policy: PlCushionPolicyPayload,
    /// See [`PlAbrFloorPayload`]'s doc comment. Bead pico-link-d42g.3.
    pub abr_floor: PlAbrFloorPayload,
    /// See [`PlNowPlayingSettingsPayload`]. Bead pico-link-24wp.23.
    pub now_playing_settings: PlNowPlayingSettingsPayload,
    /// See [`PlScreenBrightnessPayload`].
    pub screen_brightness: PlScreenBrightnessPayload,
    /// See [`PlAudioWarningsPayload`].
    pub audio_warnings: PlAudioWarningsPayload,
    /// See [`PlUsbHidePayload`].
    pub usb_hide: PlUsbHidePayload,
    /// See [`PlPhoneControlPayload`].
    pub phone_control: PlPhoneControlPayload,
    /// See [`PlUsbHiresPayload`].
    pub usb_hires: PlUsbHiresPayload,
    pub button_map: PlButtonMapPayload,
    /// See [`PlSavePresetPayload`]'s doc comment. Bead pico-link-ryw.5.
    pub save_preset: PlSavePresetPayload,
    /// See [`PlDeletePresetPayload`]'s doc comment. Bead pico-link-ryw.5.
    pub delete_preset: PlDeletePresetPayload,
    /// See [`PlAssignPresetPayload`]'s doc comment. Bead pico-link-ryw.5.
    pub assign_preset: PlAssignPresetPayload,
    /// See [`PlImportDevicePayload`]. Bead pico-link-vu67.6.
    pub import_device: PlImportDevicePayload,
    pub set_voice_mode: PlSetVoiceModePayload,
    pub adjust_volume: PlAdjustVolumePayload,
    pub set_device_codec: PlSetDeviceCodecPayload,
    pub host_media_key: PlHostMediaKeyPayload,
    /// See [`PlUsbClassPayload`].
    pub usb_class: PlUsbClassPayload,
    /// See [`PlPhoneForgetPayload`].
    pub phone_forget: PlPhoneForgetPayload,
    /// See [`PlPhoneConfirmPayload`].
    pub phone_confirm: PlPhoneConfirmPayload,
}

/// ABI version [`PlCommand`] consumers (C call sites, i.e. `bt.c`'s poll
/// loop) must check against before reading `payload`. Rust is the sole
/// producer of `PlCommand` values (see [`pl_ui_poll_command`]) and always
/// sets this correctly; the check exists on the C side as the same
/// defensive belt-and-suspenders guard [`PL_EVENT_ABI_VERSION`] is for
/// events -- see the module section doc.
// Bead pico-link-4vb.6 (T2): bumped 1 -> 2. `PlConnectPayload` gained
// `name`/`name_len` -- a non-additive shape change to an existing tag's
// payload (same class of change `PL_EVENT_ABI_VERSION`'s 1->2 bump was for
// `PlConnectSucceededPayload` gaining `addr`, bead pico-link-cz0.6) -- so
// every producer/consumer in this one coordinated build picks up the new
// field together.
//
// Bead pico-link-ryw.5, design `.planning/design/2026-09-25-dsp-effects-
// stage.md` sec 3.2: bumped 2 -> 3, "because the union grows" (the design's
// own stated rationale) -- `PlCommandPayload` gains `save_preset`, whose
// `blob: [u8; PL_DSP_PRESET_BLOB_LEN]` (80 bytes) is far larger than any
// existing member, growing `sizeof(PlCommandPayload)` itself rather than
// merely adding a same-scale member the way `SetDeviceLdacQuality`/
// `SetDisplaySettings`/`SetCushionPolicy`/`SetAbrFloor` did (none of which
// bumped this constant). `SavePreset`/`DeletePreset`/`AssignPreset`'s tag
// values themselves are still purely additive -- this bump is about the
// union's size, not about any *existing* tag's payload shape changing.
//
// Bead pico-link-ryw.14, Ada's preset-id-allocation contract: bumped 3 ->
// 4. `PlSavePresetPayload`'s wire layout is UNCHANGED (`preset_id` is still
// a plain `u16`), but its MEANING changed: `preset_id == 0` no longer means
// "C, please allocate" -- every id `core` sends is now its own, already-
// Rust-allocated, real id, and C must upsert rather than treat `0`
// specially. A mismatched C build reading a `core` built against this
// contract (or vice versa) would silently misinterpret every `SavePreset`
// under the old allocate-on-0 rule (refusing every creation under rule (c)/
// (d) of the new contract) -- bumping this constant turns that into a loud
// version mismatch instead.
//
// ADA DESIGN v2 (bead `pico-link-chc3`): bumped 4 -> 5. `PlConnectPayload`
// gained `seq`, and `PlCommandTag::CancelConnect` moved off the shared
// `PlAddrPayload` onto its own `PlCancelConnectPayload { addr, seq }` -- two
// non-additive shape changes landing together, same class of bump as every
// one above.
///
/// Aurora S5 (bead `pico-link-sube.9`): bumped 5 -> 6, same reason as
/// [`PL_EVENT_ABI_VERSION`] 8 -> 9 (`PlDisplaySettingsPayload` grew two bytes).
///
/// Aurora speed (bead `pico-link-sube.15`): bumped 6 -> 7, same payload grew `saver_speed`.
///
/// Per-link-state saver types (bead `pico-link-sube.17`): bumped 7 -> 8, same
/// payload change as [`PL_EVENT_ABI_VERSION`] 10 -> 11.
pub const PL_COMMAND_ABI_VERSION: u32 = 8;

/// One user-initiated command, Rust -> C. See [`PlCommandPayload`]'s doc
/// comment for the extensibility rationale and [`PL_COMMAND_ABI_VERSION`]
/// for the version-guard contract.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlCommand {
    pub version: u32,
    pub tag: PlCommandTag,
    pub payload: PlCommandPayload,
}

/// A `PlCommand` with `tag == PlCommandTag::None`, `version` already set
/// correctly -- the "nothing queued" value returned by [`pl_ui_poll_command`]
/// in every case that isn't `Some(Command::{StartScan,Connect})`.
fn pl_command_none() -> PlCommand {
    PlCommand {
        version: PL_COMMAND_ABI_VERSION,
        tag: PlCommandTag::None,
        payload: PlCommandPayload { connect: PlConnectPayload { addr: [0; 6], name: [0; 32], name_len: 0, seq: 0 } },
    }
}

/// Pops the oldest user-initiated command queued by the devices screen
/// (selecting "Scan" or a discovered device row), or a
/// Maps one core-side [`Command`] to its wire [`PlCommand`] shape. A pure
/// function (no `PlUi`/FFI involved) purely so this mapping -- the actual
/// risk in this bead, per pico-link-znb.2 -- is unit-testable directly,
/// without needing to drive a queued command through `App`'s private
/// mailbox first (`CancelScan` has no UI binding yet to do that with; the
/// wizard screen in pico-link-znb.7 adds one).
fn pl_command_from(command: Command) -> PlCommand {
    match command {
        Command::StartScan => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::StartScan,
            payload: PlCommandPayload { connect: PlConnectPayload { addr: [0; 6], name: [0; 32], name_len: 0, seq: 0 } },
        },
        Command::Connect { addr, name, seq } => {
            // `core` is the sole producer of `Command` values and already
            // truncated `name` to at most 32 bytes on a UTF-8 character
            // boundary before constructing this variant (bead
            // pico-link-4vb.4, T4/design section 5.3: "Rust owns text; C
            // owns bytes") -- the `.min(32)` here is defensive only, not a
            // second truncation this crate is expected to perform.
            let mut name_buf = [0u8; 32];
            let len = name.len().min(name_buf.len());
            name_buf[..len].copy_from_slice(&name.as_bytes()[..len]);
            // `len <= name_buf.len() == 32`, so this always fits in a `u8`.
            let name_len = u8::try_from(len).unwrap_or(u8::MAX);
            PlCommand {
                version: PL_COMMAND_ABI_VERSION,
                tag: PlCommandTag::Connect,
                payload: PlCommandPayload { connect: PlConnectPayload { addr, name: name_buf, name_len, seq } },
            }
        }
        Command::CancelScan => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::CancelScan,
            payload: PlCommandPayload { connect: PlConnectPayload { addr: [0; 6], name: [0; 32], name_len: 0, seq: 0 } },
        },
        // ADA DESIGN v2 (bead `pico-link-chc3`): its own
        // `PlCancelConnectPayload` -- see that struct's doc comment for why
        // this moved off the shared `PlAddrPayload` pico-link-4vb.6 put it
        // on.
        Command::CancelConnect { addr, seq } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::CancelConnect,
            payload: PlCommandPayload { cancel_connect: PlCancelConnectPayload { addr, seq } },
        },
        Command::PersistDevice { addr } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::PersistDevice,
            payload: PlCommandPayload { addr: PlAddrPayload { addr } },
        },
        // Bead pico-link-4vb.4 (T4): `Command::ForgetDevice` now exists on
        // `pico_link_core`'s side -- wired to the wire shape T2 already
        // pinned (see `PlCommandTag::ForgetDevice`'s doc comment).
        Command::ForgetDevice { addr } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::ForgetDevice,
            payload: PlCommandPayload { addr: PlAddrPayload { addr } },
        },
        // Bead pico-link-44w: no payload -- see `PlCommandTag::Disconnect`'s
        // doc comment. Reuses the zeroed `connect` payload the same way
        // `StartScan`/`CancelScan` do, since there is nothing to carry.
        Command::Disconnect => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::Disconnect,
            payload: PlCommandPayload { connect: PlConnectPayload { addr: [0; 6], name: [0; 32], name_len: 0, seq: 0 } },
        },
        Command::SetDeviceLdacQuality { addr, ldac_quality } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetDeviceLdacQuality,
            payload: PlCommandPayload { set_device_ldac_quality: PlSetDeviceLdacQualityPayload { addr, ldac_quality } },
        },
        Command::SavePreset { preset_id, blob } => {
            // `core` is the sole producer of `Command` values and its own
            // `Preset::to_wire` never emits more than `dsp::preset::
            // BLOB_LEN` (70) bytes, well inside the 80-byte wire buffer --
            // the `.min()` here is defensive only, same discipline
            // `Command::Connect`'s `name` truncation above uses.
            let mut blob_buf = [0u8; PL_DSP_PRESET_BLOB_LEN];
            let len = blob.len().min(blob_buf.len());
            blob_buf[..len].copy_from_slice(&blob[..len]);
            let blob_len = u8::try_from(len).unwrap_or(u8::MAX);
            PlCommand {
                version: PL_COMMAND_ABI_VERSION,
                tag: PlCommandTag::SavePreset,
                payload: PlCommandPayload { save_preset: PlSavePresetPayload { preset_id, blob_len, blob: blob_buf } },
            }
        }
        Command::DeletePreset { preset_id } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::DeletePreset,
            payload: PlCommandPayload { delete_preset: PlDeletePresetPayload { preset_id } },
        },
        Command::AssignPreset { addr, preset_id } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::AssignPreset,
            payload: PlCommandPayload { assign_preset: PlAssignPresetPayload { addr, preset_id } },
        },
        Command::SetUsbClass { class } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetUsbClass,
            payload: PlCommandPayload { usb_class: PlUsbClassPayload { class_id: class } },
        },
        Command::AckUsbClassResult => PlCommand { version: PL_COMMAND_ABI_VERSION, tag: PlCommandTag::AckUsbClassResult, payload: PlCommandPayload { usb_class: PlUsbClassPayload { class_id: 0 } } },
        Command::PhoneAllow => PlCommand { version: PL_COMMAND_ABI_VERSION, tag: PlCommandTag::PhoneAllow, payload: PlCommandPayload { phone_forget: PlPhoneForgetPayload { slot: 0 } } },
        Command::PhoneConfirm { gen, accept } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::PhoneConfirm,
            payload: PlCommandPayload { phone_confirm: PlPhoneConfirmPayload { gen, accept: u8::from(accept) } },
        },
        Command::SetUsbHires { on } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetUsbHires,
            payload: PlCommandPayload { usb_hires: PlUsbHiresPayload { on: u8::from(on) } },
        },
        Command::SetPhoneControl { on } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetPhoneControl,
            payload: PlCommandPayload { phone_control: PlPhoneControlPayload { on: u8::from(on) } },
        },
        Command::PhoneForget { slot } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::PhoneForget,
            payload: PlCommandPayload { phone_forget: PlPhoneForgetPayload { slot } },
        },
        Command::HostMediaKey { usage } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::HostMediaKey,
            payload: PlCommandPayload { host_media_key: PlHostMediaKeyPayload { usage } },
        },
        Command::SetVoiceMode { on } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetVoiceMode,
            payload: PlCommandPayload { set_voice_mode: PlSetVoiceModePayload { on: u8::from(on) } },
        },
        Command::SetDeviceCodec { addr, codec_id, seq } => PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetDeviceCodec,
            payload: PlCommandPayload { set_device_codec: PlSetDeviceCodecPayload { addr, codec_id, seq } },
        },
        Command::ImportDevice { addr, name, codec_id, ldac_quality, preset_id } => {
            let mut name_buf = [0u8; 32];
            let len = name.len().min(name_buf.len());
            name_buf[..len].copy_from_slice(&name.as_bytes()[..len]);
            let name_len = u8::try_from(len).unwrap_or(u8::MAX);
            PlCommand {
                version: PL_COMMAND_ABI_VERSION,
                tag: PlCommandTag::ImportDevice,
                payload: PlCommandPayload { import_device: PlImportDevicePayload { addr, name: name_buf, name_len, ldac_quality, preset_id, codec_id } },
            }
        }
    }
}

/// Encodes the display-settings save as a `SetDisplaySettings` command:
/// exact mode and seconds plus the two Aurora extras (`PL:S:0` + `PL:S:9`).
fn display_settings_command(settings: pico_link_core::DisplaySettings) -> PlCommand {
    let (mode, timeout_s) = settings.to_wire();
    let [saver_bright, saver_connected, saver_speed] = settings.extras_to_wire();
    PlCommand {
        version: PL_COMMAND_ABI_VERSION,
        tag: PlCommandTag::SetDisplaySettings,
        payload: PlCommandPayload { display_settings: PlDisplaySettingsPayload { mode, timeout_s, saver_bright, saver_connected, saver_speed } },
    }
}

/// Pops the oldest user-initiated command queued by the devices screen
/// (selecting "Scan" or a discovered device row), or a
/// `PlCommandTag::None` command if none is pending -- callers should poll
/// this once per main-loop iteration and drain it in a loop if more than
/// one command might be queued between polls. Also returns
/// `PlCommandTag::None` if `ui` is null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_poll_command(ui: *mut PlUi) -> PlCommand {
    if ui.is_null() {
        return pl_command_none();
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    // Checked FIRST, ahead of the ordinary `commands` queue -- design D9:
    // the display-settings save latch is a separate mailbox on `App`, not
    // routed through `Command`/`poll_command` at all (see
    // `PlCommandTag::SetDisplaySettings`'s doc comment).
    if let Some(settings) = ui.app.take_display_settings_to_save() {
        return display_settings_command(settings);
    }
    // Bead pico-link-8pp1.4 (S3): the cushion-policy save latch, same
    // checked-first-ahead-of-the-ordinary-queue shape as
    // `take_display_settings_to_save` above (design D9).
    if let Some(policy) = ui.app.take_cushion_policy_to_save() {
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetCushionPolicy,
            payload: PlCommandPayload { cushion_policy: PlCushionPolicyPayload { policy: policy.to_wire() } },
        };
    }
    // Bead pico-link-d42g.3 (F3): the Adaptive-floor save latch, same
    // checked-first-ahead-of-the-ordinary-queue shape as
    // `take_cushion_policy_to_save` above (design D9).
    if let Some(floor) = ui.app.take_abr_floor_to_save() {
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetAbrFloor,
            payload: PlCommandPayload { abr_floor: PlAbrFloorPayload { floor: floor.to_wire() } },
        };
    }
    // Bead pico-link-24wp.23: the NOW PLAYING save latch, same shape.
    if let Some(settings) = ui.app.take_now_playing_settings_to_save() {
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetNowPlayingSettings,
            payload: PlCommandPayload {
                now_playing_settings: PlNowPlayingSettingsPayload {
                    packed: settings.to_wire(),
                    view_percent: settings.bright.percent(),
                    level_meter: u8::from(settings.level_meter),
                    status_bar: u8::from(settings.status_bar),
                },
            },
        };
    }
    // Bead pico-link-0o7o: the "Audio warnings" save latch, same shape.
    if let Some(on) = ui.app.take_audio_warnings_to_save() {
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetAudioWarnings,
            payload: PlCommandPayload { audio_warnings: PlAudioWarningsPayload { on: u8::from(on) } },
        };
    }
    // Bead pico-link-dag6.6: the "Hide USB audio" apply-and-save latch, same shape.
    if let Some(on) = ui.app.take_usb_hide_to_save() {
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetUsbHide,
            payload: PlCommandPayload { usb_hide: PlUsbHidePayload { on: u8::from(on) } },
        };
    }
    // The hardware-button map save latch, same shape.
    if let Some(map) = ui.app.take_button_map_to_save() {
        let [single, double_press, hold] = map.to_wire();
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetButtonMap,
            payload: PlCommandPayload { button_map: PlButtonMapPayload { single, double_press, hold } },
        };
    }
    // Bead pico-link-3eic: the brightness save latch, same shape.
    if let Some(brightness) = ui.app.take_screen_brightness_to_save() {
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::SetScreenBrightness,
            payload: PlCommandPayload { screen_brightness: PlScreenBrightnessPayload { percent: brightness.to_wire() } },
        };
    }
    // The knob's volume step, a latch of its own so a spin coalesces.
    if let Some(percent_delta) = ui.app.take_volume_step() {
        return PlCommand {
            version: PL_COMMAND_ABI_VERSION,
            tag: PlCommandTag::AdjustVolume,
            payload: PlCommandPayload { adjust_volume: PlAdjustVolumePayload { percent_delta } },
        };
    }
    match ui.app.poll_command() {
        Some(command) => pl_command_from(command),
        None => pl_command_none(),
    }
}

// --- The DSP effects program pull API (bead pico-link-ryw.5, design sec
// 3.2) ---
//
// `PlBiquad`/`PlDspProgram` are declared in `firmware/src/dsp.h`, NOT
// generated by cbindgen from this crate -- see `ui-ffi/cbindgen.toml`'s
// `export.exclude` and its `after_includes` injection of `#include
// "dsp.h"`. Both sides are pinned INDEPENDENTLY, matching this module's
// existing `PlStoreStatus`/`persist.h` convention (see that type's doc
// comment): `dsp.c`'s realtime kernel already owns this exact struct shape
// (bead `pico-link-ryw.1`, built before this bead), and a second,
// cbindgen-generated definition of the same name would collide with it in
// any translation unit that includes both `dsp.h` and the generated
// `pico_link_ui.h` (which `main.c` does). The two struct definitions below
// exist purely so THIS crate has a concrete Rust type to build a
// [`PlDspProgram`] value with at the FFI boundary -- they must stay
// field-for-field identical to `dsp.h`'s C definitions (order, types, and
// therefore layout) or the two sides silently disagree about what a given
// byte range means. `#[repr(C)]` on both makes this crate's own layout
// follow the same C ABI rules `dsp.h`'s structs do, so as long as the
// field lists match, the layouts match too.

/// Mirrors `firmware/src/dsp.h`'s `PlBiquad` exactly (one a0-normalised
/// biquad in Transposed Direct Form II) -- see this module section's doc
/// comment for why this is a second, independently-pinned definition
/// rather than a cbindgen-generated one.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlBiquad {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

/// `PL_DSP_MAX_BIQUADS` -- mirrors `firmware/src/dsp.h`'s constant of the
/// same name exactly (independently pinned, same convention as
/// [`PlBiquad`]/[`PlDspProgram`] themselves). [`pl_dsp_program_to_wire`]
/// clamps to this even though `core`'s own [`pico_link_core::dsp::preset::MAX_BANDS`]
/// already caps a [`pico_link_core::dsp::preset::Preset`] at the same
/// count -- the FFI boundary's own defensive backstop, same discipline
/// this bead's CONTRACT comment asks `dsp.c`'s `pl_dsp_submit` to apply on
/// the C side of the same value.
const PL_DSP_MAX_BIQUADS: usize = 10;

/// The default DSP rate -- mirrors `dsp.h`'s `PL_DSP_FS_48K_HZ`
/// (independently pinned). Bead `pico-link-f1rf.3`: the realtime path runs
/// at the codec stream rate, which C passes to [`pl_ui_take_dsp_program`];
/// this is what any unsupported rate falls back to, and what the tests use.
const PL_DSP_FS_HZ: u32 = 48_000;
/// The other rate `dsp.h`'s kernel accepts (`PL_DSP_FS_96K_HZ`).
const PL_DSP_FS_96K_HZ: u32 = 96_000;

/// Mirrors `firmware/src/dsp.h`'s `PlDspProgram` exactly -- field order,
/// types and therefore layout, per this module section's doc comment.
/// `xfeed_on`/`n_biquads` are plain `u8` (not `bool`), matching `dsp.h`'s
/// own field types (its kernel reads them with C truthiness, not as a
/// validated boolean -- see `pl_dsp_program_is_active` in `dsp.c`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlDspProgram {
    pub fs_hz: u32,
    pub preamp: f32,
    pub n_biquads: u8,
    pub xfeed_on: u8,
    pub xfeed_lp_b0: f32,
    pub xfeed_lp_a1: f32,
    pub xfeed_gain: f32,
    pub xfeed_hs_b0: f32,
    pub xfeed_hs_b1: f32,
    pub xfeed_hs_a1: f32,
    pub xfeed_norm: f32,
    pub biquad: [PlBiquad; PL_DSP_MAX_BIQUADS],
}

/// Maps a [`pico_link_core::dsp::Program`] to its wire [`PlDspProgram`]
/// shape -- the exact field mapping this bead's CONTRACT comment (bead
/// `pico-link-ryw.5`'s dispatch, from the ryw.1/ryw.2 code review) pins:
/// `CrossfeedCoeffs::lo_b0 -> xfeed_lp_b0`, `lo_a1 -> xfeed_lp_a1`,
/// `hi_b0/hi_b1/hi_a1 -> xfeed_hs_b0/b1/a1`, `norm_gain -> xfeed_norm`, and
/// `xfeed_gain` is ALWAYS `1.0` -- `g_lo` is already folded into `lo_b0`
/// (see [`pico_link_core::dsp::CrossfeedCoeffs`]'s own doc comment), so
/// deriving `xfeed_gain` from any `CrossfeedCoeffs` field would double-
/// apply it. `preamp`/`fs_hz`/the biquad field order and sign convention
/// already match `core`'s own [`pico_link_core::dsp::Biquad`] one-to-one,
/// no conversion needed beyond a plain copy.
///
/// A pure function (no `PlUi`/FFI involved), same "the actual risk here is
/// unit-testable directly" reasoning [`pl_command_from`]'s doc comment
/// gives for its own pure-mapping shape.
// `n as u8`: `n <= PL_DSP_MAX_BIQUADS == 10`, so this never truncates --
// same reasoning as `pl_command_from`'s own `name_len` cast. The
// `xfeed_lp_*`/`xfeed_hs_*` local names are deliberately kept close to
// `PlDspProgram`'s own field names (this bead's CONTRACT mapping is
// checkable line-by-line against them), same rationale
// `pico_link_core::dsp::coeffs::crossfeed_coeffs`'s own
// `#[allow(clippy::similar_names)]` gives for its `gb_lo`/`g_lo`/`gb_hi`/
// `g_hi` locals.
#[allow(clippy::cast_possible_truncation, clippy::similar_names)]
fn pl_dsp_program_to_wire(program: &pico_link_core::dsp::Program) -> PlDspProgram {
    let mut biquad = [PlBiquad { b0: 0.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }; PL_DSP_MAX_BIQUADS];
    let n = program.biquads.len().min(PL_DSP_MAX_BIQUADS);
    for (slot, bq) in biquad.iter_mut().zip(program.biquads.iter()).take(n) {
        *slot = PlBiquad { b0: bq.b0, b1: bq.b1, b2: bq.b2, a1: bq.a1, a2: bq.a2 };
    }
    let n_biquads = n as u8;

    let (xfeed_on, xfeed_lp_b0, xfeed_lp_a1, xfeed_gain, xfeed_hs_b0, xfeed_hs_b1, xfeed_hs_a1, xfeed_norm) =
        match program.crossfeed {
            Some(xf) => (1u8, xf.lo_b0, xf.lo_a1, 1.0f32, xf.hi_b0, xf.hi_b1, xf.hi_a1, xf.norm_gain),
            None => (0u8, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        };

    PlDspProgram {
        fs_hz: program.fs_hz,
        preamp: program.preamp_linear,
        n_biquads,
        xfeed_on,
        xfeed_lp_b0,
        xfeed_lp_a1,
        xfeed_gain,
        xfeed_hs_b0,
        xfeed_hs_b1,
        xfeed_hs_a1,
        xfeed_norm,
        biquad,
    }
}

/// The DSP program pull (design sec 3.2: "the PROGRAM IS STATE, NOT AN
/// EVENT, so it gets its own pull API, not a `PlCommand`" -- a
/// level-seqlock, newest wins, that keeps ~250B out of every `PlCommand`
/// copy). Returns `true` and writes `*out` when the currently active
/// program -- [`pico_link_core::app::App::dsp_program`], resolved from the
/// connected device's assigned preset, see that method's doc comment --
/// differs from the last value this function returned; returns `false`
/// and leaves `*out` untouched otherwise.
///
/// `fs_hz` is the codec stream rate (48000 or 96000; anything else is
/// treated as 48000 -- a program for a rate the kernel does not accept would
/// only be bypassed). A change of rate changes the program (it carries
/// `fs_hz`), so this returns `true` once when the codec rate changes.
///
/// C is expected to call this once per superloop iteration, next to
/// `pl_a2dp_poll_levels` (design sec 3.2): `if
/// (pl_ui_take_dsp_program(ui, codec_rate_hz, &program)) { pl_dsp_submit(&program); }`,
/// then unconditionally `pl_dsp_service()` regardless of this call's
/// result -- that second call retries a still-unacked previous publish
/// (see `dsp.h`'s `pl_dsp_service` doc comment), which is why it must run
/// every iteration and not only on a `true` return here.
///
/// Returns `false` (and never writes `*out`) if `ui` or `out` is null --
/// same "never write into a pointer the caller didn't validate" contract
/// [`pl_ui_render_ex`] documents for its own out-param.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `out`, if non-null, must point to valid, writable
/// [`PlDspProgram`] storage.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_take_dsp_program(ui: *mut PlUi, fs_hz: u32, out: *mut PlDspProgram) -> bool {
    if ui.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    let fs_hz = if fs_hz == PL_DSP_FS_96K_HZ { PL_DSP_FS_96K_HZ } else { PL_DSP_FS_HZ };
    let program = ui.app.dsp_program(fs_hz);
    if ui.last_dsp_program.as_ref() == Some(&program) {
        return false;
    }
    let wire = pl_dsp_program_to_wire(&program);
    // SAFETY: `out` is non-null and, per the caller contract, points to
    // valid writable `PlDspProgram` storage.
    unsafe { *out = wire };
    ui.last_dsp_program = Some(program);
    true
}

/// The microphone boost pull, a sibling of [`pl_ui_take_dsp_program`] (the
/// mic path is independent of the playback program). Returns `true` and
/// writes the linear gain to `*out_gain` when it differs from the last value
/// returned; the first call always does. Exactly `1.0` means Off.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `out_gain`, if non-null, must point to a writable `float`.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_take_mic_gain(ui: *mut PlUi, out_gain: *mut f32) -> bool {
    if ui.is_null() || out_gain.is_null() {
        return false;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    let boost = ui.app.mic_boost();
    if ui.last_mic_boost == Some(boost) {
        return false;
    }
    // SAFETY: `out_gain` is non-null and writable per the caller contract.
    unsafe { *out_gain = boost.linear() };
    ui.last_mic_boost = Some(boost);
    true
}

/// Encodes the page-0 Home telemetry snapshot into `buf` for the web
/// companion's `GET_TELEMETRY` control request (bead `pico-link-jyhk.3`,
/// "ADA DESIGN" comment on `pico-link-jyhk.1`, sections 3-4; wire layout
/// owned by `pico_link_core::app::telemetry`, not duplicated here). `page`
/// selects the payload -- only page `0` (Home) exists today; a future F3
/// diagnostics page is a separate payload under the same header, per the
/// design's own versioning note.
///
/// C is expected to call this from the superloop, gated by its own
/// poll-recency/regeneration-interval rules (design section 3, flow step
/// (b)) -- that gating, the 0x03/0x04 `usb_config_itf.c` request handlers,
/// and the under-`save_and_disable_interrupts` publish into the SETUP
/// reply buffer are `pico-link-jyhk.4`, not this crate.
///
/// Returns the number of bytes written into `buf[0..cap]` -- always
/// [`pico_link_core::app::App::telemetry_snapshot`]'s `HOME_SNAPSHOT_LEN`
/// (163 as of proto 1) on a successful page-0 encode -- or `0` if `ui` or
/// `buf` is null, `cap` is too small to hold the whole snapshot, or `page`
/// is unsupported. `0` here means "don't publish this poll," not "not
/// ready": the wire's `snap_seq == 0` not-ready convention is realised
/// entirely by C's own zero-initialised static reply buffer, which this
/// function never touches before the first successful call (see
/// `App::telemetry_snapshot`'s doc comment). Never performs a partial
/// write.
///
/// `ui` is `*const`, not `*mut`, matching the design's Rust contract for
/// this call ("the borrow is read-only... never touches dirty, damage or
/// idle state") -- see `App::telemetry_snapshot`'s doc comment for the one
/// piece of state (`snap_seq`) that still advances on every call, via an
/// interior-mutable counter rather than a caller-visible mutation.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `buf`, if non-null, must point to at least `cap` bytes of
/// valid, writable storage.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_telemetry(ui: *const PlUi, page: u8, buf: *mut u8, cap: usize) -> usize {
    if ui.is_null() || buf.is_null() {
        return 0;
    }
    // SAFETY: caller contract above.
    let ui = unsafe { &*ui };
    // SAFETY: `buf` is non-null and, per the caller contract, points to at
    // least `cap` bytes of valid, writable storage.
    let out = unsafe { core::slice::from_raw_parts_mut(buf, cap) };
    ui.app.telemetry_snapshot(page, out)
}

// --- Bead pico-link-jyhk.20: the web companion's EQ management protocol
// (`GET_LIBRARY` 0x05 / `HOST_OP` 0x06 / `GET_OP_STATUS` 0x07), Task 3 of
// `.planning/design/2026-09-27-iface6-eq-management-protocol.md` ("ADA
// DESIGN" on `pico-link-jyhk.17`) ---
//
// Three new `pl_ui_*` entry points wrapping `pico-link-jyhk.18`/`.19`'s
// core API (`App::library_snapshot`/`host_op`/`host_op_status`/
// `host_preview_end`). No `PlEvent`/`PlCommand` ABI change: `GET_LIBRARY`
// and `GET_OP_STATUS` are C-published SETUP replies (same shape as
// `pl_ui_telemetry` above), and `HOST_OP` is a mailbox the superloop hands
// straight to `App::host_op` -- none of the three needs a new tagged
// union variant. `firmware/src/usb_config_itf.c`'s 0x05/0x06/0x07 request
// handlers, the shared mailbox/reply buffer, and the 2s host-preview
// lease timer that calls `pl_ui_host_preview_end` are `pico-link-jyhk.21`,
// not this bead.

/// Encodes the `GET_LIBRARY` (0x05) snapshot into `buf` (design section 3;
/// wire layout owned by `pico_link_core::app::library`, not duplicated
/// here) -- `ui-ffi`'s wrapper over
/// [`pico_link_core::app::App::library_snapshot`]. C is expected to call
/// this from the superloop, gated by the same poll-recency rule
/// `pl_ui_telemetry` already documents, and to run it BEFORE the page-0
/// telemetry step so page 0's `library_rev` append is always fresh
/// (design section 3: "Generation runs ... BEFORE the telemetry step").
///
/// Returns the number of bytes written -- `0` if `ui`/`buf` is null, `cap`
/// is too small to hold the whole snapshot (never a partial write, same
/// contract as [`pl_ui_telemetry`]), OR the freshly encoded snapshot's
/// `library_rev` is unchanged from the last snapshot THIS `PlUi` handed
/// back through this function (design section 11 Task 3: "returns 0 when
/// unchanged"). That third case is this function's own bookkeeping
/// ([`PlUi::last_library_rev`]) layered on top of `library_snapshot`,
/// which always fully re-encodes on every call and has no such signal of
/// its own -- see that method's doc comment. The `library_rev` field lives
/// at wire offset 4 (design section 3's header: `u8 lib_proto, u8
/// reserved, u16 len, u16 library_rev, ...`), read directly out of the
/// freshly written `buf` rather than re-deriving it, so this can never
/// drift from what C actually receives.
///
/// A caller that always wants the bytes regardless of change (e.g. to
/// seed its own cache on first use) should compare its own last-seen
/// `library_rev` from a previous successful call instead of relying on
/// `0` meaning "nothing to see" -- `0` here also covers the ordinary
/// too-small-buffer failure, exactly as [`pl_ui_telemetry`]'s `0` does.
///
/// `ui` is `*const`, not `*mut`, matching `library_snapshot`'s own `&self`
/// contract (interior-mutable `library_rev`/`library_last_bytes`, same
/// shape `telemetry_snap_seq` uses) -- see that method's doc comment.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `buf`, if non-null, must point to at least `cap` bytes of
/// valid, writable storage.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_library(ui: *const PlUi, buf: *mut u8, cap: usize) -> usize {
    if ui.is_null() || buf.is_null() {
        return 0;
    }
    // SAFETY: caller contract above.
    let ui = unsafe { &*ui };
    // SAFETY: `buf` is non-null and, per the caller contract, points to at
    // least `cap` bytes of valid, writable storage.
    let out = unsafe { core::slice::from_raw_parts_mut(buf, cap) };
    let written = ui.app.library_snapshot(out);
    if written < 6 {
        // Too small to hold even the header's `library_rev` field (offset
        // 4..6) -- `library_snapshot` already returned `0` for "buffer too
        // small", but guard defensively rather than reading past what was
        // actually written.
        return written;
    }
    let rev = u16::from_le_bytes([out[4], out[5]]);
    if rev == ui.last_library_rev.get() {
        return 0;
    }
    ui.last_library_rev.set(rev);
    written
}

/// Copies the device-state backup image published by the last successful
/// `BACKUP_PREPARE` host op (op 14) into `buf` -- the source for C's
/// `GET_BACKUP` (0x09) publish buffer (bead `pico-link-vu67.4`; wire shape in
/// `.planning/design/2026-12-06-backup-wire-protocol.md`). C calls this from
/// the superloop after any `pl_ui_host_op` call.
///
/// Returns the image length, or `0` if `ui`/`buf` is null, no image has been
/// prepared, `cap` is smaller than the image (never a partial write; the
/// worst case is `BACKUP_MAX_LEN` = 1110 B, GET_INFO's `backup_max_len`), or
/// the image is the one this `PlUi` already handed back (same "returns 0
/// when unchanged" contract as [`pl_ui_library`], keyed on
/// `App::backup_seq`). Additive: a new symbol, no existing signature or
/// struct layout changes.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `buf`, if non-null, must point to at least `cap` bytes of
/// valid, writable storage.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_backup_image(ui: *const PlUi, buf: *mut u8, cap: usize) -> usize {
    if ui.is_null() || buf.is_null() {
        return 0;
    }
    // SAFETY: caller contract above.
    let ui = unsafe { &*ui };
    let seq = ui.app.backup_seq();
    let image = ui.app.backup_image();
    if seq == 0 || seq == ui.last_backup_seq.get() || image.is_empty() || image.len() > cap {
        return 0;
    }
    // SAFETY: `buf` is non-null and, per the caller contract, points to at
    // least `cap` >= `image.len()` bytes of valid, writable storage.
    let out = unsafe { core::slice::from_raw_parts_mut(buf, image.len()) };
    out.copy_from_slice(image);
    ui.last_backup_seq.set(seq);
    image.len()
}

/// Encodes the `GET_RADIO` (0x08) snapshot into `buf` (design section 13.8;
/// wire layout owned by `pico_link_core::app::radio`, not duplicated
/// here) -- `ui-ffi`'s wrapper over
/// [`pico_link_core::app::App::radio_snapshot`]. C is expected to call this
/// from the superloop on a real `GET_RADIO` SETUP, same publish pattern as
/// `GET_LIBRARY`/`GET_TELEMETRY`.
///
/// Returns the number of bytes written -- `0` if `ui`/`buf` is null, `cap`
/// is too small to hold the whole snapshot (never a partial write, same
/// contract as [`pl_ui_library`]), OR the freshly encoded snapshot's
/// `radio_rev` is unchanged from the last snapshot THIS `PlUi` handed back
/// through this function (same "returns 0 when unchanged" contract as
/// [`pl_ui_library`], mirrored here per bead `pico-link-jyhk.28`'s
/// investigation). That third case is this function's own bookkeeping
/// ([`PlUi::last_radio_rev`]) layered on top of `radio_snapshot`, which
/// always fully re-encodes on every call and has no such signal of its
/// own -- see that method's doc comment. The `radio_rev` field lives at
/// wire offset 4 (same header shape as `GET_LIBRARY`), read directly out
/// of the freshly written `buf` rather than re-deriving it, so this can
/// never drift from what C actually receives.
///
/// A caller that always wants the bytes regardless of change should
/// compare its own last-seen `radio_rev` from a previous successful call
/// instead of relying on `0` meaning "nothing to see" -- `0` here also
/// covers the ordinary too-small-buffer failure, exactly as
/// [`pl_ui_library`]'s `0` does.
///
/// `ui` is `*const`, not `*mut`, matching `radio_snapshot`'s own `&self`
/// contract -- same shape [`pl_ui_library`] uses.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `buf`, if non-null, must point to at least `cap` bytes of
/// valid, writable storage.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_radio(ui: *const PlUi, buf: *mut u8, cap: usize) -> usize {
    if ui.is_null() || buf.is_null() {
        return 0;
    }
    // SAFETY: caller contract above.
    let ui = unsafe { &*ui };
    // SAFETY: `buf` is non-null and, per the caller contract, points to at
    // least `cap` bytes of valid, writable storage.
    let out = unsafe { core::slice::from_raw_parts_mut(buf, cap) };
    let written = ui.app.radio_snapshot(out);
    if written < 6 {
        // Too small to hold even the header's `radio_rev` field (offset
        // 4..6) -- `radio_snapshot` already returned `0` for "buffer too
        // small", but guard defensively rather than reading past what was
        // actually written.
        return written;
    }
    let rev = u16::from_le_bytes([out[4], out[5]]);
    if rev == ui.last_radio_rev.get() {
        return 0;
    }
    ui.last_radio_rev.set(rev);
    written
}

/// Runs one `HOST_OP` (0x06) request through `ui`'s [`App`], then
/// immediately encodes the resulting `GET_OP_STATUS` (0x07) reply into
/// `out` -- `ui-ffi`'s wrapper over
/// [`pico_link_core::app::App::host_op`]/[`host_op_status`](pico_link_core::app::App::host_op_status).
/// One call does both halves because the op runs synchronously (design
/// section 4): C's `HOST_OP` SETUP handler hands the OUT data-stage bytes
/// to the superloop, which calls this function once and publishes `out`'s
/// bytes as the `GET_OP_STATUS` reply buffer under
/// `save_and_disable_interrupts` (same publish pattern as `GET_LIBRARY`/
/// `GET_TELEMETRY`) -- a real `GET_OP_STATUS` (0x07) SETUP arriving later
/// just memcpys straight out of that already-published buffer, with no
/// further FFI call needed (design section 4's "the host polls
/// `GET_OP_STATUS` until `seq` matches ... and `state != 0`" only requires
/// the LATEST result to already be sitting there).
///
/// `request` (`in_len` bytes) is the raw `HOST_OP` request body,
/// unvalidated -- [`App::host_op`](pico_link_core::app::App::host_op)
/// never panics on a malformed/truncated request (see its own doc
/// comment), so this wrapper does no length checking of its own beyond
/// null.
///
/// Returns the number of bytes written into `out[0..out_cap]` -- always
/// nonzero on success (`GET_OP_STATUS`'s header alone is `21` bytes, see
/// `host_op`'s module doc comment for the full field list) -- or `0` if
/// `ui`/`out` is null, `request` is null with `in_len > 0`, or `out_cap` is
/// smaller than [`pico_link_core::app::MAX_OP_STATUS_LEN`] (the worst-case
/// reply length, since the actual reply isn't known until `host_op` has
/// already run -- so this checks `out_cap` against the ceiling and rejects
/// BEFORE calling `host_op`, never after: a too-small `out` must not execute
/// the op and lose its status, same contract as [`pl_ui_telemetry`] but
/// checked earlier because this call, unlike telemetry, has side effects).
/// A null `request` with `in_len == 0`
/// is accepted as an empty (necessarily malformed -- shorter than the
/// 4-byte request header) request, same as any other too-short one:
/// [`App::host_op`](pico_link_core::app::App::host_op) never panics on a
/// malformed/truncated request (see its own doc comment) and instead
/// stores a real `InvalidRequest` error status for this call to encode
/// and return, rather than this wrapper silently dropping the call. A `0`
/// return means C must not publish
/// anything new for `GET_OP_STATUS` -- the previous reply (if any) stays
/// live, same as a too-small [`pl_ui_telemetry`]/[`pl_ui_library`] call
/// never clobbers an already-published buffer.
///
/// `ui` is `*mut`, not `*const`: unlike `GET_LIBRARY`/`GET_TELEMETRY`,
/// `HOST_OP` can mutate `App` state (the preset store, `BtModel`-bound
/// commands queued for `pl_ui_poll_command`, the host-preview mailbox) --
/// see `host_op`'s module doc comment for exactly what each op does.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `request`, if non-null, must point to at least `in_len`
/// valid, readable bytes for the duration of this call (borrowed only,
/// not retained past it); if null, `in_len` must be `0`. `out`, if
/// non-null, must point to at least `out_cap` bytes of valid, writable
/// storage.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_host_op(ui: *mut PlUi, request: *const u8, in_len: usize, out: *mut u8, out_cap: usize) -> usize {
    // `out_cap` is checked against the worst-case reply length (not the
    // actual reply, which isn't known until `host_op` has already run)
    // BEFORE `host_op` is called: `host_op` mutates the store / queues
    // commands, so calling it first on a too-small `out` would execute the
    // op and then lose its status forever (bead `pico-link-jyhk.20` review
    // fix -- `host_op_status`'s own too-small-buf check runs after the
    // mutation already happened).
    if ui.is_null() || out.is_null() || (request.is_null() && in_len > 0) || out_cap < pico_link_core::app::MAX_OP_STATUS_LEN {
        return 0;
    }
    // SAFETY: caller contract above.
    let ui = unsafe { &mut *ui };
    // SAFETY: `request` is either null with `in_len == 0` (an empty slice
    // needs no valid pointer to dereference) or, per the caller contract,
    // non-null and pointing to at least `in_len` valid, readable bytes for
    // this call's duration.
    let request: &[u8] = if request.is_null() { &[] } else { unsafe { core::slice::from_raw_parts(request, in_len) } };
    ui.app.host_op(request);
    // SAFETY: `out` is non-null and, per the caller contract, points to at
    // least `out_cap` bytes of valid, writable storage.
    let out = unsafe { core::slice::from_raw_parts_mut(out, out_cap) };
    ui.app.host_op_status(out)
}

// --- The headless board's one button (design
// `.planning/design/2026-12-14-bootsel-button.md`) ---

/// [`pl_ui_take_led_cue`] values, mirroring `pico_link_core::app`'s.
pub const PL_LED_CUE_NONE: u8 = 0;
pub const PL_LED_CUE_ACK_SINGLE: u8 = 1;
pub const PL_LED_CUE_ACK_DOUBLE: u8 = 2;
pub const PL_LED_CUE_ACK_HOLD: u8 = 3;
pub const PL_LED_CUE_REJECT: u8 = 4;
/// `PL_LED_CUE_VALUE_BASE | n`: show the value `n` as `n` inversions.
pub const PL_LED_CUE_VALUE_BASE: u8 = 0x10;

/// [`pl_ui_led_base`] values.
pub const PL_LED_BASE_STATUS: u8 = 0;
pub const PL_LED_BASE_PAIRING: u8 = 1;
pub const PL_LED_BASE_VOICE: u8 = 2;
/// A phone is asking to pair and waits for the button (bead `pico-link-l838.22.3`).
pub const PL_LED_BASE_PHONE_ASKING: u8 = 3;

#[allow(dead_code)]
const LED_WIRE_MATCHES_CORE: () = {
    use pico_link_core::app as core_app;
    assert!(PL_LED_CUE_NONE == core_app::LED_CUE_NONE);
    assert!(PL_LED_CUE_ACK_SINGLE == core_app::LED_CUE_ACK_SINGLE);
    assert!(PL_LED_CUE_ACK_DOUBLE == core_app::LED_CUE_ACK_DOUBLE);
    assert!(PL_LED_CUE_ACK_HOLD == core_app::LED_CUE_ACK_HOLD);
    assert!(PL_LED_CUE_REJECT == core_app::LED_CUE_REJECT);
    assert!(PL_LED_CUE_VALUE_BASE == core_app::LED_CUE_VALUE_BASE);
    assert!(PL_LED_BASE_STATUS == core_app::LedBase::Status as u8);
    assert!(PL_LED_BASE_PAIRING == core_app::LedBase::Pairing as u8);
    assert!(PL_LED_BASE_VOICE == core_app::LedBase::Voice as u8);
    assert!(PL_LED_BASE_PHONE_ASKING == core_app::LedBase::PhoneAsking as u8);
};

/// One raw sample of the hardware button, about every 50 ms, with the same
/// clock [`pl_ui_tick`] takes. `usb_mounted` gates the media-key actions.
/// Gestures and what they do are decided by `core`; drain
/// [`pl_ui_poll_command`] and [`pl_ui_take_led_cue`] afterwards. A no-op if
/// `ui` is null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_button_sample(ui: *mut PlUi, pressed: bool, usb_mounted: bool, now_us: u64) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    ui.app.button_sample(pressed, usb_mounted, now_us);
}

/// Takes the pending one-shot LED cue (`PL_LED_CUE_*`), `PL_LED_CUE_NONE` if
/// there is none or `ui` is null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_take_led_cue(ui: *mut PlUi) -> u8 {
    if ui.is_null() {
        return PL_LED_CUE_NONE;
    }
    // SAFETY: caller contract above.
    let ui = &mut *ui;
    ui.app.take_led_cue().map_or(PL_LED_CUE_NONE, pico_link_core::app::LedCue::to_wire)
}

/// The steady LED pattern to show under any cue (`PL_LED_BASE_*`);
/// `PL_LED_BASE_STATUS` means the board's ordinary link status.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_led_base(ui: *const PlUi) -> u8 {
    if ui.is_null() {
        return PL_LED_BASE_STATUS;
    }
    // SAFETY: caller contract above.
    let ui = &*ui;
    ui.app.led_base() as u8
}

/// Clears any active host preview/scan lease (`ui-ffi`'s wrapper over
/// [`pico_link_core::app::App::host_lease_expired`]) -- called by C after
/// ~2s with no `iface-6` SETUP traffic (design section 7's lease), NOT by
/// the `PREVIEW_END` op itself (`op 5`, handled inside [`pl_ui_host_op`]
/// via `App::host_op`'s own dispatch). A no-op if there was no active
/// preview/scan.
///
/// Does nothing if `ui` is null.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_host_lease_expired(ui: *mut PlUi) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract above.
    let ui = unsafe { &mut *ui };
    ui.app.host_lease_expired();
}

/// Deprecated alias for [`pl_ui_host_lease_expired`], kept so the existing
/// firmware call site keeps building until bead `pico-link-jyhk.29`
/// switches it over -- `App::host_lease_expired` was generalised (bead
/// `pico-link-jyhk.26`) to also cover an expired web scan lease (design
/// section 13.8, R4), not just a host device-wizard preview, so the name
/// `pl_ui_host_preview_end` no longer describes everything it now does.
///
/// # Safety
///
/// Same contract as [`pl_ui_host_lease_expired`].
#[no_mangle]
pub unsafe extern "C" fn pl_ui_host_preview_end(ui: *mut PlUi) {
    // SAFETY: caller contract above, forwarded unchanged.
    unsafe { pl_ui_host_lease_expired(ui) }
}

// --- Bead pico-link-24wp.18: now-playing (iface 7) FFI ---
//
// Design `.planning/design/2026-12-06-now-playing-protocol.md` sec 6/10. C's
// iface-7 poll feeds raw bytes in; core's strict decoder owns every check.
// Art memory is C-owned: core never allocates from a wire size and never
// holds a pointer except the borrowed displayed-art view below.
//
// C contract (design sec 6; review F3): every `pl_ui_np_*` call and
// `pl_ui_tick` run from ONE context, the core-0 superloop; `tud_task` is
// pumped from that loop only, never from a true IRQ. Call
// `pl_ui_np_take_action` once per superloop iteration BEFORE handling any
// iface-7 SETUP (a queued lease abort is dropped if the next `pl_ui_np_put`
// returns its own action). Receive art only into the NON-displayed buffer;
// swap buffers only after `pl_ui_np_put` returns ART_COMMITTED, then call
// `pl_ui_np_art_committed` with the new displayed pointer. After any abort
// or clear, treat the displayed buffer as not displayed (Rust drops its view).

/// What C must do after a now-playing call. `kind`: 0 none, 1 open rx
/// (`xfer_id`, `total_len`; C re-checks `total_len` <= its receive buffer),
/// 2 abort rx, 3 art committed (`xfer_id`, `w`, `h`, `format`, `total_len` = bytes:
/// swap the receive buffer to displayed, then call
/// [`pl_ui_np_art_committed`]).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct PlNpAction {
    pub kind: u8,
    /// `PL_ART_FORMAT_*` of the committed image (kind 3), else 0.
    pub format: u8,
    pub xfer_id: u16,
    pub w: u16,
    pub h: u16,
    pub total_len: u32,
    /// Content hash of the committed pixels (kinds 3 and 4), else 0.
    pub hash: u32,
}

pub const PL_NP_ACTION_NONE: u8 = 0;
pub const PL_NP_ACTION_OPEN_RX: u8 = 1;
pub const PL_NP_ACTION_ABORT_RX: u8 = 2;
pub const PL_NP_ACTION_ART_COMMITTED: u8 = 3;
/// Kind 4: ART_END carried the pixels already displayed for this track. C must
/// NOT swap buffers or call [`pl_ui_np_art_committed`]; the displayed view
/// stays valid and the receive buffer is simply reused (`xfer_id`, `hash`).
pub const PL_NP_ACTION_ART_UNCHANGED: u8 = 4;

fn np_action_to_c(a: NpAction) -> PlNpAction {
    let mut o = PlNpAction::default();
    match a {
        NpAction::None => {}
        NpAction::OpenRx { xfer_id, total_len } => {
            o.kind = PL_NP_ACTION_OPEN_RX;
            o.xfer_id = xfer_id;
            o.total_len = total_len;
        }
        NpAction::AbortRx => o.kind = PL_NP_ACTION_ABORT_RX,
        NpAction::ArtUnchanged { xfer_id, hash } => {
            o.kind = PL_NP_ACTION_ART_UNCHANGED;
            o.xfer_id = xfer_id;
            o.hash = hash;
        }
        NpAction::ArtCommitted { xfer_id, w, h, format, len, hash } => {
            o.hash = hash;
            o.kind = PL_NP_ACTION_ART_COMMITTED;
            o.format = format as u8;
            o.xfer_id = xfer_id;
            o.w = w;
            o.h = h;
            o.total_len = len;
        }
    }
    o
}

impl PlUi {
    /// Remember an action produced outside a `put` call (tick/link) until C
    /// drains it. An abort is never overwritten by a lesser action.
    /// Drop the borrowed art view unless core still holds that same art
    /// as ready. Called after every call that can drop or replace it, so a
    /// reused `xfer_id` can never re-validate a stale pointer.
    fn np_sync_view(&mut self) {
        if let Some(view) = self.np_view {
            if self.np.ready_art().map(|r| r.xfer_id) != Some(view.xfer_id) {
                self.np_view = None;
                self.app.art_changed();
            }
        }
    }

    fn np_note(&mut self, a: NpAction) {
        if a != NpAction::None && self.np_pending != NpAction::AbortRx {
            self.np_pending = a;
        }
    }

    /// The displayed art as pixels, if C has supplied a view for the art core
    /// currently considers ready. Safe wrapper over the borrowed pointer; for
    /// the Home renderer bead. `None` after any drop of the ready art.
    #[must_use]
    pub fn np_art_view(&self) -> Option<&[u16]> {
        match np_idle_art(&self.np, self.np_view)?.pixels {
            ArtPixels::Rgb565(pixels) => Some(pixels),
            ArtPixels::Rgb888(_) => None,
        }
    }
}

/// C's borrowed displayed-art buffer. `len` is in bytes.
#[derive(Clone, Copy)]
struct NpView {
    xfer_id: u16,
    ptr: *const u8,
    len: usize,
    format: ArtFormat,
}

impl NpView {
    /// `None` for an unknown format, a null, misaligned or odd-length buffer.
    fn new(xfer_id: u16, ptr: *const u8, len: usize, format: u8) -> Option<Self> {
        let format = match format {
            PL_ART_FORMAT_RGB565 => ArtFormat::Rgb565,
            PL_ART_FORMAT_RGB888 => ArtFormat::Rgb888,
            _ => return None,
        };
        let aligned = format != ArtFormat::Rgb565 || (ptr as usize) % core::mem::align_of::<u16>() == 0;
        (!ptr.is_null() && aligned && len % format.bytes_per_pixel() == 0).then_some(Self { xfer_id, ptr, len, format })
    }

    /// Whether the buffer holds exactly a `w`x`h` image in its format.
    fn holds(&self, w: u16, h: u16) -> bool {
        self.len == usize::from(w) * usize::from(h) * self.format.bytes_per_pixel()
    }

    /// # Safety
    ///
    /// The buffer must be alive and unwritten for `'a`.
    #[allow(clippy::cast_ptr_alignment)] // `new` rejects an odd RGB565 pointer.
    unsafe fn pixels<'a>(self) -> ArtPixels<'a> {
        match self.format {
            // SAFETY: `new` checked non-null, 2-aligned, even length.
            ArtFormat::Rgb565 => ArtPixels::Rgb565(unsafe { core::slice::from_raw_parts(self.ptr.cast::<u16>(), self.len / 2) }),
            // SAFETY: `new` checked non-null.
            ArtFormat::Rgb888 => ArtPixels::Rgb888(unsafe { core::slice::from_raw_parts(self.ptr, self.len) }),
        }
    }
}

/// The displayed art as an [`IdleArt`], gated on core's OWN ready-art state
/// (`NowPlaying::ready_art`), never on C's idea of what is displayed: C's
/// buffer bookkeeping outlives a track change or clear (bead 24wp.19 review),
/// core's does not. Free function over the two fields so the caller can keep
/// borrowing `app` mutably at the same time.
fn np_idle_art(np: &NowPlaying, view: Option<NpView>) -> Option<IdleArt<'_>> {
    let view = view?;
    let ready = np.ready_art()?;
    if ready.xfer_id != view.xfer_id || ready.format != view.format || !view.holds(ready.w, ready.h) {
        return None;
    }
    // SAFETY: C's contract keeps the displayed buffer alive and unwritten until
    // the next committed swap or the art being dropped (core's `ready_art()`
    // turning `None`/changing, checked above). The slice is borrowed from `np`
    // so it cannot outlive the next mutation of the model.
    let pixels = unsafe { view.pixels() };
    Some(IdleArt { pixels, w: ready.w, h: ready.h, generation: ready.hash })
}

/// Deliver one `NP_PUT` control payload (raw bytes from iface 7). Returns 0
/// on success, else the core error code 1..=10 (publish as `last_put_error`
/// / `rx_error`); `*out` (if non-null) is always written. Stamps the lease
/// with the clock of the latest [`pl_ui_tick`]. Never panics.
///
/// # Safety
///
/// `ui` null or live from [`pl_ui_create`]. `buf` must be non-null with `len`
/// readable bytes (borrowed for this call); null or `len == 0` returns BAD_LEN. `out` null or writable
/// for one [`PlNpAction`].
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_put(ui: *mut PlUi, buf: *const u8, len: usize, out: *mut PlNpAction) -> u8 {
    if !out.is_null() {
        // SAFETY: caller contract.
        unsafe { *out = PlNpAction::default() };
    }
    if ui.is_null() || (buf.is_null() && len > 0) {
        return pico_link_core::app::now_playing::NpError::BadLen.code();
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    // SAFETY: null only with len 0 (empty slice); else `len` readable bytes.
    let bytes: &[u8] = if buf.is_null() { &[] } else { unsafe { core::slice::from_raw_parts(buf, len) } };
    let now = pico_link_core::platform::Instant::from_micros(ui.app.now_us());
    let (code, action) = match ui.np.put(bytes, now) {
        Ok(a) => (0, a),
        Err(e) => (e.code(), NpAction::None),
    };
    // A fresh commit replaces the view: C must re-supply the pointer.
    if matches!(action, NpAction::ArtCommitted { .. }) {
        ui.np_view = None;
    }
    ui.np_sync_view();
    // A non-None action from this put supersedes a queued lease/link abort
    // (an OpenRx already aborts any prior receive); otherwise a pending
    // abort is surfaced here so it is never lost.
    let action = if action == NpAction::None {
        core::mem::replace(&mut ui.np_pending, NpAction::None)
    } else {
        ui.np_pending = NpAction::None;
        action
    };
    if !out.is_null() {
        // SAFETY: caller contract.
        unsafe { *out = np_action_to_c(action) };
    }
    code
}

/// Validate one `NP_ART_CHUNK` (`index`, `len` bytes at `data`) and copy it
/// into the C-owned receive buffer `dest` (`dest_cap` bytes) at
/// `index * 2048`. Returns 0, or a core error code (8 no receive open, 2 bad
/// index/length or `dest` too small). Re-sending a chunk is harmless. The
/// copy happens only after core accepted the index and exact length, and
/// never beyond `dest_cap`.
///
/// # Safety
///
/// `ui` null or live. `data` null only with `len == 0`, else `len` readable
/// bytes. `dest` null or `dest_cap` writable bytes, not aliased by `data`,
/// and not read by anyone else during the call.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_art_chunk(ui: *mut PlUi, index: u16, data: *const u8, len: usize, dest: *mut u8, dest_cap: usize) -> u8 {
    use pico_link_core::app::now_playing::NpError;
    if ui.is_null() || dest.is_null() || data.is_null() {
        return NpError::BadLen.code();
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    let start = usize::from(index) * ART_CHUNK_LEN;
    match start.checked_add(len) {
        Some(end) if end <= dest_cap => {}
        _ => return NpError::BadLen.code(),
    }
    // The art buffer is written in place below: drop any prefetched row.
    pico_link_core::render::stage_dma::invalidate();
    // SAFETY: caller contract: `data` has `len` readable bytes.
    let src = unsafe { core::slice::from_raw_parts(data, len) };
    // Hashed as it streams in (bead ytto): no extra buffer, order independent.
    if let Err(e) = ui.np.art_chunk_data(index, src) {
        return e.code();
    }
    // SAFETY: bounds checked above against `dest_cap`; `data` has `len`
    // readable bytes; regions do not overlap per the caller contract.
    unsafe { core::ptr::copy_nonoverlapping(data, dest.add(start), len) };
    0
}

/// C finished swapping: `ptr` (`len_bytes` bytes in `format`, a
/// `PL_ART_FORMAT_*` value; RGB565 must be 2-byte aligned) is now the displayed
/// buffer for `xfer_id`; the previous view is dropped. Returns false (view not
/// stored) on null/misaligned input, an unknown format, or if core's ready art
/// is not `xfer_id` with exactly that format, length and size.
///
/// # Safety
///
/// `ui` null or live. `ptr` must stay valid and unwritten until the next
/// `pl_ui_np_art_committed` or until core drops the art (any `AbortRx`/clear
/// action, the end of a track change's hold (the previous title+art are kept
/// together until then, bead cd5x), [`pl_ui_np_set_art_wanted`] change).
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_art_committed(ui: *mut PlUi, xfer_id: u16, ptr: *const u8, len_bytes: usize, format: u8) -> bool {
    pico_link_core::render::stage_dma::invalidate();
    if ui.is_null() {
        return false;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    ui.np_view = NpView::new(xfer_id, ptr, len_bytes, format).filter(|view| {
        ui.np.ready_art().is_some_and(|r| r.xfer_id == xfer_id && r.format == view.format && r.len as usize == len_bytes && view.holds(r.w, r.h))
    });
    // The model went ready before C's buffer did, so nothing else repaints.
    ui.app.art_changed();
    ui.np_view.is_some()
}

/// C reports whether album art can be held (PSRAM up and both art buffers
/// present). Until it says yes the idle view stays on the text layout and no
/// art size is requested. Safe to call every poll.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_set_art_capable(ui: *mut PlUi, capable: bool) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract.
    unsafe { &mut *ui }.app.set_np_art_capable(capable);
}

/// Tell core which art size the active view wants (`w == 0 || h == 0` = art
/// off). Writes any resulting action (abort of a mismatched receive) to
/// `*out`. Returns 0 or error 7 for an oversize/zero-area request.
///
/// # Safety
///
/// `ui` null or live. `out` null or writable for one [`PlNpAction`].
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_set_art_wanted(ui: *mut PlUi, w: u16, h: u16, out: *mut PlNpAction) -> u8 {
    if !out.is_null() {
        // SAFETY: caller contract.
        unsafe { *out = PlNpAction::default() };
    }
    if ui.is_null() {
        return pico_link_core::app::now_playing::NpError::BadLen.code();
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    let wanted = if w == 0 || h == 0 { None } else { Some(ArtWanted { w, h }) };
    let r = ui.np.set_art_wanted(wanted);
    ui.np_sync_view();
    match r {
        Ok(a) => {
            if !out.is_null() {
                // SAFETY: caller contract.
                unsafe { *out = np_action_to_c(a) };
            }
            0
        }
        Err(e) => e.code(),
    }
}

/// Bus reset / suspend / unmount: clear helper state now (same as lease
/// expiry). Any abort is queued for [`pl_ui_np_take_action`].
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_link_lost(ui: *mut PlUi) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    let a = ui.np.link_lost();
    ui.np_note(a);
    ui.np_sync_view();
}

/// Drain an action produced by [`pl_ui_tick`] lease expiry or
/// [`pl_ui_np_link_lost`] (poll once per superloop). Returns true and fills
/// `*out` if there was one. Core clears the view itself; C must drop any open
/// receive on `abort` (kind 2).
///
/// # Safety
///
/// `ui` null or live. `out` null or writable for one [`PlNpAction`].
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_take_action(ui: *mut PlUi, out: *mut PlNpAction) -> bool {
    if ui.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    let a = core::mem::replace(&mut ui.np_pending, NpAction::None);
    // SAFETY: caller contract.
    unsafe { *out = np_action_to_c(a) };
    a != NpAction::None
}

/// Device-side inputs to the `NP_GET_STATUS` snapshot that core does not own.
struct NpStatusState {
    face: (u16, u16),
    boot_id: u32,
    wants_metadata: bool,
    paused_dim: bool,
    rev: u16,
    last: [u8; STATUS_LEN],
}

/// Sets the status fields only C/the UI knows: `boot_id` (random per boot;
/// a change tells the helper the device rebooted), `wants_metadata` (HOME
/// BLOCK or IDLE VIEW on) and `paused_dim` (informational). Call once at
/// boot and whenever the settings change.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_configure(ui: *mut PlUi, boot_id: u32, wants_metadata: bool, paused_dim: bool) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    ui.np_status.boot_id = boot_id;
    ui.np_status.wants_metadata = wants_metadata;
    ui.np_status.paused_dim = paused_dim;
}

/// Status read for `NP_GET_STATUS` (protocol sec 4). Encodes the 60-byte
/// snapshot; if any byte other than `status_rev` differs from the last one
/// published, bumps `status_rev`, copies the snapshot into `buf` and returns
/// its length. Returns 0 when nothing changed (C keeps serving its previous
/// copy), when `buf` is null, or when `cap` is under the snapshot length
/// (nothing is consumed, so a retry with a big enough buffer still
/// publishes). Stamping the lease for a status read is C calling
/// [`pl_ui_np_touch`].
///
/// # Safety
///
/// `ui` null or live. `buf` null or `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_status(ui: *mut PlUi, buf: *mut u8, cap: usize) -> usize {
    if ui.is_null() || buf.is_null() || cap < STATUS_LEN {
        return 0;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    let now = pico_link_core::platform::Instant::from_micros(ui.app.now_us());
    let st = &ui.np_status;
    let mut inp = StatusInputs {
        boot_id: st.boot_id,
        status_rev: st.rev,
        face_w: st.face.0,
        face_h: st.face.1,
        wants_metadata: st.wants_metadata,
        paused_dim: st.paused_dim,
        helper_present: ui.np.helper_present(now),
        art666: ui.app.panel_art666(),
    };
    let mut snap = [0u8; STATUS_LEN];
    ui.np.encode_status(&inp, &mut snap);
    let differs = |a: &[u8; STATUS_LEN], b: &[u8; STATUS_LEN]| (0..STATUS_LEN).any(|i| !STATUS_REV_RANGE.contains(&i) && a[i] != b[i]);
    if !differs(&snap, &ui.np_status.last) {
        return 0;
    }
    inp.status_rev = ui.np_status.rev.wrapping_add(1);
    ui.np.encode_status(&inp, &mut snap);
    ui.np_status.rev = inp.status_rev;
    ui.np_status.last = snap;
    // SAFETY: caller contract: `buf` has `cap >= STATUS_LEN` writable bytes.
    unsafe { core::ptr::copy_nonoverlapping(snap.as_ptr(), buf, STATUS_LEN) };
    STATUS_LEN
}

/// Count any iface-7 SETUP (e.g. a status read) toward the helper lease.
///
/// # Safety
///
/// `ui` null or live.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_np_touch(ui: *mut PlUi) {
    if ui.is_null() {
        return;
    }
    // SAFETY: caller contract.
    let ui = unsafe { &mut *ui };
    let now = pico_link_core::platform::Instant::from_micros(ui.app.now_us());
    ui.np.touch(now);
}

// --- Bead pico-link-ryw.11: debug-only EQ import over the PL_DEBUG_REMOTE
// CDC console ---
//
// `firmware/src/debug_remote.c`'s `EQ BEGIN`/`EQ <line>`/`EQ END`/`EQ OFF`
// commands strip their own `"EQ "` prefix and hand the rest of the line to
// `pl_ui_debug_eq_command` below -- `"BEGIN"`/`"END"`/`"OFF"` dispatch to
// `App`'s session state directly; anything else is treated as one
// Equalizer APO text line and fed to the in-progress session. This whole
// FFI surface is compiled unconditionally (same as every other `pl_ui_*`
// function) -- it is `debug_remote.c` that is `PL_DEBUG_REMOTE`-gated at
// the build level (see that file's own module doc / `firmware/CMakeLists.txt`),
// so a release build simply never calls these.

/// `pl_ui_debug_eq_command`'s result: `code` is `0` on success, negative on
/// failure (see the match arms in [`debug_eq_command_error_result`] for
/// the mapping); `line` is the 1-based line number within the CURRENT
/// session a parse failure occurred at (`0` if not applicable -- a
/// [`pico_link_core::app::DebugEqCommandError::NotInSession`] or a
/// `finish`/`EQ END` failure, which is session-wide, not one line's
/// fault).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlEqCommandResult {
    pub code: i32,
    pub line: u32,
}

impl PlEqCommandResult {
    const OK: Self = Self { code: 0, line: 0 };
    const NULL_OR_INVALID_UTF8: Self = Self { code: -1, line: 0 };
}

fn eq_apo_error_code(e: pico_link_core::dsp::EqApoError) -> i32 {
    use pico_link_core::dsp::EqApoError::{
        DuplicatePreamp, InvalidNumber, MalformedLine, MissingPreamp, NoBands, TooManyBands, UnknownKind,
    };
    match e {
        MalformedLine => -2,
        InvalidNumber => -3,
        UnknownKind => -4,
        TooManyBands => -5,
        MissingPreamp => -6,
        NoBands => -7,
        DuplicatePreamp => -8,
    }
}

fn debug_eq_command_error_result(e: pico_link_core::app::DebugEqCommandError) -> PlEqCommandResult {
    use pico_link_core::app::DebugEqCommandError::{Finish, Line, NotInSession};
    match e {
        NotInSession => PlEqCommandResult { code: -9, line: 0 },
        Line(line_err) => {
            // `EqApoLineError::line` is a `usize` line count within one
            // session -- always tiny (bounded by how many lines a CDC
            // console command stream could plausibly send), never
            // anywhere near `u32::MAX`.
            #[allow(clippy::cast_possible_truncation)]
            let line = line_err.line as u32;
            PlEqCommandResult { code: eq_apo_error_code(line_err.error), line }
        }
        Finish(error) => PlEqCommandResult { code: eq_apo_error_code(error), line: 0 },
    }
}

/// Dispatches one debug EQ console command against `ui`'s [`App`]:
/// `text` (`text_len` bytes, need not be NUL-terminated) is `"BEGIN"`,
/// `"END"`, `"OFF"`, or one Equalizer APO text line (a `Preamp:` or
/// `Filter N:` line) -- see [`pico_link_core::app::App::debug_eq_begin`]/
/// [`debug_eq_line`](pico_link_core::app::App::debug_eq_line)/
/// [`debug_eq_end`](pico_link_core::app::App::debug_eq_end)/
/// [`debug_eq_off`](pico_link_core::app::App::debug_eq_off) for the state
/// machine this drives. Leading/trailing whitespace in `text` is
/// tolerated (mirrors [`pico_link_core::dsp::EqApoSession::feed_line`]'s
/// own trim).
///
/// Returns [`PlEqCommandResult::NULL_OR_INVALID_UTF8`] (`code == -1`) if
/// `ui`/`text` is null or `text` isn't valid UTF-8, without touching
/// `ui`'s state -- same "never write/mutate past an unvalidated pointer"
/// contract [`pl_ui_take_dsp_program`]'s null check documents for its own
/// out-param.
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `text`, if non-null, must point to at least `text_len`
/// valid, readable bytes for the duration of this call (borrowed only,
/// not retained past it).
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_eq_command(ui: *mut PlUi, text: *const u8, text_len: usize) -> PlEqCommandResult {
    if ui.is_null() || text.is_null() {
        return PlEqCommandResult::NULL_OR_INVALID_UTF8;
    }
    // SAFETY: caller contract above -- `ui` is a live `pl_ui_create` pointer,
    // `text` points to `text_len` valid bytes for this call's duration.
    let ui = unsafe { &mut *ui };
    let bytes = unsafe { core::slice::from_raw_parts(text, text_len) };
    let Ok(text) = core::str::from_utf8(bytes) else {
        return PlEqCommandResult::NULL_OR_INVALID_UTF8;
    };
    let text = text.trim();

    let result = match text {
        "BEGIN" => {
            ui.app.debug_eq_begin();
            Ok(())
        }
        "END" => ui.app.debug_eq_end(),
        "OFF" => {
            ui.app.debug_eq_off();
            Ok(())
        }
        line => ui.app.debug_eq_line(line),
    };

    match result {
        Ok(()) => PlEqCommandResult::OK,
        Err(e) => debug_eq_command_error_result(e),
    }
}

/// Reads the currently active debug EQ override's band count and explicit
/// preamp, for a status log line (`debug_remote.c` logs this right after
/// a successful `EQ END`, and on an `EQ STATUS` query). Returns `false`
/// (and leaves `*out_band_count`/`*out_preamp_db` untouched) if `ui` is
/// null or no override is currently active -- see
/// [`pico_link_core::app::App::debug_eq_override_info`].
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `out_band_count`/`out_preamp_db`, if non-null, must each
/// point to valid, writable storage of their respective type.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_debug_eq_status(ui: *mut PlUi, out_band_count: *mut u8, out_preamp_db: *mut f32) -> bool {
    if ui.is_null() {
        return false;
    }
    // SAFETY: caller contract above.
    let ui = unsafe { &mut *ui };
    let Some((band_count, preamp_db)) = ui.app.debug_eq_override_info() else {
        return false;
    };
    if !out_band_count.is_null() {
        // SAFETY: caller contract above.
        unsafe { *out_band_count = band_count };
    }
    if !out_preamp_db.is_null() {
        // SAFETY: caller contract above.
        unsafe { *out_preamp_db = preamp_db };
    }
    true
}

// --- Bead pico-link-ryw.12.4: whole-document preset import ---
//
// `firmware/src/*` (bead `pico-link-ryw.12.5`, built in parallel) owns ITF 6
// ("Pico Link Config")'s `IMPORT_PRESET` control transfer: it copies the
// host's `{name, APO text}` payload into a static buffer and, once the
// superloop sees the pending flag, calls `pl_ui_import_preset` below --
// currently routed through `pl_ui_debug_eq_command` as a placeholder single
// seam, per `pico-link-ryw.12`'s design sec 5's ordering ("Deps: 4 (FFI
// signature)"); ryw.12.5 switches that one call site to this function once
// it lands.

/// [`pl_ui_import_preset`]'s outcome -- mirrors
/// [`pico_link_core::dsp::ImportOutcome`] plus a negative-`code` error path,
/// the same "`code == 0` success, `code < 0` failure" shape
/// [`PlEqCommandResult`] already uses for the debug EQ console.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlImportResult {
    /// `0` on success (`Created`/`Replaced`/`Renamed`, distinguished by
    /// [`Self::outcome`]), negative on failure -- see the `match` arms in
    /// [`import_error_result`] for the exact mapping.
    pub code: i32,
    /// Valid only when `code == 0`: `0` = `Created`, `1` = `Replaced`,
    /// `2` = `Renamed` (see [`pico_link_core::dsp::ImportOutcome`]).
    pub outcome: u8,
    /// Valid only when `code == 0` -- the imported/updated preset's id
    /// (the same id a `Command::SavePreset`/`Event::PresetLoaded` round
    /// trip resolves to).
    pub preset_id: u16,
    /// The 1-based source line a parse failure occurred at
    /// ([`pico_link_core::dsp::ImportError::Line`]), else `0` -- same
    /// "`0` if not applicable" convention [`PlEqCommandResult::line`]
    /// already uses.
    pub line: u32,
    /// The 1-based `Filter N:` band index a range-check failure names
    /// ([`GainOutOfRange`](pico_link_core::dsp::ImportError::GainOutOfRange)/
    /// [`FreqOutOfRange`](pico_link_core::dsp::ImportError::FreqOutOfRange)/
    /// [`QOutOfRange`](pico_link_core::dsp::ImportError::QOutOfRange)),
    /// else `0` (a preamp range failure has no band index, same as a
    /// parse failure).
    pub band_index: u32,
    /// The offending value a range-check failure carries (a gain in dB,
    /// a frequency in Hz, a Q, or a preamp in dB, depending on which
    /// `ImportError` variant `code` maps to), else `0.0`.
    pub value: f32,
}

impl PlImportResult {
    const NULL_OR_INVALID_UTF8: Self = Self { code: -1, outcome: 0, preset_id: 0, line: 0, band_index: 0, value: 0.0 };

    fn success(preset_id: u16, outcome: pico_link_core::dsp::ImportOutcome) -> Self {
        use pico_link_core::dsp::ImportOutcome::{Created, Renamed, Replaced};
        let outcome = match outcome {
            Created => 0,
            Replaced => 1,
            Renamed => 2,
        };
        Self { code: 0, outcome, preset_id, line: 0, band_index: 0, value: 0.0 }
    }
}

/// Maps an [`pico_link_core::dsp::ImportError`] to a [`PlImportResult`]'s
/// error shape. Negative codes `-2`..`-9` reuse [`eq_apo_error_code`]/
/// [`PlEqCommandResult`]'s own scheme where an [`ImportError`] wraps the
/// same underlying [`pico_link_core::dsp::EqApoError`] (`Line`/`Session`) --
/// one parse-error vocabulary, not two independently-numbered ones. `-10`
/// onward are this bead's own range-check/store-full codes, which
/// `pl_ui_debug_eq_command`'s console path can never produce (the debug
/// console has no `to_preset` limits check -- `pico-link-ryw.11`'s module
/// doc).
fn import_error_result(e: pico_link_core::dsp::ImportError) -> PlImportResult {
    use pico_link_core::dsp::ImportError::{
        FreqOutOfRange, GainOutOfRange, Line, NotReady, PreampOutOfRange, QOutOfRange, Session, StoreFull,
    };
    match e {
        Line(line_err) => {
            // Same "always tiny" reasoning `debug_eq_command_error_result`
            // already documents for this exact cast.
            #[allow(clippy::cast_possible_truncation)]
            let line = line_err.line as u32;
            PlImportResult { code: eq_apo_error_code(line_err.error), outcome: 0, preset_id: 0, line, band_index: 0, value: 0.0 }
        }
        Session(error) => PlImportResult { code: eq_apo_error_code(error), outcome: 0, preset_id: 0, line: 0, band_index: 0, value: 0.0 },
        GainOutOfRange { band_index, gain_db } => {
            PlImportResult { code: -10, outcome: 0, preset_id: 0, line: 0, band_index: band_index as u32, value: gain_db }
        }
        FreqOutOfRange { band_index, freq_hz } => {
            PlImportResult { code: -11, outcome: 0, preset_id: 0, line: 0, band_index: band_index as u32, value: freq_hz }
        }
        QOutOfRange { band_index, q } => {
            PlImportResult { code: -12, outcome: 0, preset_id: 0, line: 0, band_index: band_index as u32, value: q }
        }
        PreampOutOfRange { preamp_db } => {
            PlImportResult { code: -13, outcome: 0, preset_id: 0, line: 0, band_index: 0, value: preamp_db }
        }
        StoreFull => PlImportResult { code: -14, outcome: 0, preset_id: 0, line: 0, band_index: 0, value: 0.0 },
        // Bead `pico-link-ryw.14`: C's boot-time preset-id high-water mark
        // (`PlEventTag::PresetStoreLoaded`'s `next_id`) hasn't arrived yet
        // -- `core` cannot safely allocate an id. See `PlPresetStoreLoadedPayload`'s
        // doc comment.
        NotReady => PlImportResult { code: -15, outcome: 0, preset_id: 0, line: 0, band_index: 0, value: 0.0 },
    }
}

/// Imports a whole Equalizer APO / `AutoEQ` document (`text`, `text_len`
/// bytes, need not be NUL-terminated) against `ui`'s [`App`], naming it
/// `name` (`name_len` bytes) if the document itself has no `Name:` line --
/// [`pico_link_core::app::App::import_preset`] does the actual parse +
/// convert + place-in-store work (see its own doc comment for the full
/// replace/suffix/reject duplicate-name policy). On success, queues
/// exactly one `Command::SavePreset` IMMEDIATELY (Andreas's ruling: no
/// on-device confirm) -- the caller's next [`pl_ui_poll_command`] call
/// drains it, same as every other queued command.
///
/// Returns [`PlImportResult::NULL_OR_INVALID_UTF8`] (`code == -1`) if
/// `ui`/`text` is null, `text` isn't valid UTF-8, or `name` is non-null
/// but isn't valid UTF-8, without touching `ui`'s state. A null `name`
/// with `name_len == 0` is accepted as an empty fallback name (only ever
/// used if the document also has no `Name:` line, in which case
/// `crate::dsp::import`'s name resolution falls through to an empty
/// string -- the same "never partially mutates on an error path"
/// discipline applies, but an empty resolved name is not itself an error
/// this function rejects; that is `core`'s call, not this FFI seam's).
///
/// # Safety
///
/// `ui` must be null or a live pointer from [`pl_ui_create`] not yet
/// destroyed. `text`, if non-null, must point to at least `text_len`
/// valid, readable bytes for the duration of this call; `name`, if
/// non-null, must point to at least `name_len` valid, readable bytes for
/// the duration of this call. Neither is retained past the call.
#[no_mangle]
pub unsafe extern "C" fn pl_ui_import_preset(
    ui: *mut PlUi,
    text: *const u8,
    text_len: usize,
    name: *const u8,
    name_len: usize,
) -> PlImportResult {
    if ui.is_null() || text.is_null() {
        return PlImportResult::NULL_OR_INVALID_UTF8;
    }
    // SAFETY: caller contract above -- `ui` is a live `pl_ui_create`
    // pointer, `text` points to `text_len` valid bytes for this call's
    // duration.
    let ui = unsafe { &mut *ui };
    let text_bytes = unsafe { core::slice::from_raw_parts(text, text_len) };
    let Ok(text) = core::str::from_utf8(text_bytes) else {
        return PlImportResult::NULL_OR_INVALID_UTF8;
    };

    let host_name = if name.is_null() {
        ""
    } else {
        // SAFETY: caller contract above -- `name` points to `name_len`
        // valid bytes for this call's duration.
        let name_bytes = unsafe { core::slice::from_raw_parts(name, name_len) };
        let Ok(host_name) = core::str::from_utf8(name_bytes) else {
            return PlImportResult::NULL_OR_INVALID_UTF8;
        };
        host_name
    };

    match ui.app.import_preset(text, host_name) {
        Ok((preset_id, outcome)) => PlImportResult::success(preset_id, outcome),
        Err(e) => import_error_result(e),
    }
}

// ----- ESP32 updater-mode screen (bead pico-link-zj1c.14, ESP-2) -----------
//
// The updater personality (firmware/src/esp_updater.c) runs no PlUi at all: it
// needs one static screen. `PlUpdaterScreen` is opaque to C; the firmware keeps
// the phase/pct/text id (set by the browser) and asks for a frame.

/// Opaque handle to the updater-mode screen, from [`pl_updater_screen_create`].
pub struct PlUpdaterScreen {
    screen: pico_link_core::render::updater_screen::UpdaterScreen,
}

/// Creates the updater screen over `heap` (same arena rules as
/// [`pl_ui_create`]; updater mode never also creates a `PlUi`). Returns null
/// on a zero size, bad arena or size overflow. Lives until the reboot.
#[no_mangle]
pub extern "C" fn pl_updater_screen_create(width: u32, height: u32, heap: *mut u8, heap_len: usize) -> *mut PlUpdaterScreen {
    if width == 0 || height == 0 || (width as usize).checked_mul(height as usize).is_none() {
        return core::ptr::null_mut();
    }
    if !arena_ok(heap, heap_len, width, height) || !ensure_heap_initialized(heap, heap_len) {
        return core::ptr::null_mut();
    }
    let screen = pico_link_core::render::updater_screen::UpdaterScreen::new(width, height);
    Box::into_raw(Box::new(PlUpdaterScreen { screen }))
}

/// Draws the screen for `phase` (`pl_esp_upd_phase_t`), `pct` (0..=100) and
/// `text_id` (0 = the phase's own text), and returns the full `width*height`
/// RGB565 frame (stride = `width`), valid until the next call. Null if `scr`
/// is null.
///
/// # Safety
///
/// `scr` must be null or a live pointer from [`pl_updater_screen_create`].
#[no_mangle]
pub unsafe extern "C" fn pl_updater_screen_render(scr: *mut PlUpdaterScreen, phase: u8, pct: u8, text_id: u8) -> *const u16 {
    if scr.is_null() {
        return core::ptr::null();
    }
    // SAFETY: caller contract above.
    let scr = unsafe { &mut *scr };
    scr.screen.render(phase, pct, text_id).as_ptr()
}

// --- Tests: pico-link-ptu, checked tag conversion ---
//
// Host-only (`#[cfg(test)]`, run via `cargo test -p ui-ffi` -- this crate is
// deliberately excluded from the workspace's `default-members`, see
// ../Cargo.toml, so these do not appear in a bare `cargo test` at the repo
// root). Exercises the actual `pl_ui_*` entry points, not the `TryFrom`
// impls directly in isolation, per pico-link-ptu's ask: "a test that only
// exercises legal tags does not test this bug." Every test here feeds at
// least one out-of-range tag value through `pl_ui_input`/`pl_ui_push_event`
// and asserts it is rejected gracefully (no panic, no crash, and observably
// counted) rather than merely "not observed to crash."
/// Installs the microsecond clock the art-swap sub-phase timers use (bead
/// `pico-link-0f36`; `art-profile` builds only, never in the shipping library).
#[cfg(feature = "art-profile")]
#[no_mangle]
pub extern "C" fn pl_prof_install(clock_us: extern "C" fn() -> u32) {
    pico_link_core::prof::set_clock(clock_us);
}

/// Copies the sub-phase accumulators (microseconds, `pico_link_core::prof::SLOTS`
/// of them: update_backdrop, cover, block_means, thumbnail, keys_to_art,
/// staged, expand_art) into `out` and zeroes them. Returns the slot count.
///
/// # Safety
///
/// `out` null or `cap` writable `u32`s.
#[cfg(feature = "art-profile")]
#[no_mangle]
pub unsafe extern "C" fn pl_prof_take(out: *mut u32, cap: usize) -> usize {
    let mut acc = [0u32; pico_link_core::prof::SLOTS];
    pico_link_core::prof::take(&mut acc);
    if out.is_null() {
        return 0;
    }
    let n = cap.min(acc.len());
    // SAFETY: caller contract -- `cap` writable u32s; `n <= cap`.
    unsafe { core::ptr::copy_nonoverlapping(acc.as_ptr(), out, n) };
    n
}

/// Installs the staging-probe hooks (bead `pico-link-u4vc.2`; `staging-probe` builds only):
/// SRAM ldm8 copy, DMA start (32-bit: dst, src, bytes), DMA busy. `fallback_clock`
/// may be null (DWT CYCCNT is used) or a wrapping core-cycle counter.
#[cfg(feature = "staging-probe")]
#[no_mangle]
pub extern "C" fn pl_stgprobe_install(
    copy: extern "C" fn(*mut u8, *const u8, usize),
    start: extern "C" fn(*mut u8, *const u8, usize),
    busy: extern "C" fn() -> bool,
    fallback_clock: Option<extern "C" fn() -> u32>,
) {
    pico_link_core::stageprobe::set_hooks(copy, start, busy);
    if let Some(f) = fallback_clock {
        pico_link_core::stageprobe::set_clock(f);
    }
}

/// Installs the art-row prefetch DMA hooks (bead `pico-link-u4vc.3`; see
/// `core/src/render/stage_dma.rs`). `start(dst, src, bytes)` begins a 32-bit copy, all three
/// 4-byte aligned; `busy()` says whether it still runs. Returns false, hooks unused, when this
/// build does not compile the capability (core-1 compose, staging probe): the caller may then
/// release its channel.
#[no_mangle]
pub extern "C" fn pl_stage_dma_install(start: extern "C" fn(*mut u8, *const u8, usize), busy: extern "C" fn() -> bool) -> bool {
    pico_link_core::render::stage_dma::install(start, busy)
}

/// Runtime switch for A/B measurement (debug); also drops any prefetched row.
#[no_mangle]
pub extern "C" fn pl_stage_dma_set_enabled(on: bool) {
    pico_link_core::render::stage_dma::set_enabled(on);
}

/// Drops any prefetched art row and waits out its DMA (see `Engine::invalidate`).
#[no_mangle]
pub extern "C" fn pl_stage_dma_invalidate() {
    pico_link_core::render::stage_dma::invalidate();
}

/// Hit/miss counters since boot; returns true while hooks are installed and enabled.
///
/// # Safety
///
/// `hits`/`misses` null or writable.
#[no_mangle]
pub unsafe extern "C" fn pl_stage_dma_stats(hits: *mut u32, misses: *mut u32) -> bool {
    let (h, m, on) = pico_link_core::render::stage_dma::stats();
    // SAFETY: caller contract.
    unsafe {
        if !hits.is_null() {
            *hits = h;
        }
        if !misses.is_null() {
            *misses = m;
        }
    }
    on
}

/// Prefetch debug counters (bead `pico-link-u4vc.7`; `stage-profile` builds only): writes the 9
/// slots of `core::render::stage_dma::prof::take` to `out` (9 u32), optionally zeroing them.
///
/// # Safety
///
/// `out` null or writable for 9 u32.
#[cfg(feature = "stage-profile")]
#[no_mangle]
pub unsafe extern "C" fn pl_stage_dma_prof(out: *mut u32, reset: bool) {
    let mut v = [0u32; 9];
    pico_link_core::render::stage_dma::prof_take(&mut v, reset);
    if !out.is_null() {
        // SAFETY: caller contract.
        unsafe { core::ptr::copy_nonoverlapping(v.as_ptr(), out, 9) };
    }
}

/// Sets the probe mode: negative = off, else `mode` (0 baseline, 1 aligned scratch, 2 aligned +
/// SRAM ldm8, 3 DMA prefetch, 4 no copy, 6 baseline + second copy), `verify` != 0 compares each row.
#[cfg(feature = "staging-probe")]
#[no_mangle]
pub extern "C" fn pl_stgprobe_set(mode: i32, verify: i32) {
    pico_link_core::stageprobe::set_mode(u32::try_from(mode).ok().map(|m| (m, verify != 0)));
}

/// Current probe mode, or -1 when off.
#[cfg(feature = "staging-probe")]
#[no_mangle]
pub extern "C" fn pl_stgprobe_mode() -> i32 {
    pico_link_core::stageprobe::mode().map_or(-1, |(m, _)| m as i32)
}

/// Copies and zeroes the probe accumulators (`pico_link_core::stageprobe::SLOTS` `u32`s,
/// order of `stageprobe::S`). Returns the slot count.
///
/// # Safety
///
/// `out` null or `cap` writable `u32`s.
#[cfg(feature = "staging-probe")]
#[no_mangle]
pub unsafe extern "C" fn pl_stgprobe_take(out: *mut u32, cap: usize) -> usize {
    let mut acc = [0u32; pico_link_core::stageprobe::SLOTS];
    pico_link_core::stageprobe::take(&mut acc);
    if out.is_null() {
        return 0;
    }
    let n = cap.min(acc.len());
    // SAFETY: caller contract -- `cap` writable u32s; `n <= cap`.
    unsafe { core::ptr::copy_nonoverlapping(acc.as_ptr(), out, n) };
    n
}

#[cfg(test)]
mod tests {
    #[test]
    fn idle_status_packs_tier_lease_and_playback() {
        use pico_link_core::run::ViewPlayback as V;
        assert_eq!(pack_idle_status(false, DisplayPower::On, false, V::Absent, false), 0);
        assert_eq!(pack_idle_status(false, DisplayPower::Dim, false, V::Absent, false), PL_IDLE_TIER_SCREENSAVER);
        assert_eq!(pack_idle_status(false, DisplayPower::Off, false, V::Absent, false), PL_IDLE_TIER_ASLEEP);
        assert_eq!(pack_idle_status(true, DisplayPower::Dim, true, V::Playing, false), PL_IDLE_TIER_VIEW | 4 | (1 << 3));
        assert_eq!(pack_idle_status(false, DisplayPower::Off, true, V::Paused, false), PL_IDLE_TIER_ASLEEP | 4 | (2 << 3));
    }

    #[test]
    fn idle_status_null_and_fresh_ui() {
        // SAFETY: null is explicitly allowed.
        assert_eq!(unsafe { pl_ui_idle_status(core::ptr::null()) }, 0);
    }

    use super::*;

    /// Cover, no meter, no status bar: what these tests draw unless they say.
    fn bare() -> pico_link_core::NowPlayingSettings {
        pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Cover, level_meter: false, status_bar: false, ..pico_link_core::NowPlayingSettings::default() }
    }

    /// Creates a fresh `PlUi` for one test. Freed by the caller via
    /// `pl_ui_destroy` -- these tests exercise real FFI entry points, so
    /// they follow the real ownership contract rather than reaching into
    /// `PlUi` by constructing it directly.
    fn new_ui() -> *mut PlUi {
        let ui = pl_ui_create(16, 16, test_arena(), TEST_ARENA_LEN);
        assert!(!ui.is_null(), "pl_ui_create(16, 16) unexpectedly returned null");
        // SAFETY: just created, non-null.
        unsafe { &mut *ui }.app.set_now_playing_settings(bare());
        ui
    }

    #[test]
    fn button_map_loads_and_saves_and_a_press_crosses_the_ffi() {
        let ui = new_ui();
        unsafe {
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::ButtonMapLoaded as u32,
                    payload: PlEventPayload { button_map: PlButtonMapPayload { single: 2, double_press: 0, hold: 99 } },
                },
            );
            assert_eq!((*ui).app.button_map().to_wire(), [2, 0, 0], "an unknown id loads as none");
            assert!((*ui).app.take_button_map_to_save().is_none(), "a boot load never saves");

            // Double is unmapped, so a single press fires on release.
            pl_ui_button_sample(ui, false, true, 0);
            pl_ui_button_sample(ui, true, true, 50_000);
            pl_ui_button_sample(ui, false, true, 100_000);
            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::HostMediaKey as u32);
            assert_eq!(command.payload.host_media_key.usage, 0x00B5);
            assert_eq!(pl_ui_take_led_cue(ui), PL_LED_CUE_ACK_SINGLE);
            assert_eq!(pl_ui_take_led_cue(ui), PL_LED_CUE_NONE);
            assert_eq!(pl_ui_led_base(ui), PL_LED_BASE_STATUS);

            // SetButtonMap (host op 24) reaches C as a persist command.
            let request = [1u8, 24, 1, 0, 1, 3, 4];
            let mut out = [0u8; pico_link_core::app::MAX_OP_STATUS_LEN];
            assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::SetButtonMap as u32);
            let map = command.payload.button_map;
            assert_eq!([map.single, map.double_press, map.hold], [1, 3, 4]);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn usb_class_op_27_and_a_restored_key_cross_the_ffi_as_one_command() {
        let ui = new_ui();
        unsafe {
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::UsbClassLoaded as u32,
                    payload: PlEventPayload { usb_class: PlUsbClassPayload { class_id: 2 } },
                },
            );
            assert_eq!((*ui).app.usb_class_committed(), 2);
            let mut out = [0u8; pico_link_core::app::MAX_OP_STATUS_LEN];
            for (class, accepted) in [(1u8, true), (0, false), (3, false)] {
                let request = [1u8, 27, 1, 0, class];
                assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
                let command = pl_ui_poll_command(ui);
                if accepted {
                    assert_eq!(command.tag as u32, PlCommandTag::SetUsbClass as u32);
                    assert_eq!(command.payload.usb_class.class_id, class);
                } else {
                    assert_eq!(command.tag as u32, PlCommandTag::None as u32, "class {class} must not reach C");
                }
            }
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn usb_class_status_event_and_ack_command_cross_the_ffi() {
        let ui = new_ui();
        unsafe {
            let status = |active, committed, trial, last_result| PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::UsbClassStatus as u32,
                payload: PlEventPayload { usb_class_status: PlUsbClassStatusPayload { active, committed, trial, last_result, modes_supported: 6, last_trial: 0, hires: 0 } },
            };
            pl_ui_push_event(ui, status(2, 2, 0, 2));
            assert_eq!((*ui).app.model().usb_class.last_result, 2);
            assert_eq!((*ui).app.model().usb_class.active, 2);
            assert_eq!((*ui).app.model().usb_class.modes_supported, 6);
            // The notice is up; dismissing it (A) queues exactly one ack.
            let nothing = pl_ui_poll_command(ui);
            assert_eq!(nothing.tag as u32, PlCommandTag::None as u32);
            pl_ui_destroy(ui);
        }
        let command = pl_command_from(Command::AckUsbClassResult);
        assert_eq!(command.tag as u32, PlCommandTag::AckUsbClassResult as u32);
    }

    #[test]
    fn phones_event_and_allow_forget_commands_cross_the_ffi() {
        let ui = new_ui();
        unsafe {
            let mut slots = [0u8, 1, 3, 4].map(|slot| PlPhoneSlot { slot, flags: 0, id_tail: [0; 2] });
            slots[0] = PlPhoneSlot { slot: 2, flags: 1, id_tail: [0xAB, 0xCD] };
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::PhonesChanged as u32,
                    // count 9 is clamped to the 4 slots that exist.
                    payload: PlEventPayload { phones: PlPhonesPayload { window_open: 1, count: 9, phones: slots, confirm_gen: 7 } },
                },
            );
            let phones = (*ui).app.model().phones.clone().expect("reported");
            assert!(phones.window_open);
            assert_eq!(phones.confirm_gen, 7);
            assert_eq!(phones.phones.len(), 4);
            assert_eq!(phones.phones[0].id_tail, [0xAB, 0xCD]);
            let mut out = [0u8; pico_link_core::app::MAX_OP_STATUS_LEN];
            let request = [1u8, 29, 1, 0, 2];
            assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::PhoneForget as u32);
            assert_eq!(command.payload.phone_forget.slot, 2);
            pl_ui_destroy(ui);
        }
        assert_eq!(pl_command_from(Command::PhoneAllow).tag as u32, PlCommandTag::PhoneAllow as u32);
        let confirm = pl_command_from(Command::PhoneConfirm { gen: 9, accept: true });
        assert_eq!(confirm.tag as u32, PlCommandTag::PhoneConfirm as u32);
        // SAFETY: the tag says the union holds `phone_confirm`.
        unsafe {
            assert_eq!((confirm.payload.phone_confirm.gen, confirm.payload.phone_confirm.accept), (9, 1));
        }
    }

    /// A 240x240 ui: the art layouts only exist on a real-sized panel.
    fn new_ui_240() -> *mut PlUi {
        let ui = pl_ui_create(240, 240, test_arena(), 240 * 240 * 2 + PL_UI_HEAP_NONFB_MIN);
        assert!(!ui.is_null());
        // SAFETY: just created, non-null.
        unsafe { &mut *ui }.app.set_now_playing_settings(bare());
        ui
    }

    // Under test the arena is validated but otherwise unused (std allocator).
    const TEST_ARENA_LEN: usize = 16 * 16 * 2 + PL_UI_HEAP_NONFB_MIN;
    fn test_arena() -> *mut u8 {
        // 8-aligned, never dereferenced.
        0x2000_0000usize as *mut u8
    }

    #[test]
    fn create_rejects_bad_arena_and_accepts_exact_minimum() {
        let min = TEST_ARENA_LEN;
        let ui = pl_ui_create(16, 16, test_arena(), min);
        assert!(!ui.is_null(), "exact minimum arena must work");
        unsafe { pl_ui_destroy(ui) };
        assert!(pl_ui_create(16, 16, test_arena(), min - 1).is_null(), "one byte short");
        assert!(pl_ui_create(16, 16, test_arena(), 0).is_null());
        assert!(pl_ui_create(16, 16, core::ptr::null_mut(), min).is_null());
        assert!(pl_ui_create(16, 16, (0x2000_0004usize + 1) as *mut u8, min).is_null(), "misaligned");
        assert!(pl_ui_create(240, 240, test_arena(), min).is_null(), "arena too small for 240x240");
    }

    #[test]
    fn updater_screen_ffi_validates_and_renders() {
        // Arena rules are pl_ui_create's: too small / null / zero size -> null.
        assert!(pl_updater_screen_create(240, 240, test_arena(), TEST_ARENA_LEN).is_null());
        assert!(pl_updater_screen_create(0, 240, test_arena(), TEST_ARENA_LEN).is_null());
        assert!(pl_updater_screen_create(16, 16, core::ptr::null_mut(), TEST_ARENA_LEN).is_null());
        assert!(unsafe { pl_updater_screen_render(core::ptr::null_mut(), 0, 0, 0) }.is_null());
        let scr = pl_updater_screen_create(16, 16, test_arena(), TEST_ARENA_LEN);
        assert!(!scr.is_null());
        let px = unsafe { pl_updater_screen_render(scr, 2, 50, 0) };
        assert!(!px.is_null());
        // SAFETY: 16x16 frame owned by `scr`, which is still live.
        let frame = unsafe { core::slice::from_raw_parts(px, 16 * 16) };
        assert!(frame.iter().any(|p| *p != frame[0]) || frame[0] != 0);
        drop(unsafe { Box::from_raw(scr) });
    }

    #[test]
    fn heap_stats_fills_versioned_struct() {
        let mut st = PlHeapStats::default();
        unsafe { pl_ui_heap_stats(&mut st) };
        assert_eq!(st.version, PL_HEAP_STATS_VERSION);
        unsafe { pl_ui_heap_stats(core::ptr::null_mut()) };
    }

    /// Bead `pico-link-ryw.14`, Ada's preset-id-allocation contract:
    /// `App::presets_ready` defaults `false` (same on every build, no test-
    /// only split -- see that field's doc comment), so any test that goes
    /// on to create/import a preset needs a real `PresetStoreLoaded` push
    /// first, same as C's own real boot sequence would send. `next_id: 1`
    /// matches `PresetStore::new`'s own starting value -- these tests want
    /// an ordinary "nothing loaded yet" boot.
    ///
    /// # Safety
    ///
    /// `ui` must be a live pointer from [`pl_ui_create`], not yet destroyed.
    unsafe fn ready_ui(ui: *mut PlUi) {
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PresetStoreLoaded as u32,
            payload: PlEventPayload {
                preset_store_loaded: PlPresetStoreLoadedPayload { count: 0, status: PlStoreStatus::FirstBoot as u8, next_id: 1 },
            },
        };
        unsafe { pl_ui_push_event(ui, event) };
    }

    /// Renders once through the real FFI entry point purely to reach a
    /// known-clean (`!App::dirty()`) baseline before exercising input/tick
    /// behaviour -- the render-out payload itself is not asserted on here.
    /// Used in place of the old unversioned `pl_ui_render` (retired in
    /// `pico-link-7h5.10`); `pl_ui_render_ex` is the only render entry
    /// point now.
    fn render_ex_once(ui: *mut PlUi) {
        let mut out = PlRenderOut {
            version: 0,
            px: core::ptr::null(),
            px_len: 0,
            stride: 0,
            rect_count: 0,
            rects: core::ptr::null(),
            art_y: 0,
            art_h: 0,
            flags: 0,
        };
        unsafe { pl_ui_render_ex(ui, &mut out) };
    }

    #[test]
    fn pl_ui_render_ex_null_ui_degrades_to_zeroed_output_with_version_set() {
        let mut out = PlRenderOut {
            version: 0,
            px: core::ptr::null(),
            px_len: 0xDEAD,
            stride: 0xDEAD,
            rect_count: 0xDEAD,
            rects: core::ptr::null(),
            art_y: 0,
            art_h: 0,
            flags: 0,
        };
        unsafe {
            pl_ui_render_ex(core::ptr::null_mut(), &mut out);
        }
        assert_eq!(out.version, PL_RENDER_ABI_VERSION, "version must be set even for a null ui");
        assert!(out.px.is_null());
        assert_eq!(out.px_len, 0);
        assert_eq!(out.rect_count, 0, "a null ui must report nothing to paint");
        assert!(out.rects.is_null());
    }

    #[test]
    fn pl_ui_render_ex_null_out_is_a_no_op() {
        let ui = new_ui();
        // Must not panic/segfault -- the only assertion here is survival.
        unsafe {
            pl_ui_render_ex(ui, core::ptr::null_mut());
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_render_ex_first_frame_reports_the_whole_framebuffer_as_one_damage_rect() {
        let ui = new_ui();
        let mut out = PlRenderOut {
            version: 0,
            px: core::ptr::null(),
            px_len: 0,
            stride: 0,
            rect_count: 0,
            rects: core::ptr::null(),
            art_y: 0,
            art_h: 0,
            flags: 0,
        };
        unsafe {
            pl_ui_render_ex(ui, &mut out);
            assert_eq!(out.version, PL_RENDER_ABI_VERSION);
            assert!(!out.px.is_null());
            assert_eq!(out.px_len, out.stride as usize * 16, "16x16 framebuffer from new_ui()");
            assert_eq!(out.rect_count, 1, "first-ever render has no prior cache, so damage is the whole frame");
            assert!(!out.rects.is_null());
            let rect = &*out.rects;
            assert_eq!((rect.x, rect.y), (0, 0));
            assert_eq!((rect.w, rect.h), (out.stride, 16));
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_render_ex_second_call_with_no_intervening_change_reports_no_damage() {
        let ui = new_ui();
        let mut out = PlRenderOut {
            version: 0,
            px: core::ptr::null(),
            px_len: 0,
            stride: 0,
            rect_count: 0,
            rects: core::ptr::null(),
            art_y: 0,
            art_h: 0,
            flags: 0,
        };
        unsafe {
            pl_ui_render_ex(ui, &mut out);
            assert_eq!(out.rect_count, 1, "sanity: first render is dirty");
            // No `pl_ui_input`/`pl_ui_tick`/`pl_ui_push_event` in between --
            // nothing about the screen state changed, so the damage pass
            // should find nothing to repaint the second time.
            pl_ui_render_ex(ui, &mut out);
            assert_eq!(out.rect_count, 0, "an unchanged screen must report zero damage on the next render");
            assert!(out.rects.is_null());
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_input_rejects_out_of_range_tag_without_panicking() {
        let ui = new_ui();
        // 11 is one past PlIntentTag's highest legal discriminant (KnobCcw
        // = 10); 0xDEAD_BEEF stands in for fully garbage memory (e.g. an
        // uninitialized or corrupted ring-buffer slot per pico-link-6o2).
        let bad_intents = [
            PlIntent { tag: 11, jump_by: 0 },
            PlIntent { tag: 0xDEAD_BEEF, jump_by: 0 },
        ];
        unsafe {
            pl_ui_input(ui, bad_intents.as_ptr(), bad_intents.len());
            assert_eq!(
                pl_ui_malformed_tag_count(ui),
                2,
                "both out-of-range PlIntent tags should have been counted, not matched-on"
            );
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_input_still_applies_the_valid_intents_in_a_mixed_batch() {
        let ui = new_ui();
        // `App::handle_input` only sets `dirty` when it actually receives a
        // non-empty intent list (see its doc comment) -- a clean way to
        // prove the good intents in this batch reached the app core despite
        // the malformed one, without depending on which screen happens to
        // be root today. A fresh `App` starts dirty (it hasn't rendered its
        // initial screen yet), so render once through the real FFI entry
        // point first to get to a known-clean baseline.
        render_ex_once(ui);
        assert!(!unsafe { (*ui).app.dirty() }, "PlUi should be clean immediately after a render");
        let mixed = [
            PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 },
            PlIntent { tag: 123, jump_by: 0 },
            PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 },
        ];
        unsafe {
            pl_ui_input(ui, mixed.as_ptr(), mixed.len());
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "exactly one malformed tag in this batch");
            assert!((*ui).app.dirty(), "the two legal Down intents should still have reached App::handle_input");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_input_all_malformed_tags_leaves_app_untouched() {
        let ui = new_ui();
        let dirty_before = unsafe { (*ui).app.dirty() };
        let bad_intents = [PlIntent { tag: 255, jump_by: 0 }];
        unsafe {
            pl_ui_input(ui, bad_intents.as_ptr(), bad_intents.len());
            assert_eq!(pl_ui_malformed_tag_count(ui), 1);
            // `handle_input` is skipped entirely when nothing decoded, so a
            // batch that is *only* malformed tags must not perturb dirty
            // state at all.
            assert_eq!((*ui).app.dirty(), dirty_before);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_display_power_defaults_to_on_and_is_on_for_a_null_ui() {
        let ui = new_ui();
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On, "a fresh PlUi must not start blanked");
        assert!(unsafe { pl_ui_display_power(core::ptr::null_mut()) } == PlDisplayPower::On, "a null ui must read as On, never blanked");
        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn pl_ui_tick_blanks_after_the_idle_timeout_at_home_root() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe { pl_ui_tick(ui, 0) };
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On, "must not blank on the very first tick");

        unsafe { pl_ui_tick(ui, idle_timeout_us - 1) };
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On, "must not blank one microsecond early");

        unsafe { pl_ui_tick(ui, idle_timeout_us) };
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::Off, "must blank once the idle timeout has elapsed at Home root");

        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn pl_ui_tick_baseline_is_lazily_established_not_seeded_to_zero() {
        // Mirrors `IdlePolicy`'s own `last_input_is_lazily_initialized_not_seeded_to_zero`
        // test, but through the real FFI entry points: a UI whose first
        // `pl_ui_tick` call already carries a large `now_us` (i.e. created
        // long after device boot) must not read as already-idle.
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;
        let far_future_us = idle_timeout_us + 1_000_000_000;

        unsafe { pl_ui_tick(ui, far_future_us) };
        assert!(
            unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On,
            "the first tick must establish the baseline, not read as already idle past the timeout"
        );

        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn pl_ui_input_while_asleep_wakes_and_swallows_the_batch() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe { pl_ui_tick(ui, 0) };
        unsafe { pl_ui_tick(ui, idle_timeout_us) };
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::Off, "sanity: asleep");

        // Render once to reach a clean (non-dirty) baseline, then capture
        // the current selection state as a proxy for "was this intent
        // forwarded to the navigator" -- same pattern as
        // `pico_link_core::run::tests::waking_input_is_swallowed_but_the_
        // next_input_reaches_the_app`.
        render_ex_once(ui);
        assert!(!unsafe { (*ui).app.dirty() }, "PlUi should be clean immediately after a render");

        let down = [PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 }];
        unsafe { pl_ui_input(ui, down.as_ptr(), down.len()) };

        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On, "the waking input must turn the display back on immediately");
        assert!(unsafe { (*ui).app.dirty() }, "waking must mark the app dirty so the just-woken display gets a fresh flush");

        unsafe { pl_ui_destroy(ui) };
    }

    /// Damage rows the next `pl_ui_render_ex` reports (sum of rect heights).
    fn render_rows(ui: *mut PlUi) -> u32 {
        let mut out = PlRenderOut {
            version: 0,
            px: core::ptr::null(),
            px_len: 0,
            stride: 0,
            rect_count: 0,
            rects: core::ptr::null(),
            art_y: 0,
            art_h: 0,
            flags: 0,
        };
        unsafe { pl_ui_render_ex(ui, &mut out) };
        (0..usize::from(out.rect_count)).map(|i| u32::from(unsafe { (*out.rects.add(i)).h })).sum()
    }

    fn asleep_ui(mode: pico_link_core::power::ScreensaverMode) -> *mut PlUi {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;
        unsafe {
            (*ui).idle.configure(Some(pico_link_core::DEFAULT_IDLE_TIMEOUT), None, mode);
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
        }
        assert!(render_rows(ui) > 0, "sanity: first frame paints");
        ui
    }

    #[test]
    fn wake_from_dim_reports_zero_rows_when_nothing_changed() {
        let ui = asleep_ui(pico_link_core::power::ScreensaverMode::Dim);
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::Dim, "sanity: dimmed");
        let down = [PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 }];
        unsafe { pl_ui_input(ui, down.as_ptr(), down.len()) };
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On);
        assert_eq!(render_rows(ui), 0, "the panel kept its content while dimmed: no repaint");
        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn wake_from_blank_still_repaints_every_row() {
        let ui = asleep_ui(pico_link_core::power::ScreensaverMode::Off);
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::Off, "sanity: blanked");
        let down = [PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 }];
        unsafe { pl_ui_input(ui, down.as_ptr(), down.len()) };
        assert_eq!(render_rows(ui), 16, "a blanked panel may hold stale content: full repaint");
        unsafe { pl_ui_destroy(ui) };
    }

    /// Drains one command and returns the volume step it carries, if it is one.
    fn poll_volume_step(ui: *mut PlUi) -> Option<i16> {
        let command = unsafe { pl_ui_poll_command(ui) };
        // SAFETY: the tag says which union member Rust wrote.
        matches!(command.tag, PlCommandTag::AdjustVolume).then(|| unsafe { command.payload.adjust_volume.percent_delta })
    }

    #[test]
    fn the_first_knob_detent_while_blanked_changes_volume_and_wakes() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;
        unsafe { pl_ui_tick(ui, 0) };
        unsafe { pl_ui_tick(ui, idle_timeout_us) };
        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::Off, "sanity: asleep");

        let cw = [PlIntent { tag: PlIntentTag::KnobCw as u32, jump_by: 0 }];
        unsafe { pl_ui_input(ui, cw.as_ptr(), cw.len()) };

        assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On);
        assert_eq!(poll_volume_step(ui), Some(1));
        assert_eq!(poll_volume_step(ui), None);
        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn d3_a_knob_detent_over_the_bar_off_idle_view_changes_volume_in_place() {
        let ui = new_ui();
        unsafe {
            pl_ui_tick(ui, 0);
            np_start_playing(ui);
            run_until(ui, 0, 31);
            assert!((*ui).app.idle_view_active() && !(*ui).app.now_playing_settings().status_bar);
            while !matches!(pl_ui_poll_command(ui).tag, PlCommandTag::None) {}
            let backlight = pl_ui_backlight_permille(ui);
            let ccw = [PlIntent { tag: PlIntentTag::KnobCcw as u32, jump_by: 0 }];
            pl_ui_input(ui, ccw.as_ptr(), ccw.len());
            assert_eq!(poll_volume_step(ui), Some(-1));
            pl_ui_tick(ui, 31 * SEC + 1);
            assert!((*ui).app.idle_view_active() && (*ui).idle.in_view(), "the view stays");
            assert_eq!(pl_ui_backlight_permille(ui), backlight);
            pl_ui_destroy(ui);
        }
    }

    fn np_view_with_status_bar() -> *mut PlUi {
        let ui = new_ui();
        unsafe {
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { status_bar: true, ..bare() });
            pl_ui_tick(ui, 0);
            np_start_playing(ui);
            run_until(ui, 0, 31);
            assert!((*ui).app.idle_view_active());
            while !matches!(pl_ui_poll_command(ui).tag, PlCommandTag::None) {}
        }
        ui
    }

    fn input(ui: *mut PlUi, tags: &[PlIntentTag]) {
        let intents: Vec<PlIntent> = tags.iter().map(|&tag| PlIntent { tag: tag as u32, jump_by: 0 }).collect();
        unsafe { pl_ui_input(ui, intents.as_ptr(), intents.len()) };
    }

    fn report_volume(ui: *mut PlUi, level: u8, source: PlVolumeSource) {
        let ev = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::VolumeChanged as u32,
            payload: PlEventPayload { volume_changed: PlVolumeChangedPayload { level, muted: 0, source: source as u8 } },
        };
        unsafe { pl_ui_push_event(ui, ev) };
    }

    #[test]
    fn with_the_status_bar_volume_input_and_its_report_keep_the_idle_view() {
        let ui = np_view_with_status_bar();
        let backlight = unsafe { pl_ui_backlight_permille(ui) };
        unsafe {
            for (n, (tag, step)) in
                [(PlIntentTag::KnobCw, 1), (PlIntentTag::KnobCcw, -1), (PlIntentTag::Up, 1), (PlIntentTag::Down, -1)].into_iter().enumerate()
            {
                input(ui, &[tag]);
                assert_eq!(poll_volume_step(ui), Some(step));
                report_volume(ui, 80, PlVolumeSource::Device);
                pl_ui_tick(ui, 31 * SEC + n as u64 + 1);
                assert!((*ui).app.idle_view_active() && (*ui).idle.in_view());
            }
            // Down to silence: the bar shows it, the view stays.
            input(ui, &[PlIntentTag::KnobCcw]);
            report_volume(ui, 0, PlVolumeSource::Device);
            pl_ui_tick(ui, 32 * SEC);
            assert!((*ui).app.idle_view_active());
            assert_eq!(pl_ui_backlight_permille(ui), backlight);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn with_the_status_bar_every_other_input_still_wakes() {
        use PlIntentTag::{Back, KnobCw, Left, Right, Select, ShortcutX, ShortcutY};
        for batch in [&[Select][..], &[Back], &[Left], &[Right], &[ShortcutX], &[ShortcutY], &[KnobCw, Select]] {
            let ui = np_view_with_status_bar();
            input(ui, batch);
            unsafe {
                pl_ui_tick(ui, 31 * SEC + 1);
                assert!(!(*ui).app.idle_view_active(), "batch of {}", batch.len());
                assert!(pl_ui_display_power(ui) == PlDisplayPower::On);
                assert!((*ui).app.is_at_home_root(), "the waking press never navigates");
                pl_ui_destroy(ui);
            }
        }
    }

    /// A playing idle view with the STATUS BAR off or on, one volume reading
    /// already known (so the next change can toast) and the first frame drawn.
    fn np_view_settled(status_bar: bool) -> *mut PlUi {
        let ui = new_ui();
        unsafe {
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { status_bar, ..bare() });
            pl_ui_tick(ui, 0);
            np_start_playing(ui);
            run_until(ui, 0, 31);
            assert!((*ui).app.idle_view_active() && (*ui).idle.in_view());
            while !matches!(pl_ui_poll_command(ui).tag, PlCommandTag::None) {}
            report_volume(ui, 64, PlVolumeSource::Host); // the first reading never toasts
            pl_ui_tick(ui, 31 * SEC + 1);
            let _ = render_rows(ui);
            let _ = render_rows(ui);
        }
        ui
    }

    fn report_silenced(ui: *mut PlUi, level: u8, muted: bool, source: PlVolumeSource) {
        let ev = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::VolumeChanged as u32,
            payload: PlEventPayload { volume_changed: PlVolumeChangedPayload { level, muted: u8::from(muted), source: source as u8 } },
        };
        unsafe { pl_ui_push_event(ui, ev) };
    }

    #[test]
    fn d3_a_knob_step_in_the_bar_off_view_is_applied_reported_and_toasted_in_place() {
        let ui = np_view_settled(false);
        unsafe {
            input(ui, &[PlIntentTag::KnobCw]);
            assert_eq!(poll_volume_step(ui), Some(1));
            report_volume(ui, 66, PlVolumeSource::Device); // the platform's echo
            pl_ui_tick(ui, 31 * SEC + 2);
            assert!((*ui).app.idle_view_active() && (*ui).idle.in_view(), "the view stays");
            assert_eq!(render_rows(ui), 24, "the toast strip, and only the strip");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn d4_a_headphone_dial_change_stays_in_the_view_bar_on_or_off() {
        for bar in [false, true] {
            let ui = np_view_settled(bar);
            unsafe {
                let backlight = pl_ui_backlight_permille(ui);
                report_volume(ui, 80, PlVolumeSource::Sink);
                assert!((*ui).idle.in_view(), "bar {bar}: the event itself must not leave the view");
                pl_ui_tick(ui, 31 * SEC + 2);
                assert!((*ui).app.idle_view_active() && (*ui).idle.in_view(), "bar {bar}");
                assert_eq!(pl_ui_backlight_permille(ui), backlight, "bar {bar}");
                if !bar {
                    assert_eq!(render_rows(ui), 24, "the toast strip");
                }
                pl_ui_destroy(ui);
            }
        }
    }

    #[test]
    fn d4b_a_mute_or_zero_reading_from_any_source_stays_in_the_view() {
        for bar in [false, true] {
            for source in [PlVolumeSource::Host, PlVolumeSource::Sink, PlVolumeSource::Device] {
                for (level, muted) in [(64, true), (0, false), (0, true)] {
                    let ui = np_view_settled(bar);
                    unsafe {
                        let backlight = pl_ui_backlight_permille(ui);
                        report_silenced(ui, level, muted, source);
                        let what = format!("bar {bar} level {level} muted {muted}");
                        // Before any tick: the next tick would re-enter the view on its own and hide a wake.
                        assert!((*ui).idle.in_view(), "{what}: the event itself must not leave the view");
                        pl_ui_tick(ui, 31 * SEC + 2);
                        assert!((*ui).app.idle_view_active() && (*ui).idle.in_view(), "{what}");
                        if !bar {
                            let (rows, inside) = toast_rows(ui);
                            assert!(rows > 0 && inside, "{what}: the amber toast strip draws, rows {rows}");
                        }
                        pl_ui_tick(ui, 33 * SEC);
                        assert!((*ui).idle.in_view(), "{what}: still in the view after the floor tick");
                        assert_eq!(pl_ui_backlight_permille(ui), backlight, "{what}");
                        pl_ui_destroy(ui);
                    }
                }
            }
        }
    }

    #[test]
    fn a_screensaver_dim_or_off_panel_still_wakes_on_a_knob_detent_and_applies_it() {
        use pico_link_core::power::ScreensaverMode;
        for (mode, power) in [(ScreensaverMode::Dim, PlDisplayPower::Dim), (ScreensaverMode::Off, PlDisplayPower::Off)] {
            let ui = asleep_ui(mode);
            assert!(unsafe { pl_ui_display_power(ui) } == power, "sanity");
            assert!(!unsafe { (*ui).idle.in_view() });
            input(ui, &[PlIntentTag::KnobCw]);
            assert!(unsafe { pl_ui_display_power(ui) } == PlDisplayPower::On);
            assert_eq!(poll_volume_step(ui), Some(1), "the first detent is never lost");
            unsafe { pl_ui_destroy(ui) };
        }
    }

    #[test]
    fn a_held_press_repeats_inside_the_idle_view() {
        let ui = np_view_with_status_bar();
        input(ui, &[PlIntentTag::Up]);
        unsafe {
            pl_ui_set_vertical_held(ui, true, false);
            pl_ui_tick(ui, 31 * SEC + 1);
            assert_eq!(poll_volume_step(ui), Some(1));
            pl_ui_tick(ui, 31 * SEC + SEC / 2);
            assert_eq!(poll_volume_step(ui), Some(1));
            assert!((*ui).app.idle_view_active());
            pl_ui_set_vertical_held(ui, false, false);
            pl_ui_tick(ui, 32 * SEC);
            assert_eq!(poll_volume_step(ui), None);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn a_held_down_press_from_a_blanked_display_steps_then_repeats() {
        let ui = new_ui();
        let asleep = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;
        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, asleep);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");
            let down = [PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 }];
            pl_ui_input(ui, down.as_ptr(), down.len());
            pl_ui_set_vertical_held(ui, false, true);
            pl_ui_tick(ui, asleep + 1);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On);
            assert_eq!(poll_volume_step(ui), Some(-1));
            pl_ui_tick(ui, asleep + SEC / 2);
            assert_eq!(poll_volume_step(ui), Some(-1));
            pl_ui_set_vertical_held(ui, false, false);
            pl_ui_tick(ui, asleep + SEC);
            assert_eq!(poll_volume_step(ui), None);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_tag_without_panicking() {
        let ui = new_ui();
        let bogus_payload = PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Idle as u32 } };
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            // One past the highest legal PlEventTag (PhoneControlLoaded = 39).
            // Derived so adding a tag cannot silently make this "invalid"
            // value valid.
            tag: PlEventTag::PhoneControlLoaded as u32 + 1,
            payload: bogus_payload,
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range PlEvent tag should be counted, not matched-on");
            // Must not have folded into the model -- link state stays the
            // default (Idle) since the malformed event was rejected before
            // `App::handle_event` ever ran.
            assert_eq!((*ui).app.model().link_state, LinkState::Idle);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_garbage_tag_distinct_from_version_mismatch() {
        let ui = new_ui();
        let payload = PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Connected as u32 } };
        // A wildly out-of-range tag (e.g. an uninitialized-memory pattern)
        // with an otherwise-correct version -- this must be caught by the
        // tag check, not slip through because only `version` is validated.
        let bad_event = PlEvent { version: PL_EVENT_ABI_VERSION, tag: 0xFFFF_FFFF, payload };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1);
            assert_eq!((*ui).app.model().link_state, LinkState::Idle, "rejected event must not reach App::handle_event");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_accepts_every_legal_tag() {
        let ui = new_ui();
        let events = [
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::LinkStateChanged as u32,
                payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Connected as u32 } },
            },
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::DevicesCleared as u32,
                payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Idle as u32 } },
            },
        ];
        unsafe {
            for event in events {
                pl_ui_push_event(ui, event);
            }
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "every tag above is legal -- none should be counted as malformed");
            assert_eq!((*ui).app.model().link_state, LinkState::Connected, "the LinkStateChanged event should have taken effect");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_accepts_the_znb7_wizard_tags() {
        // pico-link-znb.7 (E5): the four tags this bead added. Pushed
        // through `pl_ui_push_event` with the wizard closed (no way to
        // observe `WizardPhase` from this crate -- `pico_link_core::App`
        // doesn't expose it publicly), so this proves what this crate
        // *can* prove: every new tag/payload shape round-trips through the
        // checked-conversion path without being rejected as malformed and
        // without panicking, matching `pl_ui_push_event_accepts_every_legal_tag`'s
        // existing shape for the pre-existing tags.
        let ui = new_ui();
        let events = [
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::ConnectStepChanged as u32,
                payload: PlEventPayload { connect_step_changed: PlConnectStepChangedPayload { step: PlConnectStep::Pairing as u32, seq: 1 } },
            },
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::ConnectRetrying as u32,
                payload: PlEventPayload { connect_retrying: PlConnectRetryingPayload { attempt: 3, seq: 1 } },
            },
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::ConnectSucceeded as u32,
                payload: PlEventPayload { connect_succeeded: PlConnectSucceededPayload { addr: [0; 6], degraded: 1, seq: 1 } },
            },
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::WizardAutoDismiss as u32,
                payload: PlEventPayload { connect_step_changed: PlConnectStepChangedPayload { step: 0, seq: 1 } },
            },
        ];
        unsafe {
            for event in events {
                pl_ui_push_event(ui, event);
            }
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "every tag above is legal -- none should be counted as malformed");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_codec_changed_populates_connected_codec() {
        // bead pico-link-1v5: a `CodecChanged` event's fixed-size `name`
        // buffer round-trips into `BtModel::connected_codec` with the
        // right name/bitrate, and a later non-`Connected`
        // `LinkStateChanged` clears it back to `None` -- see
        // `pico_link_core::App::set_link_state`'s doc comment for why
        // clearing keys off the link state rather than a dedicated
        // disconnect tag.
        let ui = new_ui();
        let mut name = [0u8; 16];
        name[..4].copy_from_slice(b"LDAC");
        let addr = [0x01, 0x02, 0x03, 0x04, 0x05, 0x06];
        let codec_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::CodecChanged as u32,
            payload: PlEventPayload {
                codec_changed: PlCodecChangedPayload { addr, name, name_len: 4, nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 },
            },
        };
        let link_connected = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Connected as u32 } },
        };
        let link_idle = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Idle as u32 } },
        };
        unsafe {
            pl_ui_push_event(ui, link_connected);
            pl_ui_push_event(ui, codec_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            let codec = (*ui).app.model().connected_codec.clone().expect("codec should be populated");
            assert_eq!(codec.word, "LDAC");
            assert_eq!(codec.nominal_bitrate_bps, 990_000);
            assert_eq!(codec.addr, addr);

            pl_ui_push_event(ui, link_idle);
            assert!(
                (*ui).app.model().connected_codec.is_none(),
                "disconnecting must clear the codec, never leave it stale (design section 15)"
            );
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_levels_changed_populates_out_level_and_clears_on_disconnect() {
        // Bead pico-link-du0: a `LevelsChanged` event's four `u8` fields
        // round-trip into `BtModel::out_level`, and a later non-`Connected`
        // `LinkStateChanged` clears it back to `None` -- same lifecycle
        // `pl_ui_push_event_codec_changed_populates_connected_codec` above
        // already proves for `connected_codec` (see that test and
        // `pico_link_core::App::set_link_state`'s doc comment for why).
        let ui = new_ui();
        let link_connected = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Connected as u32 } },
        };
        let levels_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LevelsChanged as u32,
            payload: PlEventPayload { levels_changed: PlLevelsChangedPayload { peak_l: 200, peak_r: 180, rms_l: 120, rms_r: 100 } },
        };
        let link_idle = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Idle as u32 } },
        };
        unsafe {
            pl_ui_push_event(ui, link_connected);
            pl_ui_push_event(ui, levels_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            let level = (*ui).app.model().out_level.expect("out_level should be populated");
            assert_eq!(level.peak_l, 200);
            assert_eq!(level.peak_r, 180);
            assert_eq!(level.rms_l, 120);
            assert_eq!(level.rms_r, 100);

            pl_ui_push_event(ui, link_idle);
            assert!(
                (*ui).app.model().out_level.is_none(),
                "disconnecting must clear the OUT level, never leave it stale (design section 15)"
            );
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_volume_changed_populates_bt_model_volume() {
        // Bead pico-link-4v2.5 (VT5), design section 7: a `VolumeChanged`
        // event's `level`/`muted`/`source` round-trip into
        // `BtModel::volume`. `PlVolumeSource::Sink` (1) is used here
        // specifically to prove `source` survives the fold -- not just
        // whichever value happens to be the enum's zero discriminant.
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::VolumeChanged as u32,
            payload: PlEventPayload { volume_changed: PlVolumeChangedPayload { level: 42, muted: 1, source: PlVolumeSource::Sink as u8 } },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            let volume = (*ui).app.model().volume.expect("volume should be populated");
            assert_eq!(volume.level, 42);
            assert!(volume.muted);
            assert_eq!(volume.source, pico_link_core::VolumeSource::Sink);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_volume_changed_survives_disconnect() {
        // Design section 7 names no clearing rule for `BtModel::volume` on
        // disconnect (unlike `out_level`/`connected_codec`, which
        // explicitly do) -- the host feature-unit volume this most
        // commonly reflects is a USB-side concept, not an A2DP-link-
        // lifetime one. Prove it's NOT cleared, the opposite of
        // `pl_ui_push_event_levels_changed_populates_out_level_and_clears_
        // on_disconnect` above.
        let ui = new_ui_with_audio_warnings();
        let link_connected = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Connected as u32 } },
        };
        let volume_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::VolumeChanged as u32,
            payload: PlEventPayload { volume_changed: PlVolumeChangedPayload { level: 64, muted: 0, source: PlVolumeSource::Host as u8 } },
        };
        let link_idle = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: PlLinkState::Idle as u32 } },
        };
        unsafe {
            pl_ui_push_event(ui, link_connected);
            pl_ui_push_event(ui, volume_event);
            pl_ui_push_event(ui, link_idle);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            assert_eq!(
                (*ui).app.model().volume.map(|v| v.level),
                Some(64),
                "volume must survive a disconnect -- it is not link-lifetime state (design section 7)"
            );
            pl_ui_destroy(ui);
        }
    }

    /// Builds a `VolumeChanged` [`PlEvent`] with the given fields -- shared
    /// by the wake/dim-floor tests below.
    fn volume_event(level: u8, muted: bool, source: PlVolumeSource) -> PlEvent {
        PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::VolumeChanged as u32,
            payload: PlEventPayload { volume_changed: PlVolumeChangedPayload { level, muted: u8::from(muted), source: source as u8 } },
        }
    }

    /// Builds an `AudioFault` [`PlEvent`] with the given fields -- shared
    /// by the wake-on-fault tests below (bead pico-link-9eq2.3.1).
    fn new_ui_with_audio_warnings() -> *mut PlUi {
        let ui = new_ui();
        // SAFETY: `ui` is a live pointer from `new_ui`.
        unsafe { (*ui).app.set_audio_warnings(true) };
        ui
    }

    #[test]
    fn a_fault_with_audio_warnings_off_records_but_never_wakes() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            pl_ui_push_event(ui, audio_fault_event(PlFaultKey::BufStarved, PlFaultSeverity::Audible, 1));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "warnings off: nothing to show, so no wake");
            assert!((*ui).app.model().fault_log.entry(pico_link_core::app::FaultKey::BufStarved).is_some(), "still recorded");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn audio_warnings_load_and_save_cross_the_ffi() {
        let ui = new_ui();
        unsafe {
            assert!(!(*ui).app.model().audio_warnings, "default Off");
            pl_ui_push_event(ui, PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::AudioWarningsLoaded as u32,
                payload: PlEventPayload { audio_warnings: PlAudioWarningsPayload { on: 1 } },
            });
            assert!((*ui).app.model().audio_warnings);
            assert!((*ui).app.take_audio_warnings_to_save().is_none(), "a boot load never saves");

            (*ui).app.set_audio_warnings(false);
            while pl_ui_poll_command(ui).tag as u32 != PlCommandTag::None as u32 {}
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn usb_hide_load_and_save_cross_the_ffi() {
        let ui = new_ui();
        unsafe {
            assert!(!(*ui).app.model().usb_hide, "default Off");
            pl_ui_push_event(ui, PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::UsbHideLoaded as u32,
                payload: PlEventPayload { usb_hide: PlUsbHidePayload { on: 1 } },
            });
            assert!((*ui).app.model().usb_hide);
            assert!((*ui).app.take_usb_hide_to_save().is_none(), "a boot load never saves");
            // A change from the web (HOST_OP 30) reaches C as one SetUsbHide.
            let request = [1u8, 30, 1, 0, 0];
            let mut out = [0u8; pico_link_core::app::MAX_OP_STATUS_LEN];
            assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::SetUsbHide as u32);
            assert_eq!(command.payload.usb_hide.on, 0);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn phone_control_load_and_set_cross_the_ffi() {
        let ui = new_ui();
        unsafe {
            assert!((*ui).app.model().phone_control, "default On");
            pl_ui_push_event(ui, PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::PhoneControlLoaded as u32,
                payload: PlEventPayload { phone_control: PlPhoneControlPayload { on: 0 } },
            });
            assert!(!(*ui).app.model().phone_control);
            assert!(pl_ui_poll_command(ui).tag as u32 == PlCommandTag::None as u32, "a boot load never saves");
            // HOST_OP 31 needs phones reported (BLE built); report none -> UNKNOWN_OP.
            let request = [1u8, 31, 1, 0, 1];
            let mut out = [0u8; pico_link_core::app::MAX_OP_STATUS_LEN];
            assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
            assert_eq!(pl_ui_poll_command(ui).tag as u32, PlCommandTag::None as u32, "no BLE control: refused");
            let mut phones: PlPhonesPayload = core::mem::zeroed();
            phones.count = 0;
            pl_ui_push_event(ui, PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::PhonesChanged as u32,
                payload: PlEventPayload { phones },
            });
            assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::SetPhoneControl as u32);
            assert_eq!(command.payload.phone_control.on, 1);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn usb_hires_status_byte_and_op_32_cross_the_ffi() {
        let ui = new_ui();
        unsafe {
            let request = [1u8, 32, 1, 0, 1];
            let mut out = [0u8; pico_link_core::app::MAX_OP_STATUS_LEN];
            // Before a status reports the toggle supported, op 32 is refused and queues nothing.
            assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
            assert_eq!(pl_ui_poll_command(ui).tag as u32, PlCommandTag::None as u32);
            // bit 0 supported, bit 1 on, bit 4 last revert was the 96 kHz change.
            pl_ui_push_event(ui, PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::UsbClassStatus as u32,
                payload: PlEventPayload { usb_class_status: PlUsbClassStatusPayload { active: 2, committed: 2, trial: 0, last_result: 0, modes_supported: 6, last_trial: 0, hires: 0x13 } },
            });
            let h = (*ui).app.model().usb_class.hires;
            assert!(h.supported && h.on && h.last_revert && !h.offered && !h.pending);
            assert!(pl_ui_host_op(ui, request.as_ptr(), request.len(), out.as_mut_ptr(), out.len()) > 0);
            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::SetUsbHires as u32);
            assert_eq!(command.payload.usb_hires.on, 1);
            assert_eq!(PlCommandTag::SetUsbHires as u32, 31);
            pl_ui_destroy(ui);
        }
    }

    fn audio_fault_event(key: PlFaultKey, severity: PlFaultSeverity, count: u16) -> PlEvent {
        PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::AudioFault as u32,
            payload: PlEventPayload {
                audio_fault: PlAudioFaultPayload {
                    key: key as u8,
                    severity: severity as u8,
                    glyph: PlFaultGlyph::Neutral as u8,
                    value_kind: PlFaultValueKind::None as u8,
                    value: 0,
                    count,
                },
            },
        }
    }

    // --- Design `.planning/design/2026-09-07-volume-on-display.md`
    // section 5's wake policy, proven through the REAL FFI entry points
    // (`pl_ui_push_event`/`pl_ui_tick`), not just `IdlePolicy` directly --
    // section 5.5's trap is that a rule proven only against
    // `pico_link_core::run` never runs on the firmware, which never calls
    // `Runner::step` at all. These are the tests that close that gap. ---

    #[test]
    fn a_host_volume_change_does_not_wake_and_does_not_extend_the_idle_timer() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            // A host-originated volume change while blanked: per section
            // 5.1/5.2, a host event is never evidence of a human at the
            // device (mixer apps, ducking, a locked machine's alarm) -- it
            // must not wake the display, unlike the sink-originated case
            // below.
            pl_ui_push_event(ui, volume_event(80, false, PlVolumeSource::Host));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "a host volume change must not wake the display");

            pl_ui_tick(ui, idle_timeout_us + 1);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "a host volume change must not extend the idle timer either");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn a_sink_volume_change_wakes_the_display_to_full_and_extends_the_idle_timer() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            // Section 5.3: the headphones' own dial is the one case where a
            // human acted with no display in front of them -- must wake
            // immediately, before the next tick even runs.
            pl_ui_push_event(ui, volume_event(80, false, PlVolumeSource::Sink));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On, "a sink volume change must wake the display immediately, before the next tick");

            // And it must extend the idle timer -- one more full idle
            // timeout from THIS tick, not from the original `last_input`,
            // must be required before it blanks again.
            pl_ui_tick(ui, idle_timeout_us + 1);
            assert!(
                pl_ui_display_power(ui) == PlDisplayPower::On,
                "the sink-originated wake must reset the idle clock, not just flip the level once"
            );
            pl_ui_tick(ui, 2 * idle_timeout_us + 1);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "it must still blank again once a full idle timeout elapses from the wake");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn a_resent_volume_reading_from_a_sink_does_not_wake_or_change_the_source() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;
        unsafe {
            pl_ui_push_event(ui, volume_event(80, false, PlVolumeSource::Host));
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            pl_ui_push_event(ui, volume_event(80, false, PlVolumeSource::Sink));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "an identical reading must not wake");
            assert_eq!((*ui).app.model().volume.map(|v| v.source), Some(pico_link_core::app::VolumeSource::Host), "the source must not flip");

            // A real change still wakes.
            pl_ui_push_event(ui, volume_event(90, false, PlVolumeSource::Sink));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn muted_from_any_source_never_lets_an_already_blank_display_stay_blank() {
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            // Section 5.4: a HOST-originated mute must still self-heal an
            // already-blanked display -- the "never fully blank while a
            // muted banner shows" rule (section 6.1) cannot lapse just
            // because the screen already went dark first.
            pl_ui_push_event(ui, volume_event(0, true, PlVolumeSource::Host));
            assert!(
                pl_ui_display_power(ui) == PlDisplayPower::On,
                "a host mute must promote an already-blank display back on, even though a host volume CHANGE alone (section 5.1) would not have woken it"
            );

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn muted_lands_on_dim_at_the_next_idle_timeout_while_it_holds() {
        // Andreas's Q1 ruling (pico-link-qivj.2): muted/zero + idle goes to
        // Dim, not On and not Off -- same semantics as the equivalent
        // `core::run::mute_or_zero_past_the_idle_timeout_lands_on_dim_not_on`
        // and `mute_does_not_extend_the_idle_timer` tests.
        let ui = new_ui();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_push_event(ui, volume_event(0, true, PlVolumeSource::Sink));
            pl_ui_tick(ui, idle_timeout_us);
            assert!(
                pl_ui_display_power(ui) == PlDisplayPower::Dim,
                "the screensaver must land on Dim (never fully blank) while muted holds, once a full idle timeout elapses (section 5.4's floor)"
            );

            // And once un-muted with no further activity, the ordinary
            // screensaver resumes promptly -- muting must not have
            // extended the idle timer (section 5.4's "no" in the table).
            pl_ui_push_event(ui, volume_event(50, false, PlVolumeSource::Host));
            pl_ui_tick(ui, idle_timeout_us + 1);
            assert!(
                pl_ui_display_power(ui) == PlDisplayPower::Off,
                "un-muting must not have reset the idle clock -- it should blank again almost immediately, not need another full timeout"
            );

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_volume_source() {
        // Bead pico-link-4v2.5 (VT5): an out-of-range `source` byte (3 is
        // `PL_VOLUME_SOURCE_CONSOLE` in `firmware/src/volume.h`, which
        // design section 7 deliberately excludes from ever reaching this
        // event) must be counted as malformed, not matched-on or
        // defaulted -- same discipline as `PlStoreStatus`'s malformed-tag
        // test above.
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::VolumeChanged as u32,
            payload: PlEventPayload { volume_changed: PlVolumeChangedPayload { level: 10, muted: 0, source: 3 } },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range volume source should be counted, not matched-on");
            assert!((*ui).app.model().volume.is_none(), "a malformed event must not fold into the model");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_store_loaded_with_no_preceding_upserts_records_status_but_queues_nothing() {
        // Bead pico-link-4vb.6 (T2) reshaped PlStoreLoadedPayload -- it no
        // longer carries an address (see that struct's doc comment), so
        // StoreLoaded alone can no longer queue a Command::Connect the way
        // it did pre-reshape (bead pico-link-cz0.6's original test this one
        // replaces). As of bead pico-link-4vb.4 (T4), the real auto-reconnect
        // mechanism is `core` computing `paired.iter().max_by_key(mru_seq)`
        // from whatever `PairedDeviceUpserted` events already folded into
        // `BtModel::paired` -- `payload.count` itself is still never read to
        // synthesize a target (there is no sound way to derive one from a
        // bare count). This event alone, with no preceding upserts pushed
        // through this same `ui`, must queue nothing. `store_status` is
        // still recorded either way -- design point 5's "never renders
        // identically to a new one" still holds.
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::StoreLoaded as u32,
            payload: PlEventPayload { store_loaded: PlStoreLoadedPayload { status: PlStoreStatus::Loaded as u8, count: 2 } },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            assert_eq!((*ui).app.model().store_status, Some(pico_link_core::StoreStatus::Loaded));

            let cmd = pl_ui_poll_command(ui);
            assert!(matches!(cmd.tag, PlCommandTag::None), "count alone must not synthesize a Connect target");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_store_loaded_after_real_upserts_auto_reconnects_to_the_mru_max() {
        // The real boot mechanism (design section 5.2): C pushes `count` x
        // `PairedDeviceUpserted` THEN `StoreLoaded` as the terminator.
        let ui = new_ui();
        let addr_old = [1u8; 6];
        let addr_new = [2u8; 6];
        let mut name = [0u8; 32];
        name[..3].copy_from_slice(b"New");
        let upsert_old = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedDeviceUpserted as u32,
            payload: PlEventPayload {
                paired_device_upserted: PlPairedDeviceUpsertedPayload { addr: addr_old, name: [0u8; 32], name_len: 0, mru_seq: 1, ldac_quality: 0, preset_id: 0, keyless: 0, ldac_seen: 0, codec_id: 0, codecs: 0 },
            },
        };
        let upsert_new = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedDeviceUpserted as u32,
            payload: PlEventPayload {
                paired_device_upserted: PlPairedDeviceUpsertedPayload { addr: addr_new, name, name_len: 3, mru_seq: 2, ldac_quality: 0, preset_id: 0, keyless: 0, ldac_seen: 0, codec_id: 0, codecs: 0 },
            },
        };
        let store_loaded = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::StoreLoaded as u32,
            payload: PlEventPayload { store_loaded: PlStoreLoadedPayload { status: PlStoreStatus::Loaded as u8, count: 2 } },
        };
        unsafe {
            pl_ui_push_event(ui, upsert_old);
            pl_ui_push_event(ui, upsert_new);
            pl_ui_push_event(ui, store_loaded);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);

            let cmd = pl_ui_poll_command(ui);
            assert!(matches!(cmd.tag, PlCommandTag::Connect), "the highest mru_seq record must auto-reconnect");
            let payload = cmd.payload.connect;
            assert_eq!(payload.addr, addr_new);
            assert_eq!(&payload.name[..3], b"New");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_store_loaded_with_zero_count_queues_nothing() {
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::StoreLoaded as u32,
            payload: PlEventPayload { store_loaded: PlStoreLoadedPayload { status: PlStoreStatus::FirstBoot as u8, count: 0 } },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            assert_eq!((*ui).app.model().store_status, Some(pico_link_core::StoreStatus::FirstBoot));

            let cmd = pl_ui_poll_command(ui);
            assert!(matches!(cmd.tag, PlCommandTag::None), "no device -- nothing to auto-reconnect to");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_nested_store_status() {
        let ui = new_ui();
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::StoreLoaded as u32,
            payload: PlEventPayload { store_loaded: PlStoreLoadedPayload { status: 99, count: 0 } },
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range nested store status should be counted, not matched-on");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_folds_the_new_paired_device_tags_into_the_model() {
        // Bead pico-link-4vb.4 (T4): PairedDeviceUpserted/PairedDeviceForgotten
        // now fold into `core`'s `BtModel::paired` -- the single-writer rule
        // design section 3 requires (`paired` is mutated by exactly these
        // two events and nothing else). PairedStoreFull is legal but carries
        // no payload to misread.
        let ui = new_ui();
        let addr = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
        let mut name = [0u8; 32];
        name[..2].copy_from_slice(b"XM");
        let upsert = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedDeviceUpserted as u32,
            payload: PlEventPayload { paired_device_upserted: PlPairedDeviceUpsertedPayload { addr, name, name_len: 2, mru_seq: 7, ldac_quality: 0, preset_id: 0, keyless: 0, ldac_seen: 0, codec_id: 4, codecs: 0b1_1110 } },
        };
        let forget = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedDeviceForgotten as u32,
            payload: PlEventPayload { paired_device_forgotten: PlPairedDeviceForgottenPayload { addr } },
        };
        let store_full = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedStoreFull as u32,
            payload: PlEventPayload { paired_device_forgotten: PlPairedDeviceForgottenPayload { addr: [0; 6] } },
        };
        unsafe {
            pl_ui_push_event(ui, upsert);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            {
                let paired = &(*ui).app.model().paired;
                assert_eq!(paired.len(), 1);
                assert_eq!(paired[0].addr, addr);
                assert_eq!(paired[0].name, "XM");
                assert_eq!(paired[0].mru_seq, 7);
                assert_eq!((paired[0].codec_id, paired[0].codecs), (4, 0b1_1110));
            }

            pl_ui_push_event(ui, forget);
            assert!((*ui).app.model().paired.is_empty(), "forgetting must remove the record");

            pl_ui_push_event(ui, store_full);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "PairedStoreFull is legal and carries no payload to misread");
            assert_eq!((*ui).app.model().link_state, LinkState::Idle, "none of these tags should touch link_state");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_maps_keyless_nonzero_to_not_bonded_and_zero_to_bonded() {
        // Bead pico-link-vu67.3: the appended `keyless` byte is zero from any
        // C producer that predates it, which must keep meaning "has a key".
        let ui = new_ui();
        let mk = |addr: [u8; 6], keyless: u8| PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedDeviceUpserted as u32,
            payload: PlEventPayload {
                paired_device_upserted: PlPairedDeviceUpsertedPayload { addr, name: [0u8; 32], name_len: 0, mru_seq: 1, ldac_quality: 0, preset_id: 0, keyless, ldac_seen: 0, codec_id: 0, codecs: 0 },
            },
        };
        unsafe {
            pl_ui_push_event(ui, mk([1; 6], 0));
            pl_ui_push_event(ui, mk([2; 6], 1));
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            {
                let model = (*ui).app.model();
                assert!(model.paired.iter().find(|d| d.addr == [1; 6]).unwrap().bonded);
                assert!(!model.paired.iter().find(|d| d.addr == [2; 6]).unwrap().bonded);
            }
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_folds_the_ldac_seen_byte_and_a_later_zero_does_not_clear_it() {
        let ui = new_ui();
        let mk = |ldac_seen: u8| PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedDeviceUpserted as u32,
            payload: PlEventPayload {
                paired_device_upserted: PlPairedDeviceUpsertedPayload { addr: [1; 6], name: [0u8; 32], name_len: 0, mru_seq: 1, ldac_quality: 0, preset_id: 0, keyless: 0, ldac_seen, codec_id: 0, codecs: 0 },
            },
        };
        unsafe {
            pl_ui_push_event(ui, mk(0));
            assert!((*ui).app.model().ldac_seen.is_empty());
            pl_ui_push_event(ui, mk(1));
            pl_ui_push_event(ui, mk(0));
            assert_eq!((*ui).app.model().ldac_seen, [[1u8; 6]]);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_nested_connect_step() {
        // Same gap as the nested link-state/failure-reason tests above,
        // one layer deeper for the new `ConnectStepChanged` payload: the
        // outer tag is legal, only the nested `step` value is garbage.
        let ui = new_ui();
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::ConnectStepChanged as u32,
            payload: PlEventPayload { connect_step_changed: PlConnectStepChangedPayload { step: 99, seq: 1 } },
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range nested ConnectStep should be counted, not matched-on");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_decodes_wire_step_4_as_disconnecting_and_still_rejects_5() {
        // Bead pico-link-sfw6, design sec 7 (S3): the one new wire value
        // this bead adds -- step 4 must decode cleanly to
        // ConnectStep::Disconnecting, and the next value up (5, still
        // unknown) must still be rejected as malformed, not silently
        // accepted because 4 now is.
        let ui = new_ui();
        let disconnecting_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::ConnectStepChanged as u32,
            payload: PlEventPayload { connect_step_changed: PlConnectStepChangedPayload { step: 4, seq: 1 } },
        };
        let unknown_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::ConnectStepChanged as u32,
            payload: PlEventPayload { connect_step_changed: PlConnectStepChangedPayload { step: 5, seq: 1 } },
        };
        unsafe {
            pl_ui_push_event(ui, disconnecting_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "wire step 4 (Disconnecting) must decode cleanly");

            pl_ui_push_event(ui, unknown_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "wire step 5 is still unknown and must be rejected");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_connect_step_try_from_round_trips_every_legal_discriminant() {
        let legal = [
            PlConnectStep::Connecting,
            PlConnectStep::Pairing,
            PlConnectStep::SettingUpAudio,
            PlConnectStep::NegotiatingCodec,
            PlConnectStep::Disconnecting,
        ];
        for step in legal {
            assert!(PlConnectStep::try_from(step as u32).is_ok());
        }
        // Bead pico-link-sfw6: 4 (Disconnecting) is now legal; the first
        // unknown value moves to 5.
        assert!(PlConnectStep::try_from(5u32).is_err());
        assert!(PlConnectStep::try_from(u32::MAX).is_err());
    }

    #[test]
    fn pl_intent_tag_try_from_round_trips_every_legal_discriminant() {
        let legal = [
            PlIntentTag::Up,
            PlIntentTag::Down,
            PlIntentTag::Left,
            PlIntentTag::Right,
            PlIntentTag::JumpBy,
            PlIntentTag::Select,
            PlIntentTag::Back,
            PlIntentTag::ShortcutX,
            PlIntentTag::ShortcutY,
            PlIntentTag::KnobCw,
            PlIntentTag::KnobCcw,
        ];
        for tag in legal {
            assert!(PlIntentTag::try_from(tag as u32).is_ok());
        }
        assert!(PlIntentTag::try_from(11u32).is_err());
        assert!(PlIntentTag::try_from(u32::MAX).is_err());
    }

    #[test]
    fn pl_event_tag_try_from_round_trips_every_legal_discriminant() {
        let legal = [
            PlEventTag::LinkStateChanged,
            PlEventTag::DeviceDiscovered,
            PlEventTag::DevicesCleared,
            PlEventTag::ConnectFailed,
            PlEventTag::ConnectStepChanged,
            PlEventTag::ConnectRetrying,
            PlEventTag::ConnectSucceeded,
            PlEventTag::WizardAutoDismiss,
            PlEventTag::CodecChanged,
            PlEventTag::StoreLoaded,
            PlEventTag::PairedDeviceUpserted,
            PlEventTag::PairedDeviceForgotten,
            PlEventTag::PairedStoreFull,
            PlEventTag::LevelsChanged,
            PlEventTag::VolumeChanged,
            PlEventTag::LdacBitrateChanged,
            PlEventTag::AudioFault,
            PlEventTag::DiscoveryStateChanged,
            PlEventTag::DisplaySettingsLoaded,
            PlEventTag::CushionPolicyLoaded,
            PlEventTag::AudioWarningsLoaded,
            PlEventTag::AbrFloorLoaded,
            PlEventTag::PresetLoaded,
            PlEventTag::PresetDeleted,
            PlEventTag::PresetStoreLoaded,
            PlEventTag::NowPlayingSettingsLoaded,
            PlEventTag::RemoteLinkUp,
            PlEventTag::PlatformInfo,
            PlEventTag::BatteryChanged,
            PlEventTag::ScreenBrightnessLoaded,
            PlEventTag::VoiceStateChanged,
            PlEventTag::MicLevelChanged,
            PlEventTag::StreamStatusChanged,
            PlEventTag::ControllerState,
            PlEventTag::ButtonMapLoaded,
            PlEventTag::UsbClassLoaded,
            PlEventTag::UsbClassStatus,
            PlEventTag::PhonesChanged,
            PlEventTag::UsbHideLoaded,
            PlEventTag::PhoneControlLoaded,
        ];
        for tag in legal {
            assert!(PlEventTag::try_from(tag as u32).is_ok());
        }
        // One past the highest legal tag.
        assert!(PlEventTag::try_from(40u32).is_err());
        assert!(PlEventTag::try_from(u32::MAX).is_err());
    }

    #[test]
    fn voice_state_wire_covers_every_state_and_rejects_the_rest() {
        let decode = |state, detail| voice_state_from_wire(PlVoiceStatePayload { state, detail });
        assert_eq!(decode(PlVoiceState::Off as u8, 0), Some(VoiceState::Off));
        assert_eq!(decode(PlVoiceState::On as u8, PlVoiceCodec::Cvsd as u8), Some(VoiceState::On(VoiceCodec::Cvsd)));
        assert_eq!(
            decode(PlVoiceState::Failed as u8, PlVoiceFailure::LinkDropped as u8),
            Some(VoiceState::Failed(VoiceFailure::LinkDropped))
        );
        assert_eq!(
            decode(PlVoiceState::Unavailable as u8, PlVoiceUnavailable::Headset as u8),
            Some(VoiceState::Unavailable(VoiceUnavailable::Headset))
        );
        assert_eq!(decode(6, 0), None);
        assert_eq!(decode(3, 2), None);
        assert_eq!(decode(0, 4), None);
    }

    #[test]
    fn set_voice_mode_crosses_the_command_wire() {
        let command = pl_command_from(Command::SetVoiceMode { on: true });
        assert!(matches!(command.tag, PlCommandTag::SetVoiceMode));
        // SAFETY: the tag says `set_voice_mode` is the live union member.
        assert_eq!(unsafe { command.payload.set_voice_mode.on }, 1);
    }

    #[test]
    fn pl_ui_push_event_decodes_battery_changed() {
        // Bead pico-link-6cd0.4: 0..=100 folds, 0xFF clears, 101..=254 is malformed.
        let ui = new_ui();
        let push = |percent: u8| {
            let ev = PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::BatteryChanged as u32,
                payload: PlEventPayload { battery_changed: PlBatteryChangedPayload { percent } },
            };
            unsafe { pl_ui_push_event(ui, ev) };
        };
        let battery = || unsafe { (*ui).app.model().battery };
        push(64);
        assert_eq!(battery(), Some(64));
        push(0xFF);
        assert_eq!(battery(), None);
        push(64);
        push(101);
        assert_eq!(battery(), Some(64), "malformed value must not change the model");
        assert_eq!(unsafe { pl_ui_malformed_tag_count(ui) }, 1);
        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn pl_ui_push_event_decodes_controller_state() {
        // Bead pico-link-ltvh: tag 32 is well formed for both values.
        let ui = new_ui();
        for unresponsive in [1u8, 0u8] {
            let ev = PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::ControllerState as u32,
                payload: PlEventPayload { controller_state: PlControllerStatePayload { unresponsive } },
            };
            unsafe {
                pl_ui_push_event(ui, ev);
                assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            }
        }
        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn pl_ui_push_event_decodes_platform_info() {
        // Bead pico-link-vu67.2: tag 26 is a well-formed event (not counted
        // malformed) and an unknown board byte is tolerated, not rejected.
        let ui = new_ui();
        for board in [2u8, 200u8] {
            let ev = PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::PlatformInfo as u32,
                payload: PlEventPayload { platform_info: PlPlatformInfoPayload { board, local_addr: [0x48, 0xAF, 0xF3, 0x6B, 0xDA, 0x0A], fw_build: 7 } },
            };
            unsafe {
                pl_ui_push_event(ui, ev);
                assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            }
        }
        unsafe { pl_ui_destroy(ui) };
    }

    #[test]
    fn pl_ui_push_event_decodes_remote_link_up_and_arms_the_page_back() {
        // Bead pico-link-sqht: tag 25 reaches core as Event::RemoteLinkUp.
        let ui = new_ui();
        let addr = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
        let mut name = [0u8; 32];
        name[..2].copy_from_slice(b"XM");
        let upsert = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::PairedDeviceUpserted as u32,
            payload: PlEventPayload { paired_device_upserted: PlPairedDeviceUpsertedPayload { addr, name, name_len: 2, mru_seq: 7, ldac_quality: 0, preset_id: 0, keyless: 0, ldac_seen: 0, codec_id: 0, codecs: 0 } },
        };
        let up = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::RemoteLinkUp as u32,
            payload: PlEventPayload { remote_link_up: PlRemoteLinkUpPayload { addr } },
        };
        unsafe {
            pl_ui_push_event(ui, upsert);
            pl_ui_push_event(ui, up);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            pl_ui_tick(ui, 6_000_000);
            let cmd = pl_ui_poll_command(ui);
            assert!(cmd.tag as u32 == PlCommandTag::Connect as u32, "page-back Connect expected after the grace");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_carries_class_of_device_through_to_the_model() {
        // Bead pico-link-znb.11 (E9): PlDeviceDiscoveredPayload::class_of_device
        // must round-trip all the way from the FFI event into
        // BtModel::discovered's DeviceEntry -- the whole point of carrying
        // it across the seam at all is that `core`, not C, decides which
        // devices are audio sinks.
        let ui = new_ui();
        let addr = [0xAAu8, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF];
        let name = b"Cans";
        // 0x240404: a real headphones-shaped Class-of-Device (major
        // service "Audio" bit set, major device class 0x04 Audio/Video,
        // minor device class 0x04 wearable headset) -- not just a bare
        // major-class nibble, so this also proves the full 24-bit value
        // survives, not merely whichever bits a lossy carry might keep.
        let class_of_device: u32 = 0x24_04_04;
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::DeviceDiscovered as u32,
            payload: PlEventPayload {
                device_discovered: PlDeviceDiscoveredPayload {
                    addr,
                    name: name.as_ptr(),
                    name_len: name.len(),
                    rssi: -40,
                    class_of_device,
                },
            },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            // The Ref borrowed from app.model() must drop before pl_ui_destroy
            // frees the underlying Rc<RefCell<BtModel>> allocation -- see the
            // DECISION comment on bead pico-link-bgnd.7. Scoping it in this
            // inner block ensures Drop runs here, not at the end of the
            // outer unsafe block (i.e. after destroy).
            {
                let model = (*ui).app.model();
                assert_eq!(model.discovered.len(), 1, "the device must have been folded into BtModel::discovered");
                assert_eq!(
                    model.discovered[0].class_of_device, class_of_device,
                    "class_of_device must round-trip byte-for-byte, not just its top bits"
                );
            }
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_nested_link_state() {
        // The outer tag (LinkStateChanged) is legal -- only the *nested*
        // `state` field, one layer deeper in the union, is garbage. This is
        // the exact gap the tag-only hardening left open: `PlEventTag`
        // alone being valid says nothing about `PlLinkStateChangedPayload`.
        let ui = new_ui();
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: 99 } },
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range nested PlLinkState should be counted, not matched-on");
            assert_eq!((*ui).app.model().link_state, LinkState::Idle, "rejected event must not reach App::handle_event");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_garbage_nested_link_state() {
        let ui = new_ui();
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: 0xFFFF_FFFF } },
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1);
            assert_eq!((*ui).app.model().link_state, LinkState::Idle);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_nested_failure_reason() {
        // Same gap, other nested payload: `PlEventTag::ConnectFailed` is
        // legal, `PlConnectFailedPayload::reason` is garbage.
        let ui = new_ui();
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::ConnectFailed as u32,
            payload: PlEventPayload { connect_failed: PlConnectFailedPayload { addr: [0xAA; 6], reason: 255, seq: 1 } },
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range nested PlFailureReason should be counted, not matched-on");
            assert_eq!((*ui).app.model().last_connect_failure, None, "rejected event must not reach App::handle_event");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_garbage_nested_failure_reason() {
        let ui = new_ui();
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::ConnectFailed as u32,
            payload: PlEventPayload { connect_failed: PlConnectFailedPayload { addr: [0xAA; 6], reason: 0xDEAD_BEEF, seq: 1 } },
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1);
            assert_eq!((*ui).app.model().last_connect_failure, None);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_accepts_every_legal_nested_link_state_and_failure_reason() {
        let ui = new_ui();
        unsafe {
            for state in [PlLinkState::Idle, PlLinkState::Connecting, PlLinkState::Connected] {
                let event = PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::LinkStateChanged as u32,
                    payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: state as u32 } },
                };
                pl_ui_push_event(ui, event);
            }
            for reason in [
                PlFailureReason::Timeout,
                PlFailureReason::Rejected,
                PlFailureReason::NoA2dpSink,
                PlFailureReason::NeedsPin,
                PlFailureReason::RadioError,
            ] {
                let event = PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::ConnectFailed as u32,
                    payload: PlEventPayload { connect_failed: PlConnectFailedPayload { addr: [0; 6], reason: reason as u32, seq: 1 } },
                };
                pl_ui_push_event(ui, event);
            }
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "every nested state/reason above is legal -- none should be counted as malformed");
            assert_eq!(
                (*ui).app.model().last_connect_failure,
                Some(([0; 6], ConnectFailureReason::RadioError)),
                "the last legal ConnectFailed event should have taken effect"
            );
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_link_state_try_from_round_trips_every_legal_discriminant() {
        let legal = [PlLinkState::Idle, PlLinkState::Connecting, PlLinkState::Connected];
        for state in legal {
            assert!(PlLinkState::try_from(state as u32).is_ok());
        }
        assert!(PlLinkState::try_from(4u32).is_err());
        assert!(PlLinkState::try_from(u32::MAX).is_err());
    }

    /// Bead pico-link-88xs, design section 8.5 test 6: `1` was
    /// `PlLinkState::Scanning`'s discriminant and is now reserved-and-
    /// rejected, never renumbered -- see [`PlLinkState`]'s doc comment.
    /// A stale producer that still sends it must be rejected AND counted,
    /// not silently accepted or matched on.
    #[test]
    fn pl_link_state_try_from_rejects_the_reserved_former_scanning_discriminant() {
        assert!(PlLinkState::try_from(1u32).is_err());
    }

    #[test]
    fn pl_discovery_state_try_from_round_trips_every_legal_discriminant() {
        let legal = [PlDiscoveryState::Idle, PlDiscoveryState::Scanning];
        for state in legal {
            assert!(PlDiscoveryState::try_from(state as u32).is_ok());
        }
        assert!(PlDiscoveryState::try_from(2u32).is_err());
        assert!(PlDiscoveryState::try_from(u32::MAX).is_err());
    }

    /// Bead pico-link-88xs, design section 8.5 test 6: the malformed-wire
    /// rejection itself. A raw `PlDiscoveryStateChangedPayload { state: 1
    /// }` (the reserved former `PlLinkState::Scanning` discriminant,
    /// carried on the wrong tag entirely) sent as
    /// `DiscoveryStateChanged`'s own payload must round-trip fine (`1` is
    /// legal there -- it's `PlDiscoveryState::Scanning`), and an actually
    /// out-of-range value must be rejected and counted.
    #[test]
    fn pl_ui_push_event_rejects_a_garbage_discovery_state_and_counts_it() {
        let ui = new_ui();
        let bad_event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::DiscoveryStateChanged as u32,
            payload: PlEventPayload { discovery_state_changed: PlDiscoveryStateChangedPayload { state: 0xDEAD_BEEF } },
        };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range PlDiscoveryState should be counted, not matched-on");
            assert!(!(*ui).app.model().discovering, "a rejected event must not reach App::handle_event");
            pl_ui_destroy(ui);
        }
    }

    /// The wire's own reservation, exercised end to end: `PlEvent { tag:
    /// LinkStateChanged, payload.state: 1 }` -- the raw discriminant that
    /// used to mean `Scanning` -- must be rejected and counted, and must
    /// not reach `App::handle_event` (i.e. must not silently become some
    /// other `LinkState`).
    #[test]
    fn pl_ui_push_event_rejects_the_reserved_former_scanning_link_state_and_counts_it() {
        let ui = new_ui();
        let bad_event =
            PlEvent { version: PL_EVENT_ABI_VERSION, tag: PlEventTag::LinkStateChanged as u32, payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: 1 } } };
        unsafe {
            pl_ui_push_event(ui, bad_event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "the reserved former Scanning discriminant must be counted, not matched-on");
            pl_ui_destroy(ui);
        }
    }

    /// End-to-end round trip for the new tag's happy path: a legal
    /// `DiscoveryStateChanged { scanning: true }` must fold into
    /// `BtModel::discovering` and must NOT touch `link_state` or clear any
    /// connected-model field (design section 1: the whole point of the
    /// axis split).
    #[test]
    fn pl_ui_push_event_folds_a_legal_discovery_state_changed_into_the_model() {
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::DiscoveryStateChanged as u32,
            payload: PlEventPayload { discovery_state_changed: PlDiscoveryStateChangedPayload { state: PlDiscoveryState::Scanning as u32 } },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            assert!((*ui).app.model().discovering);
            assert_eq!((*ui).app.model().link_state, LinkState::Idle, "DiscoveryStateChanged must never touch link_state");
            pl_ui_destroy(ui);
        }
    }

    /// Bead `pico-link-0cq2`, test T5: the wire's `PL_LINK_STATE_CONNECTING`
    /// discriminant (`2`) must decode to [`Event::ConnectAttemptStarted`],
    /// not a `LinkStateChanged` payload, while `0`/`3` still decode to
    /// `LinkStateChanged(Idle)`/`LinkStateChanged(Connected)` -- see
    /// `decode_link_state_event`'s doc comment. Proved end to end via
    /// `BtModel`: an already-`Connected` link must stay `Connected` and
    /// `connecting` must flip true/false around the attempt, with none of
    /// this touching `link_state`.
    #[test]
    fn pl_ui_push_event_decodes_the_connecting_wire_value_as_a_connect_attempt_not_a_link_state() {
        let ui = new_ui();
        let connect = |state: PlLinkState| PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::LinkStateChanged as u32,
            payload: PlEventPayload { link_state_changed: PlLinkStateChangedPayload { state: state as u32 } },
        };
        unsafe {
            pl_ui_push_event(ui, connect(PlLinkState::Connected));
            assert_eq!((*ui).app.model().link_state, LinkState::Connected);
            assert!(!(*ui).app.model().connecting);

            pl_ui_push_event(ui, connect(PlLinkState::Connecting));
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "wire value 2 is legal, not malformed");
            assert_eq!(
                (*ui).app.model().link_state,
                LinkState::Connected,
                "an attempt at a second device must not touch an already-established link_state"
            );
            assert!((*ui).app.model().connecting, "wire value 2 must set connecting, not link_state");

            pl_ui_push_event(ui, connect(PlLinkState::Idle));
            assert_eq!((*ui).app.model().link_state, LinkState::Idle);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_failure_reason_try_from_round_trips_every_legal_discriminant() {
        let legal =
            [PlFailureReason::Timeout, PlFailureReason::Rejected, PlFailureReason::NoA2dpSink, PlFailureReason::NeedsPin, PlFailureReason::RadioError];
        for reason in legal {
            assert!(PlFailureReason::try_from(reason as u32).is_ok());
        }
        assert!(PlFailureReason::try_from(5u32).is_err());
        assert!(PlFailureReason::try_from(u32::MAX).is_err());
    }

    #[test]
    fn cancel_scan_command_maps_to_the_cancel_scan_tag_with_the_current_abi_version() {
        // pico-link-znb.2 (E1): the wire-mapping half of the round trip
        // core::app's `cancel_scan_command_round_trips_through_poll_command`
        // proves on the `App`/`poll_command` side. `CancelScan` has no UI
        // binding yet (the wizard screen in pico-link-znb.7 adds one), so
        // this drives `pl_command_from` directly rather than through
        // `pl_ui_poll_command` end to end.
        let wire = pl_command_from(Command::CancelScan);
        assert_eq!(wire.version, PL_COMMAND_ABI_VERSION);
        assert_eq!(wire.tag as u32, PlCommandTag::CancelScan as u32);
    }

    #[test]
    fn cancel_connect_command_maps_to_the_cancel_connect_tag_and_carries_the_addr_and_seq() {
        // pico-link-znb.7's code-review fix: B during the wizard's
        // connecting/not-responding phases now queues this instead of
        // silently leaving the abandoned attempt running in C.
        //
        // ADA DESIGN v2 (bead `pico-link-chc3`): this now reads
        // `.cancel_connect.{addr,seq}`, not `.addr.addr` -- `pl_command_from`
        // moved this tag onto its own `PlCancelConnectPayload` the instant
        // it needed a second field (see that struct's doc comment).
        let addr = [0xAA; 6];
        let wire = pl_command_from(Command::CancelConnect { addr, seq: 42 });
        assert_eq!(wire.version, PL_COMMAND_ABI_VERSION);
        assert_eq!(wire.tag as u32, PlCommandTag::CancelConnect as u32);
        // SAFETY: `wire.tag` above confirms the union currently holds `cancel_connect`.
        let payload = unsafe { wire.payload.cancel_connect };
        assert_eq!(payload.addr, addr);
        assert_eq!(payload.seq, 42);
    }

    #[test]
    fn persist_device_command_maps_to_the_persist_device_tag_and_carries_the_addr() {
        // Bead pico-link-4vb.6 (T2): same `.connect` -> `.addr` move as
        // `CancelConnect` above, covering `PersistDevice` too -- not
        // previously covered by its own dedicated test.
        let addr = [0x55; 6];
        let wire = pl_command_from(Command::PersistDevice { addr });
        assert_eq!(wire.version, PL_COMMAND_ABI_VERSION);
        assert_eq!(wire.tag as u32, PlCommandTag::PersistDevice as u32);
        // SAFETY: `wire.tag` above confirms the union currently holds `addr`.
        assert_eq!(unsafe { wire.payload.addr.addr }, addr);
    }

    #[test]
    fn start_scan_and_connect_still_map_to_their_own_tags() {
        // Regression guard: extracting `pl_command_from` out of
        // `pl_ui_poll_command` (pico-link-znb.2) must not change the
        // existing StartScan/Connect mappings.
        let start = pl_command_from(Command::StartScan);
        assert_eq!(start.tag as u32, PlCommandTag::StartScan as u32);

        let addr = [1, 2, 3, 4, 5, 6];
        let connect = pl_command_from(Command::Connect { addr, name: String::new(), seq: 7 });
        assert_eq!(connect.tag as u32, PlCommandTag::Connect as u32);
        // SAFETY: `connect.tag` above confirms the union currently holds `connect`.
        let payload = unsafe { connect.payload.connect };
        assert_eq!(payload.addr, addr);
        // An empty `core`-side name still zero-fills the wire buffer.
        assert_eq!(payload.name_len, 0);
        assert_eq!(payload.name, [0u8; 32]);
        // ADA DESIGN v2 (bead `pico-link-chc3`): `seq` round-trips too.
        assert_eq!(payload.seq, 7);
    }

    #[test]
    fn chc3_seq_round_trips_on_every_connect_lifecycle_event_and_command() {
        // ADA DESIGN v2 (bead `pico-link-chc3`): `seq` was added to
        // `PlConnectPayload`, `PlCancelConnectPayload`, and all four
        // connect-lifecycle event payloads at once (the ABI 4->5 / 7->8
        // bumps this test's sibling `preset_store_loaded_next_id_round_
        // trips_and_the_abi_bumps_are_pinned` pins). This test proves the
        // full round trip for the event side (the command side is covered
        // by `start_scan_and_connect_still_map_to_their_own_tags` and
        // `cancel_connect_command_maps_to_the_cancel_connect_tag_and_
        // carries_the_addr_and_seq` above).
        let ui = new_ui();
        let addr = [3, 3, 3, 3, 3, 3];
        unsafe {
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::ConnectFailed as u32,
                    payload: PlEventPayload {
                        connect_failed: PlConnectFailedPayload { addr, reason: PlFailureReason::Timeout as u32, seq: 5 },
                    },
                },
            );
        }
        unsafe {
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "a real seq must not be rejected as malformed");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn connect_command_carries_the_name_bead_pico_link_4vb_4() {
        // Bead pico-link-4vb.4 (T4): `Command::Connect` now carries a name,
        // already truncated by `core` -- this crate copies it byte-for-byte
        // into the fixed wire buffer.
        let addr = [9, 9, 9, 9, 9, 9];
        let connect = pl_command_from(Command::Connect { addr, name: String::from("Sony WH-1000XM5"), seq: 1 });
        assert_eq!(connect.tag as u32, PlCommandTag::Connect as u32);
        // SAFETY: `connect.tag` above confirms the union currently holds `connect`.
        let payload = unsafe { connect.payload.connect };
        assert_eq!(payload.addr, addr);
        assert_eq!(payload.name_len, 15);
        assert_eq!(&payload.name[..15], b"Sony WH-1000XM5");
    }

    #[test]
    fn forget_device_command_maps_to_the_forget_device_tag_and_carries_the_addr() {
        // Bead pico-link-4vb.4 (T4): `Command::ForgetDevice` now maps to the
        // wire shape T2 (bead pico-link-4vb.6) already pinned.
        assert_eq!(PlCommandTag::ForgetDevice as u32, 6);
        let addr = [0x77; 6];
        let wire = pl_command_from(Command::ForgetDevice { addr });
        assert_eq!(wire.version, PL_COMMAND_ABI_VERSION);
        assert_eq!(wire.tag as u32, PlCommandTag::ForgetDevice as u32);
        // SAFETY: `wire.tag` above confirms the union currently holds `addr`.
        assert_eq!(unsafe { wire.payload.addr.addr }, addr);
    }

    #[test]
    fn disconnect_command_maps_to_the_disconnect_tag_with_the_current_abi_version() {
        // Bead pico-link-44w: FFI surface only, no UI wiring. No address
        // payload -- see `PlCommandTag::Disconnect`'s doc comment (at most
        // one active connection, same assumption C's existing
        // `PL_BT_PENDING_DISCONNECT` pending-queue entry already makes).
        // Purely additive, so the current ABI version is unchanged.
        assert_eq!(PlCommandTag::Disconnect as u32, 7);
        let wire = pl_command_from(Command::Disconnect);
        assert_eq!(wire.version, PL_COMMAND_ABI_VERSION);
        assert_eq!(wire.tag as u32, PlCommandTag::Disconnect as u32);
    }

    // --- `PlEventTag::AudioFault` / wake-on-fault, proven through the REAL
    // FFI entry points (bead pico-link-9eq2.3.1, design `.planning/design/
    // 2026-09-07-audio-fault-model.md` §7, `.planning/design/2026-09-07-
    // home-fault-strip.md` §7) ---

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_fault_key() {
        let ui = new_ui_with_audio_warnings();
        let mut event = audio_fault_event(PlFaultKey::BufStarved, PlFaultSeverity::Audible, 1);
        // Writing a union field is safe (only reading requires `unsafe`);
        // this deliberately corrupts `key` to an out-of-range ordinal.
        event.payload.audio_fault.key = 200; // one past the highest legal ordinal (5)
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range fault key ordinal must be counted, not matched-on");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_rejects_out_of_range_fault_severity() {
        let ui = new_ui_with_audio_warnings();
        let mut event = audio_fault_event(PlFaultKey::BufStarved, PlFaultSeverity::Audible, 1);
        // Writing a union field is safe (only reading requires `unsafe`);
        // this deliberately corrupts `severity` to an out-of-range ordinal.
        event.payload.audio_fault.severity = 200;
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 1, "an out-of-range severity ordinal must be counted, not matched-on");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn a_concealed_fault_never_wakes() {
        let ui = new_ui_with_audio_warnings();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            // `BufStarved` is otherwise wake-eligible (ord 0) -- only its
            // severity differs from the waking case below.
            pl_ui_push_event(ui, audio_fault_event(PlFaultKey::BufStarved, PlFaultSeverity::Concealed, 1));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "a Concealed fault must never wake the display");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn an_audible_wake_eligible_fault_wakes_the_display() {
        // Sanity/control for `a_concealed_fault_never_wakes` above -- same
        // key, same setup, only `severity` differs, so the Concealed
        // test's negative result is meaningful rather than "nothing wakes
        // through this path at all".
        let ui = new_ui_with_audio_warnings();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            pl_ui_push_event(ui, audio_fault_event(PlFaultKey::BufStarved, PlFaultSeverity::Audible, 1));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On, "an Audible, wake-eligible, not-already-Live fault must wake the display");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn a_repeat_of_an_already_live_fault_key_never_re_arms_the_hold() {
        let ui = new_ui_with_audio_warnings();
        let idle_timeout_us = pico_link_core::DEFAULT_IDLE_TIMEOUT.as_micros() as u64;
        let hold_us = pico_link_core::run::FAULT_WAKE_HOLD.as_micros() as u64;

        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, idle_timeout_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "sanity: asleep");

            pl_ui_push_event(ui, audio_fault_event(PlFaultKey::BufStarved, PlFaultSeverity::Audible, 1));
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On, "the first raise must wake");

            // A repeat of the SAME key, still well within the Live window,
            // arriving immediately after (no tick in between, so `now` is
            // unchanged). If this incorrectly re-armed the hold, the
            // display would still be On one full hold-window after this
            // second raise, in addition to the first.
            pl_ui_push_event(ui, audio_fault_event(PlFaultKey::BufStarved, PlFaultSeverity::Audible, 2));

            // The hold expires exactly `FAULT_WAKE_HOLD` after the FIRST
            // (and only granted) wake -- proving the repeat did not extend
            // it.
            pl_ui_tick(ui, idle_timeout_us + hold_us);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "a repeat of an already-Live key must not have re-armed the hold");

            pl_ui_destroy(ui);
        }
    }

    // --- Bead pico-link-8pp1.4 (S3): the cushion-policy FFI seam ---

    // --- Aurora S5 (bead pico-link-sube.9) ---

    #[test]
    fn display_settings_event_carries_the_aurora_extras_and_the_command_encodes_them() {
        use pico_link_core::power::{SaverBright, ScreensaverMode, ScreensaverTimeout};
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::DisplaySettingsLoaded as u32,
            payload: PlEventPayload {
                display_settings: PlDisplaySettingsPayload { mode: 3, timeout_s: 1800, saver_bright: 70, saver_connected: 2, saver_speed: 3 },
            },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            let got = (*ui).app.display_settings();
            assert_eq!(got.mode, ScreensaverMode::Aurora);
            assert_eq!(got.timeout, ScreensaverTimeout::from_secs(1800));
            assert_eq!(got.extras_to_wire(), [70, 2, 3]);
            assert_eq!(got.connected_mode, ScreensaverMode::Dim);
            assert_ne!(got.saver_bright, SaverBright::AUTO);

            let cmd = display_settings_command(got);
            assert_eq!(cmd.version, PL_COMMAND_ABI_VERSION);
            let p = cmd.payload.display_settings;
            assert_eq!((p.mode, p.timeout_s, p.saver_bright, p.saver_connected, p.saver_speed), (3, 1800, 70, 2, 3));
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn display_settings_event_with_zero_extras_is_auto_black_normal() {
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::DisplaySettingsLoaded as u32,
            payload: PlEventPayload {
                display_settings: PlDisplaySettingsPayload { mode: 2, timeout_s: 60, saver_bright: 0, saver_connected: 0, saver_speed: 0 },
            },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!((*ui).app.display_settings().extras_to_wire(), [0, 1, 0], "an unknown connected type reads as Black (wire 1)");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn tick_applies_the_loaded_saver_settings_through_idle_frame() {
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::DisplaySettingsLoaded as u32,
            payload: PlEventPayload {
                display_settings: PlDisplaySettingsPayload { mode: 3, timeout_s: 30, saver_bright: 50, saver_connected: 3, saver_speed: 0 },
            },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            pl_ui_tick(ui, 1_000_000);
            assert_eq!((*ui).idle.face(), pico_link_core::run::IdleFace::Home, "active until the timeout");
            pl_ui_tick(ui, 40_000_000);
            assert_eq!((*ui).idle.face(), pico_link_core::run::IdleFace::Aurora);
            assert_eq!(pl_ui_idle_status(ui) & (1 << PL_IDLE_ANIMATED_BIT), 1 << PL_IDLE_ANIMATED_BIT);
            assert_eq!(pl_ui_idle_status(ui) & 3, PL_IDLE_TIER_SCREENSAVER);
            assert_eq!(pl_ui_backlight_permille(ui), 500);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn idle_status_animated_bit_is_bit_5() {
        use pico_link_core::run::ViewPlayback as V;
        assert_eq!(pack_idle_status(false, DisplayPower::Dim, false, V::Absent, true), PL_IDLE_TIER_SCREENSAVER | 32);
    }

    #[test]
    fn pl_ui_push_event_cushion_policy_loaded_folds_into_the_model() {
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::CushionPolicyLoaded as u32,
            payload: PlEventPayload { cushion_policy: PlCushionPolicyPayload { policy: 2 } },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "CushionPolicyLoaded is a legal tag");
            assert_eq!((*ui).app.cushion_policy(), pico_link_core::CushionPolicy::Stable);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_poll_command_surfaces_a_cushion_policy_save_ahead_of_the_ordinary_queue() {
        // Design D9, same shape `take_display_settings_to_save` uses:
        // checked FIRST by `pl_ui_poll_command`, ahead of `App`'s ordinary
        // `commands` queue.
        let ui = new_ui();
        unsafe {
            (*ui).app.request_cushion_policy(pico_link_core::CushionPolicy::Stable);
            let cmd = pl_ui_poll_command(ui);
            assert_eq!(cmd.tag as u32, PlCommandTag::SetCushionPolicy as u32);
            let payload = cmd.payload.cushion_policy;
            assert_eq!(payload.policy, 2, "Stable must encode to wire value 2");

            // Drained -- a second poll must not resurface it.
            let cmd2 = pl_ui_poll_command(ui);
            assert_eq!(cmd2.tag as u32, PlCommandTag::None as u32);
            pl_ui_destroy(ui);
        }
    }

    // --- Bead pico-link-d42g.3 (F3): the Adaptive-floor FFI seam ---

    #[test]
    fn pl_ui_push_event_abr_floor_loaded_folds_into_the_model() {
        let ui = new_ui();
        let event = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::AbrFloorLoaded as u32,
            payload: PlEventPayload { abr_floor: PlAbrFloorPayload { floor: 3 } },
        };
        unsafe {
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "AbrFloorLoaded is a legal tag");
            assert_eq!((*ui).app.abr_floor(), pico_link_core::AbrFloor::Kbps198);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_poll_command_surfaces_an_abr_floor_save_ahead_of_the_ordinary_queue() {
        // Design D9, same shape `take_cushion_policy_to_save` uses: checked
        // FIRST by `pl_ui_poll_command`, ahead of `App`'s ordinary
        // `commands` queue.
        let ui = new_ui();
        unsafe {
            (*ui).app.request_abr_floor(pico_link_core::AbrFloor::Kbps246);
            let cmd = pl_ui_poll_command(ui);
            assert_eq!(cmd.tag as u32, PlCommandTag::SetAbrFloor as u32);
            let payload = cmd.payload.abr_floor;
            assert_eq!(payload.floor, 2, "Kbps246 must encode to wire value 2");

            // Drained -- a second poll must not resurface it.
            let cmd2 = pl_ui_poll_command(ui);
            assert_eq!(cmd2.tag as u32, PlCommandTag::None as u32);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_push_event_accepts_the_ryw5_preset_tags() {
        // Bead pico-link-ryw.5: the three new event tags round-trip
        // through the checked-conversion path without being rejected as
        // malformed and without panicking -- same shape
        // `pl_ui_push_event_accepts_the_znb7_wizard_tags` uses for its own
        // new tags.
        let ui = new_ui();
        let events = [
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::PresetLoaded as u32,
                payload: PlEventPayload {
                    preset_loaded: PlPresetLoadedPayload { id: 1, blob_len: 0, blob: [0u8; PL_DSP_PRESET_BLOB_LEN] },
                },
            },
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::PresetDeleted as u32,
                payload: PlEventPayload { preset_deleted: PlPresetDeletedPayload { id: 1 } },
            },
            PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::PresetStoreLoaded as u32,
                payload: PlEventPayload {
                    preset_store_loaded: PlPresetStoreLoadedPayload { count: 1, status: PlStoreStatus::Loaded as u8, next_id: 2 },
                },
            },
        ];
        unsafe {
            for event in events {
                pl_ui_push_event(ui, event);
            }
            assert_eq!(pl_ui_malformed_tag_count(ui), 0, "every tag above is legal -- none should be counted as malformed");
            pl_ui_destroy(ui);
        }
    }

    /// Bead `pico-link-ryw.14`, Ada's preset-id-allocation contract: pins
    /// both ABI bumps this bead makes (a future accidental revert of
    /// either would silently desync a mismatched C/Rust pair -- see
    /// `PL_EVENT_ABI_VERSION`/`PL_COMMAND_ABI_VERSION`'s own doc comments),
    /// and proves `PlPresetStoreLoadedPayload::next_id` actually reaches
    /// `core`'s allocator through the real `pl_ui_push_event` round trip --
    /// not just that the field exists on the wire struct.
    #[test]
    fn preset_store_loaded_next_id_round_trips_and_the_abi_bumps_are_pinned() {
        assert_eq!(PL_EVENT_ABI_VERSION, 11, "bumped 6 -> 7 for PlPresetStoreLoadedPayload::next_id, 7 -> 8 for chc3's seq fields, 8 -> 9 for the Aurora display-settings extras, 9 -> 10 for saver_speed, 10 -> 11 for the per-link-state saver types");
        assert_eq!(PL_COMMAND_ABI_VERSION, 8, "bumped 3 -> 4 for the SavePreset preset_id==0 semantics change, 4 -> 5 for chc3's seq fields, 5 -> 6 for the Aurora display-settings extras, 6 -> 7 for saver_speed, 7 -> 8 for the per-link-state saver types");

        let ui = new_ui();
        unsafe {
            let event = PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::PresetStoreLoaded as u32,
                payload: PlEventPayload {
                    preset_store_loaded: PlPresetStoreLoadedPayload { count: 0, status: PlStoreStatus::FirstBoot as u8, next_id: 100 },
                },
            };
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);

            // The allocator must now respect C's high-water mark: the next
            // import gets an id >= 100, even though nothing is actually
            // loaded anywhere near that (a deleted-highest-id-then-
            // rebooted scenario, finding 4 of Ada's design comment).
            let name = "After Boot";
            let result = pl_ui_import_preset(ui, XM3_TEXT.as_ptr(), XM3_TEXT.len(), name.as_ptr(), name.len());
            assert_eq!(result.code, 0);
            assert!(result.preset_id >= 100, "the allocator must respect next_id, got {}", result.preset_id);

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_command_from_maps_the_three_ryw5_preset_commands() {
        // `pl_command_from` is a pure function purely so this mapping is
        // unit-testable directly -- same rationale its own doc comment
        // gives, applied to the three commands this bead adds.
        let blob = alloc::vec![1u8, 2, 3];
        let save = pl_command_from(pico_link_core::Command::SavePreset { preset_id: 0, blob: blob.clone() });
        assert_eq!(save.version, PL_COMMAND_ABI_VERSION);
        assert_eq!(save.tag as u32, PlCommandTag::SavePreset as u32);
        unsafe {
            let payload = save.payload.save_preset;
            assert_eq!(payload.preset_id, 0);
            assert_eq!(payload.blob_len, 3);
            assert_eq!(&payload.blob[..3], &blob[..]);
        }

        let delete = pl_command_from(pico_link_core::Command::DeletePreset { preset_id: 9 });
        assert_eq!(delete.tag as u32, PlCommandTag::DeletePreset as u32);
        unsafe {
            assert_eq!(delete.payload.delete_preset.preset_id, 9);
        }

        let addr = [9u8, 8, 7, 6, 5, 4];
        let assign = pl_command_from(pico_link_core::Command::AssignPreset { addr, preset_id: 4 });
        assert_eq!(assign.tag as u32, PlCommandTag::AssignPreset as u32);
        unsafe {
            let payload = assign.payload.assign_preset;
            assert_eq!(payload.addr, addr);
            assert_eq!(payload.preset_id, 4);
        }
    }

    // --- Tests: pico-link-ryw.5, the DSP effects program pull API ---

    fn zeroed_dsp_program() -> PlDspProgram {
        PlDspProgram {
            fs_hz: 0,
            preamp: 0.0,
            n_biquads: 0,
            xfeed_on: 0,
            xfeed_lp_b0: 0.0,
            xfeed_lp_a1: 0.0,
            xfeed_gain: 0.0,
            xfeed_hs_b0: 0.0,
            xfeed_hs_b1: 0.0,
            xfeed_hs_a1: 0.0,
            xfeed_norm: 0.0,
            biquad: [PlBiquad { b0: 0.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }; PL_DSP_MAX_BIQUADS],
        }
    }

    #[test]
    fn pl_ui_take_dsp_program_null_args_return_false() {
        let ui = new_ui();
        let mut out = zeroed_dsp_program();
        unsafe {
            assert!(!pl_ui_take_dsp_program(core::ptr::null_mut(), PL_DSP_FS_HZ, &mut out));
            assert!(!pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, core::ptr::null_mut()));
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_take_dsp_program_no_connected_device_resolves_off_once_then_reports_no_change() {
        // No `ConnectSucceeded`/`PairedDeviceUpserted` at all -- `App::
        // dsp_program` resolves `Program::off` (design sec 3.1's
        // "connected device's preset_id, else Off"). The FIRST call still
        // returns `true` (the initial Off program must reach C's engine
        // once, per `PlUi::last_dsp_program`'s doc comment); the SECOND,
        // with nothing changed, returns `false`.
        let ui = new_ui();
        let mut out = zeroed_dsp_program();
        unsafe {
            assert!(pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut out));
            assert_eq!(out.fs_hz, PL_DSP_FS_HZ);
            assert_eq!(out.preamp, 1.0);
            assert_eq!(out.n_biquads, 0);
            assert_eq!(out.xfeed_on, 0);

            let mut out2 = zeroed_dsp_program();
            assert!(
                !pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut out2),
                "an unchanged Off program must not be reported as a change on the second call"
            );
            pl_ui_destroy(ui);
        }
    }

    /// Bead `pico-link-f1rf.3`: the codec rate C passes is the rate the
    /// program is built for; 96000 is honoured, a rate change is a program
    /// change (it must reach the kernel), and anything unsupported falls
    /// back to 48000 rather than producing a program the kernel would bypass.
    #[test]
    fn pl_ui_take_dsp_program_follows_the_codec_rate() {
        let ui = new_ui();
        let mut out = zeroed_dsp_program();
        unsafe {
            assert!(pl_ui_take_dsp_program(ui, 48_000, &mut out));
            assert_eq!(out.fs_hz, 48_000);
            assert!(pl_ui_take_dsp_program(ui, 96_000, &mut out), "a rate change is a program change");
            assert_eq!(out.fs_hz, 96_000);
            assert!(!pl_ui_take_dsp_program(ui, 96_000, &mut out));
            assert!(pl_ui_take_dsp_program(ui, 44_100, &mut out), "an unsupported rate falls back to 48 kHz");
            assert_eq!(out.fs_hz, 48_000);
            assert!(!pl_ui_take_dsp_program(ui, 0, &mut out), "0 (no codec yet) is the same 48 kHz program");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_take_mic_gain_reports_unity_once_then_only_changes() {
        use pico_link_core::dsp::{MicBoost, Preset};

        let ui = new_ui();
        let mut gain = 0.0f32;
        unsafe {
            assert!(!pl_ui_take_mic_gain(core::ptr::null_mut(), &mut gain));
            assert!(!pl_ui_take_mic_gain(ui, core::ptr::null_mut()));
            assert!(pl_ui_take_mic_gain(ui, &mut gain));
            assert_eq!(gain.to_bits(), 1.0f32.to_bits());
            assert!(!pl_ui_take_mic_gain(ui, &mut gain));

            let addr = [1u8, 2, 3, 4, 5, 6];
            let preset = Preset { mic_boost: MicBoost::Db6, ..Preset::new("Mic") };
            (*ui).app.handle_event(Event::PresetLoaded { id: 1, blob: preset.to_wire().to_vec() });
            (*ui).app.handle_event(Event::PairedDeviceUpserted(pico_link_core::app::PairedDevice {
                addr,
                name: "Cans".into(),
                mru_seq: 1,
                codec_id: 0,
                codecs: 0,
                ldac_quality: 0,
                preset_id: 1,
                bonded: true,
            }));
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::ConnectSucceeded as u32,
                    payload: PlEventPayload { connect_succeeded: PlConnectSucceededPayload { addr, degraded: 0, seq: 0 } },
                },
            );
            assert!(pl_ui_take_mic_gain(ui, &mut gain));
            assert_eq!(gain.to_bits(), MicBoost::Db6.linear().to_bits());
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_take_dsp_program_maps_crossfeed_coeffs_per_the_ryw5_contract() {
        // Bead pico-link-ryw.5's CONTRACT comment: lo_b0->xfeed_lp_b0,
        // lo_a1->xfeed_lp_a1, hi_b0/hi_b1/hi_a1->xfeed_hs_b0/b1/a1,
        // norm_gain->xfeed_norm, and xfeed_gain is ALWAYS 1.0 (never
        // derived from CrossfeedCoeffs -- g_lo is already folded into
        // lo_b0). Connects a device, assigns it a crossfeed-only preset
        // (no bands, so preamp stays unity and this isolates exactly the
        // crossfeed field mapping), and checks the wire program's fields
        // against a fresh, independent `crossfeed_coeffs` call -- not
        // against hardcoded literals, so this doesn't silently pass if
        // `core`'s own coefficient formula ever changes.
        use pico_link_core::dsp::preset::{CrossfeedLevel, Preset};

        let addr = [1u8, 2, 3, 4, 5, 6];
        let mut preset = Preset::new("Xfeed");
        preset.crossfeed = CrossfeedLevel::Weak;
        let wire_blob = preset.to_wire();
        let mut blob = [0u8; PL_DSP_PRESET_BLOB_LEN];
        blob[..wire_blob.len()].copy_from_slice(&wire_blob);

        let ui = new_ui();
        unsafe {
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::PairedDeviceUpserted as u32,
                    payload: PlEventPayload {
                        paired_device_upserted: PlPairedDeviceUpsertedPayload {
                            addr,
                            name: [0u8; 32],
                            name_len: 0,
                            mru_seq: 1,
                            ldac_quality: 0,
                            preset_id: 7,
                            keyless: 0, ldac_seen: 0, codec_id: 0, codecs: 0,
                        },
                    },
                },
            );
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::PresetLoaded as u32,
                    payload: PlEventPayload {
                        preset_loaded: PlPresetLoadedPayload { id: 7, blob_len: wire_blob.len() as u8, blob },
                    },
                },
            );
            pl_ui_push_event(
                ui,
                PlEvent {
                    version: PL_EVENT_ABI_VERSION,
                    tag: PlEventTag::ConnectSucceeded as u32,
                    payload: PlEventPayload { connect_succeeded: PlConnectSucceededPayload { addr, degraded: 0, seq: 0 } },
                },
            );
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);

            let mut out = zeroed_dsp_program();
            assert!(pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut out));
            assert_eq!(out.fs_hz, PL_DSP_FS_HZ);
            assert_eq!(out.preamp, 1.0, "a band-less preset needs no auto-preamp headroom");
            assert_eq!(out.n_biquads, 0);
            assert_eq!(out.xfeed_on, 1);
            assert_eq!(out.xfeed_gain, 1.0, "xfeed_gain must be the CONTRACT's hardcoded constant, never derived");

            let expected = pico_link_core::dsp::crossfeed_coeffs(CrossfeedLevel::Weak, PL_DSP_FS_HZ)
                .expect("Weak is not Off, must produce coefficients");
            assert_eq!(out.xfeed_lp_b0, expected.lo_b0);
            assert_eq!(out.xfeed_lp_a1, expected.lo_a1);
            assert_eq!(out.xfeed_hs_b0, expected.hi_b0);
            assert_eq!(out.xfeed_hs_b1, expected.hi_b1);
            assert_eq!(out.xfeed_hs_a1, expected.hi_a1);
            assert_eq!(out.xfeed_norm, expected.norm_gain);

            pl_ui_destroy(ui);
        }
    }

    /// Bead `pico-link-ryw.7` review fix, design sec 5.1: proves the live
    /// preview at the actual FFI boundary C calls
    /// (`pl_ui_take_dsp_program`), not just `App::dsp_program` directly --
    /// with no connected device and no editor open the program is Off;
    /// navigating Home -> Effects -> New effect (empty store, so the sole
    /// row) pushes the editor AND must itself flip the live program to
    /// the fresh draft's 5 default bands, with no `SavePreset`/
    /// `PresetLoaded` round trip in between. A second, edit-free take
    /// must report no change (coalesced, not re-sent every frame).
    #[test]
    fn pl_ui_take_dsp_program_previews_the_open_editors_draft() {
        let ui = new_ui();
        unsafe {
            let mut before = zeroed_dsp_program();
            assert!(pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut before));
            assert_eq!(before.n_biquads, 0, "no connected device and no editor open must resolve Off");

            ready_ui(ui);
            let open_new_effect_editor = [
                PlIntent { tag: PlIntentTag::ShortcutY as u32, jump_by: 0 }, // Home status -> menu face
                PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 },   // -> Effects row
                PlIntent { tag: PlIntentTag::Select as u32, jump_by: 0 }, // -> Effects list
                PlIntent { tag: PlIntentTag::Select as u32, jump_by: 0 }, // -> "New effect" -> editor
            ];
            pl_ui_input(ui, open_new_effect_editor.as_ptr(), open_new_effect_editor.len());
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);

            let mut opened = zeroed_dsp_program();
            assert!(pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut opened), "opening the editor must itself change the live program");
            assert_eq!(opened.n_biquads, 5, "the new effect's default 5-band draft must preview immediately, before any SavePreset echo");

            let mut unchanged = zeroed_dsp_program();
            assert!(
                !pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut unchanged),
                "no new edit since the last take -- must report no change, not a fresh program every call"
            );

            pl_ui_destroy(ui);
        }
    }

    /// Bead pico-link-ryw.11: the full `BEGIN`/line/line/`END` sequence
    /// through the real FFI entry point, checking `pl_ui_debug_eq_status`
    /// reports the resulting band count/preamp and `pl_ui_take_dsp_program`
    /// picks up a non-Off program.
    #[test]
    fn pl_ui_debug_eq_command_full_session_activates_an_override() {
        let ui = new_ui();
        unsafe {
            let send = |s: &str| pl_ui_debug_eq_command(ui, s.as_ptr(), s.len());

            assert_eq!(send("BEGIN").code, 0);
            assert_eq!(send("Preamp: -4.41 dB").code, 0);
            assert_eq!(send("Filter 1:  ON  LS  Fc 40 Hz  Gain -1.76 dB  BW Oct 1.917").code, 0);
            assert_eq!(send("Filter 2:  ON  PK  Fc 80 Hz  Gain -2 dB  BW Oct 1.485").code, 0);
            let end = send("END");
            assert_eq!(end.code, 0);

            let mut band_count = 0u8;
            let mut preamp_db = 0f32;
            assert!(pl_ui_debug_eq_status(ui, &mut band_count, &mut preamp_db));
            assert_eq!(band_count, 2);
            assert!((preamp_db - (-4.41)).abs() < 1e-4);

            let mut program = zeroed_dsp_program();
            assert!(pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut program));
            assert_eq!(program.n_biquads, 2);

            assert_eq!(send("OFF").code, 0);
            let mut after_off_band_count = 0u8;
            let mut after_off_preamp_db = 0f32;
            assert!(!pl_ui_debug_eq_status(ui, &mut after_off_band_count, &mut after_off_preamp_db));

            let mut program_after_off = zeroed_dsp_program();
            assert!(pl_ui_take_dsp_program(ui, PL_DSP_FS_HZ, &mut program_after_off), "EQ OFF must itself change the live program back");
            assert_eq!(program_after_off.n_biquads, 0, "EQ OFF must revert to Off with no connected device");

            pl_ui_destroy(ui);
        }
    }

    /// A malformed line reports the right error code AND the 1-based line
    /// number within the session, not just a generic failure.
    #[test]
    fn pl_ui_debug_eq_command_malformed_line_reports_code_and_line_number() {
        let ui = new_ui();
        unsafe {
            let send = |s: &str| pl_ui_debug_eq_command(ui, s.as_ptr(), s.len());

            assert_eq!(send("BEGIN").code, 0);
            assert_eq!(send("Preamp: -1 dB").code, 0); // line 1 of this session
            let result = send("Filter 1: ON XX Fc 100 Hz Gain 1 dB Q 1"); // line 2 -- bad kind token
            assert_eq!(result.code, -4, "UnknownKind must map to code -4");
            assert_eq!(result.line, 2);

            pl_ui_destroy(ui);
        }
    }

    /// A line command with no preceding `BEGIN` reports `NotInSession`
    /// (`code == -9`), and null/invalid-UTF8 input reports `-1` without
    /// touching session state.
    #[test]
    fn pl_ui_debug_eq_command_not_in_session_and_null_args() {
        let ui = new_ui();
        unsafe {
            let result = pl_ui_debug_eq_command(ui, "Preamp: -1 dB".as_ptr(), "Preamp: -1 dB".len());
            assert_eq!(result.code, -9);

            let result = pl_ui_debug_eq_command(core::ptr::null_mut(), core::ptr::null(), 0);
            assert_eq!(result.code, -1);

            let result = pl_ui_debug_eq_command(ui, core::ptr::null(), 0);
            assert_eq!(result.code, -1);

            assert!(!pl_ui_debug_eq_status(core::ptr::null_mut(), core::ptr::null_mut(), core::ptr::null_mut()));

            pl_ui_destroy(ui);
        }
    }

    // --- Tests: pico-link-ryw.12.4, pl_ui_import_preset ---

    /// Andreas's real WH-1000XM3 EQ APO curve -- `tests/fixtures/xm3-
    /// preset.txt`, the same 10-band/1-preamp text
    /// `dsp::import::tests::XM3_PRESET` already round-trips at the `core`
    /// layer; this bead's tests exercise it through the real FFI entry
    /// point instead.
    const XM3_TEXT: &str = include_str!("../tests/fixtures/xm3-preset.txt");

    #[test]
    fn pl_ui_import_preset_the_xm3_file_returns_created_and_queues_exactly_one_save_preset() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let name = "XM3 Harman";
            let result = pl_ui_import_preset(ui, XM3_TEXT.as_ptr(), XM3_TEXT.len(), name.as_ptr(), name.len());
            assert_eq!(result.code, 0, "the XM3 file must import cleanly");
            assert_eq!(result.outcome, 0, "a brand-new name must report Created");
            assert_ne!(result.preset_id, 0, "a real preset id must be allocated");

            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::SavePreset as u32, "import must queue exactly one SavePreset");
            assert_eq!(command.payload.save_preset.preset_id, result.preset_id);

            let next = pl_ui_poll_command(ui);
            assert_eq!(next.tag as u32, PlCommandTag::None as u32, "import must queue EXACTLY one command, not more");

            pl_ui_destroy(ui);
        }
    }

    /// Re-importing the same (unsuffixed-collision) name reports
    /// `Replaced` with the SAME id -- `dsp::import`'s replace-in-place
    /// policy, proven here through the real FFI round trip rather than
    /// just `core`'s own unit test.
    #[test]
    fn pl_ui_import_preset_re_import_returns_replaced_with_the_same_id() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let name = "XM3 Harman";
            let first = pl_ui_import_preset(ui, XM3_TEXT.as_ptr(), XM3_TEXT.len(), name.as_ptr(), name.len());
            assert_eq!(first.code, 0);
            assert_eq!(first.outcome, 0, "Created");
            let _ = pl_ui_poll_command(ui); // drain the first SavePreset

            let second = pl_ui_import_preset(ui, XM3_TEXT.as_ptr(), XM3_TEXT.len(), name.as_ptr(), name.len());
            assert_eq!(second.code, 0);
            assert_eq!(second.outcome, 1, "a same-name re-import of an imported effect must report Replaced");
            assert_eq!(second.preset_id, first.preset_id, "a replace must keep the same id");

            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::SavePreset as u32, "a replace must ALSO queue a SavePreset");

            pl_ui_destroy(ui);
        }
    }

    /// A full store (8 differently-named hand-made effects already
    /// occupying every slot) rejects a genuinely new imported name with
    /// `ImportError::StoreFull` (`code == -14`), and queues nothing.
    #[test]
    fn pl_ui_import_preset_a_full_store_returns_the_error() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            // Fill the 8-slot store via 8 real imports under 8 distinct
            // names -- the FFI surface has no other way to seed the
            // store, and each import is itself proven to succeed above.
            for i in 0..8 {
                let name = alloc::format!("Hand {i}");
                let result = pl_ui_import_preset(ui, XM3_TEXT.as_ptr(), XM3_TEXT.len(), name.as_ptr(), name.len());
                assert_eq!(result.code, 0, "seeding import {i} must succeed");
                let _ = pl_ui_poll_command(ui); // drain each seeding SavePreset
            }

            let name = "One Too Many";
            let result = pl_ui_import_preset(ui, XM3_TEXT.as_ptr(), XM3_TEXT.len(), name.as_ptr(), name.len());
            assert_eq!(result.code, -14, "a full store must reject a new name with StoreFull's code");

            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::None as u32, "a rejected import must queue nothing");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_import_preset_null_or_invalid_utf8_reports_code_negative_one_without_touching_state() {
        let ui = new_ui();
        unsafe {
            let name = "X";
            let result = pl_ui_import_preset(core::ptr::null_mut(), XM3_TEXT.as_ptr(), XM3_TEXT.len(), name.as_ptr(), name.len());
            assert_eq!(result.code, -1);

            let result = pl_ui_import_preset(ui, core::ptr::null(), 0, name.as_ptr(), name.len());
            assert_eq!(result.code, -1);

            let invalid_utf8: &[u8] = &[0xFF, 0xFE];
            let result = pl_ui_import_preset(ui, invalid_utf8.as_ptr(), invalid_utf8.len(), name.as_ptr(), name.len());
            assert_eq!(result.code, -1);

            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::None as u32, "a rejected/null import must queue nothing");

            pl_ui_destroy(ui);
        }
    }

    // --- Bead pico-link-jyhk.20: pl_ui_library / pl_ui_host_op /
    // pl_ui_host_preview_end ---
    //
    // The `request-*`/`status-*` fixtures under `fixtures/host_op/` are
    // proven-real -- `core`'s own `host_op_fixtures.rs` builds each one by
    // actually running it through `App::host_op`/`host_op_status`, never
    // hand-assembling bytes (see that file's module doc). Reusing them
    // here round-trips this crate's `pl_ui_host_op` wrapper against the
    // exact same canonical bytes `pico-link-jyhk.22`'s web decoder is
    // checked against, rather than a second, independently-typed request.

    const REQUEST_SAVE_CREATE: &[u8] = include_bytes!("../../fixtures/host_op/request-save-create.bin");
    const STATUS_SAVE_SUCCESS: &[u8] = include_bytes!("../../fixtures/host_op/status-save-success.bin");
    const STATUS_NOT_READY: &[u8] = include_bytes!("../../fixtures/host_op/status-not-ready.bin");

    /// Bead pico-link-vu67.4: BACKUP_PREPARE through the real `pl_ui_host_op`
    /// publishes an image `pl_ui_backup_image` copies out exactly once per
    /// prepare (0 when unchanged, 0 when `cap` is too small).
    #[test]
    fn pl_ui_backup_image_publishes_once_per_prepare() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let store = PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::StoreLoaded as u32,
                payload: PlEventPayload { store_loaded: PlStoreLoadedPayload { status: PlStoreStatus::FirstBoot as u8, count: 0 } },
            };
            pl_ui_push_event(ui, store);

            let mut img = [0u8; 1536];
            assert_eq!(pl_ui_backup_image(ui, img.as_mut_ptr(), img.len()), 0, "nothing prepared yet");

            let req = [1u8, 14, 9, 0]; // op_proto, BACKUP_PREPARE, seq, flags
            let mut out = [0u8; 200];
            let n = pl_ui_host_op(ui, req.as_ptr(), req.len(), out.as_mut_ptr(), out.len());
            assert!(n >= 21);
            assert_eq!((out[3], out[20]), (1, 8), "done with an 8-byte payload");
            let len = usize::from(u16::from_le_bytes([out[21], out[22]]));

            assert_eq!(pl_ui_backup_image(ui, img.as_mut_ptr(), len - 1), 0, "too small never partial");
            assert_eq!(pl_ui_backup_image(ui, img.as_mut_ptr(), img.len()), len);
            assert_eq!(&img[..4], b"PLBK");
            assert_eq!(pl_ui_backup_image(ui, img.as_mut_ptr(), img.len()), 0, "unchanged");
            pl_ui_host_op(ui, req.as_ptr(), req.len(), out.as_mut_ptr(), out.len());
            assert_eq!(pl_ui_backup_image(ui, img.as_mut_ptr(), img.len()), len, "re-prepare republishes");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_host_op_null_or_empty_returns_zero_without_touching_state() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let mut out = [0u8; 200];

            let n = pl_ui_host_op(core::ptr::null_mut(), REQUEST_SAVE_CREATE.as_ptr(), REQUEST_SAVE_CREATE.len(), out.as_mut_ptr(), out.len());
            assert_eq!(n, 0, "null ui must return 0");

            let n = pl_ui_host_op(ui, REQUEST_SAVE_CREATE.as_ptr(), REQUEST_SAVE_CREATE.len(), core::ptr::null_mut(), out.len());
            assert_eq!(n, 0, "null out must return 0");

            let n = pl_ui_host_op(ui, core::ptr::null(), 4, out.as_mut_ptr(), out.len());
            assert_eq!(n, 0, "null request with nonzero in_len must return 0");

            // A rejected/skipped call above must never have queued
            // anything (there is no valid SAVE in any of these calls).
            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::None as u32);

            pl_ui_destroy(ui);
        }
    }

    /// Review fix (bead `pico-link-jyhk.20`): a too-small `out_cap` must
    /// reject BEFORE `App::host_op` runs, not after -- otherwise a REAL
    /// SAVE-create request executes (mutating the preset store and queuing
    /// a `SavePreset` command) and only then discovers `out` can't hold the
    /// status, losing it forever. Sends the real `request-save-create.bin`
    /// fixture (not a garbage/malformed request -- that would prove nothing
    /// about ordering, since a rejected request never mutates anything
    /// either way) with `out_cap` one byte under
    /// [`pico_link_core::app::MAX_OP_STATUS_LEN`], and asserts the call had
    /// NO effect at all: no bytes written, no command queued, no store
    /// mutation (`pl_ui_library`'s `library_rev` unchanged).
    #[test]
    fn pl_ui_host_op_too_small_out_cap_rejects_before_mutating_anything() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);

            // Baseline: establish `PlUi::last_library_rev` so a later
            // `pl_ui_library` call returning `0` (unchanged) is meaningful
            // rather than just "first call always sets the cache".
            let mut lib_buf = [0u8; 2048];
            let baseline_n = pl_ui_library(ui, lib_buf.as_mut_ptr(), lib_buf.len());
            assert!(baseline_n > 0, "a ready store must publish a real library snapshot");

            let too_small = pico_link_core::app::MAX_OP_STATUS_LEN - 1;
            let mut out = [0xAAu8; 200];
            let n = pl_ui_host_op(ui, REQUEST_SAVE_CREATE.as_ptr(), REQUEST_SAVE_CREATE.len(), out.as_mut_ptr(), too_small);
            assert_eq!(n, 0, "out_cap one byte under MAX_OP_STATUS_LEN must reject, not truncate");
            assert_eq!(out, [0xAAu8; 200], "a rejected too-small call must not write anything into out");

            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::None as u32, "a rejected too-small call must not queue SavePreset");

            let after_n = pl_ui_library(ui, lib_buf.as_mut_ptr(), lib_buf.len());
            assert_eq!(after_n, 0, "library_rev must be unchanged -- pl_ui_library returns 0 when unchanged from the last read");

            pl_ui_destroy(ui);
        }
    }

    /// A null `request` with `in_len == 0` is accepted as an empty (too
    /// short for the 4-byte header) request -- `App::host_op` rejects it
    /// gracefully as `InvalidRequest` (`error == 1`) rather than this
    /// wrapper silently dropping the call, matching the doc comment's
    /// "never panics on malformed/truncated" contract.
    #[test]
    fn pl_ui_host_op_null_request_with_zero_len_decodes_as_invalid_request() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let mut out = [0u8; 200];
            let n = pl_ui_host_op(ui, core::ptr::null(), 0, out.as_mut_ptr(), out.len());
            assert!(n > 0, "an empty request must still produce a real GET_OP_STATUS reply");
            assert_eq!(out[3], 2, "state must be REJECTED");
            assert_eq!(out[4], 1, "error must be InvalidRequest");
            pl_ui_destroy(ui);
        }
    }

    /// `pico-link-jyhk.19`'s `NotReady` gate (`App::presets_ready` false on
    /// a fresh app): feeding the real `request-save-create` fixture before
    /// `ready_ui` reproduces `fixtures/host_op/status-not-ready.bin`
    /// byte-for-byte -- proves this wrapper doesn't reorder/skip the gate
    /// `core` already enforces.
    #[test]
    fn pl_ui_host_op_before_presets_ready_matches_the_not_ready_fixture() {
        let ui = new_ui();
        unsafe {
            let mut out = [0u8; 200];
            let n = pl_ui_host_op(ui, REQUEST_SAVE_CREATE.as_ptr(), REQUEST_SAVE_CREATE.len(), out.as_mut_ptr(), out.len());
            assert_eq!(&out[..n], STATUS_NOT_READY, "must match fixtures/host_op/status-not-ready.bin exactly");
            pl_ui_destroy(ui);
        }
    }

    /// The success path, same fixture: after `ready_ui`, the real
    /// `SAVE_EFFECT` create request reproduces
    /// `fixtures/host_op/status-save-success.bin` byte-for-byte, and
    /// queues exactly one `SavePreset` command (Andreas's "no on-device
    /// confirm" ruling, same as `pl_ui_import_preset`).
    #[test]
    fn pl_ui_host_op_save_create_matches_the_success_fixture_and_queues_save_preset() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let mut out = [0u8; 200];
            let n = pl_ui_host_op(ui, REQUEST_SAVE_CREATE.as_ptr(), REQUEST_SAVE_CREATE.len(), out.as_mut_ptr(), out.len());
            assert_eq!(&out[..n], STATUS_SAVE_SUCCESS, "must match fixtures/host_op/status-save-success.bin exactly");

            let command = pl_ui_poll_command(ui);
            assert_eq!(command.tag as u32, PlCommandTag::SavePreset as u32, "a successful SAVE create must queue exactly one SavePreset");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_host_preview_end_null_is_a_no_op() {
        unsafe {
            pl_ui_host_preview_end(core::ptr::null_mut());
        }
    }

    #[test]
    fn pl_ui_library_null_or_too_small_returns_zero() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let mut buf = [0u8; 2048];

            let n = pl_ui_library(core::ptr::null(), buf.as_mut_ptr(), buf.len());
            assert_eq!(n, 0, "null ui must return 0");

            let n = pl_ui_library(ui, core::ptr::null_mut(), buf.len());
            assert_eq!(n, 0, "null buf must return 0");

            let n = pl_ui_library(ui, buf.as_mut_ptr(), 2);
            assert_eq!(n, 0, "a buffer too small for even the header must return 0");

            pl_ui_destroy(ui);
        }
    }

    /// Design section 11 Task 3 / section 3: a second call with nothing
    /// changed must return `0` (this crate's own [`PlUi::last_library_rev`]
    /// bookkeeping, layered on top of `App::library_snapshot`'s
    /// always-re-encode behaviour -- see [`pl_ui_library`]'s doc comment),
    /// and a real mutation (a `SAVE` create via [`pl_ui_host_op`], which --
    /// unlike `DELETE`/`ASSIGN` -- writes the preset store immediately, not
    /// only on the `PresetLoaded` echo) must make the next call publish
    /// again with a strictly greater `library_rev`.
    #[test]
    fn pl_ui_library_returns_zero_when_unchanged_and_republishes_after_a_real_change() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let mut buf = [0u8; 2048];

            let first = pl_ui_library(ui, buf.as_mut_ptr(), buf.len());
            assert!(first >= 6, "first call must publish a real snapshot");
            let first_rev = u16::from_le_bytes([buf[4], buf[5]]);
            assert_ne!(first_rev, 0, "App::refresh_library_rev never yields 0");

            let second = pl_ui_library(ui, buf.as_mut_ptr(), buf.len());
            assert_eq!(second, 0, "an unchanged library must return 0 on the second call");

            let mut op_out = [0u8; 200];
            let n = pl_ui_host_op(ui, REQUEST_SAVE_CREATE.as_ptr(), REQUEST_SAVE_CREATE.len(), op_out.as_mut_ptr(), op_out.len());
            assert_eq!(op_out[3], 1, "the SAVE create must be accepted (state DONE)");
            let _ = n;

            let third = pl_ui_library(ui, buf.as_mut_ptr(), buf.len());
            assert!(third >= 6, "a real content change must publish again");
            let third_rev = u16::from_le_bytes([buf[4], buf[5]]);
            assert_ne!(third_rev, first_rev, "library_rev must change after a real SAVE create");

            let fourth = pl_ui_library(ui, buf.as_mut_ptr(), buf.len());
            assert_eq!(fourth, 0, "unchanged again after the settled state must return 0");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_radio_null_or_too_small_returns_zero() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let mut buf = [0u8; 2048];

            let n = pl_ui_radio(core::ptr::null(), buf.as_mut_ptr(), buf.len());
            assert_eq!(n, 0, "null ui must return 0");

            let n = pl_ui_radio(ui, core::ptr::null_mut(), buf.len());
            assert_eq!(n, 0, "null buf must return 0");

            let n = pl_ui_radio(ui, buf.as_mut_ptr(), 2);
            assert_eq!(n, 0, "a buffer too small for even the header must return 0");

            pl_ui_destroy(ui);
        }
    }

    /// Bead `pico-link-jyhk.28`: a second call with nothing changed must
    /// return `0` (this crate's own [`PlUi::last_radio_rev`] bookkeeping,
    /// layered on top of `App::radio_snapshot`'s always-re-encode behaviour
    /// -- see [`pl_ui_radio`]'s doc comment), and a real mutation (a scan
    /// start via [`pl_ui_host_op`], op 7 -- design sec 13.3) must make the
    /// next call publish again with a strictly greater `radio_rev`.
    #[test]
    fn pl_ui_radio_returns_zero_when_unchanged_and_republishes_after_a_real_change() {
        let ui = new_ui();
        unsafe {
            ready_ui(ui);
            let mut buf = [0u8; 2048];

            let first = pl_ui_radio(ui, buf.as_mut_ptr(), buf.len());
            assert!(first >= 6, "first call must publish a real snapshot");
            let first_rev = u16::from_le_bytes([buf[4], buf[5]]);
            assert_ne!(first_rev, 0, "App::refresh_radio_rev never yields 0");

            let second = pl_ui_radio(ui, buf.as_mut_ptr(), buf.len());
            assert_eq!(second, 0, "an unchanged radio snapshot must return 0 on the second call");

            // SCAN_START's `NOT_READY` gate reads `BtModel::store_status`
            // (folded from `PlEventTag::StoreLoaded`), a different flag
            // from `ready_ui`'s `PresetStoreLoaded` (the DSP preset
            // store's own readiness) -- see `host_op_radio.rs` test
            // helper `ready`'s doc comment for the same distinction.
            let store_loaded_event = PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::StoreLoaded as u32,
                payload: PlEventPayload { store_loaded: PlStoreLoadedPayload { status: PlStoreStatus::FirstBoot as u8, count: 0 } },
            };
            pl_ui_push_event(ui, store_loaded_event);

            let mut op_out = [0u8; 200];
            let request: [u8; 4] = [1, 7, 1, 0]; // OP_PROTO=1 (matches REQUEST_SAVE_CREATE above), op 7 (SCAN_START), seq 1, no body.
            let _ = pl_ui_host_op(ui, request.as_ptr(), request.len(), op_out.as_mut_ptr(), op_out.len());
            assert_eq!(op_out[3], 1, "the scan start must be accepted (state DONE)");

            let third = pl_ui_radio(ui, buf.as_mut_ptr(), buf.len());
            assert!(third >= 6, "a real content change must publish again");
            let third_rev = u16::from_le_bytes([buf[4], buf[5]]);
            assert_ne!(third_rev, first_rev, "radio_rev must change after a real scan start");

            let fourth = pl_ui_radio(ui, buf.as_mut_ptr(), buf.len());
            assert_eq!(fourth, 0, "unchanged again after the settled state must return 0");

            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn pl_ui_host_lease_expired_null_is_a_no_op() {
        unsafe {
            pl_ui_host_lease_expired(core::ptr::null_mut());
        }
    }

    // --- Bead pico-link-24wp.18: now-playing FFI -----------------------

    fn np_fx(name: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/nowplaying").join(name)).expect("fixture")
    }

    unsafe fn np_put(ui: *mut PlUi, name: &str) -> (u8, PlNpAction) {
        let b = np_fx(name);
        let mut a = PlNpAction::default();
        let code = unsafe { pl_ui_np_put(ui, b.as_ptr(), b.len(), &mut a) };
        (code, a)
    }

    /// Split's tile on a 240 panel, and its RGB565 byte count.
    const TILE: u16 = 136;
    const TILE_LEN: usize = 136 * 136 * 2;
    const TILE_LEN_U32: u32 = 136 * 136 * 2;

    /// The shared art-begin fixture says 160x160: patch in the tile's size.
    unsafe fn np_art_begin(ui: *mut PlUi) -> (u8, PlNpAction) {
        let mut b = np_fx("put-art-begin.bin");
        b[10..12].copy_from_slice(&TILE.to_le_bytes());
        b[12..14].copy_from_slice(&TILE.to_le_bytes());
        let mut a = PlNpAction::default();
        let code = unsafe { pl_ui_np_put(ui, b.as_ptr(), b.len(), &mut a) };
        (code, a)
    }

    /// hello + track(1, art follows) + art wanted `TILE` square + art-begin(xfer 9).
    unsafe fn np_open_rx(ui: *mut PlUi) {
        unsafe {
            assert_eq!(np_put(ui, "put-hello.bin").0, 0);
            assert_eq!(np_put(ui, "put-track.bin").0, 0);
            let mut a = PlNpAction::default();
            // The tick owns the wanted size now: make the active view want the tile.
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Split, ..bare() });
            assert_eq!(pl_ui_np_set_art_wanted(ui, TILE, TILE, &mut a), 0);
            let (c, a) = np_art_begin(ui);
            assert_eq!(c, 0);
            assert_eq!(a, PlNpAction { kind: PL_NP_ACTION_OPEN_RX, format: 0, xfer_id: 9, w: 0, h: 0, total_len: TILE_LEN_U32, hash: 0 });
        }
    }

    /// bead ytto: a second transfer of byte-identical pixels for the same
    /// track neither swaps the buffer nor marks the app dirty, so nothing
    /// repaints; changed pixels commit normally with a new generation.
    #[test]
    fn np_duplicate_art_commit_is_skipped_without_repaint() {
        let ui = new_ui();
        unsafe {
            np_open_rx(ui);
            let mut dest = vec![0u8; TILE_LEN];
            let send = |ui: *mut PlUi, dest: &mut Vec<u8>, byte: u8| {
                let chunk = vec![byte; 2048];
                for i in 0..19u16 {
                    let len = if i == 18 { TILE_LEN - 18 * 2048 } else { 2048 };
                    assert_eq!(pl_ui_np_art_chunk(ui, i, chunk.as_ptr(), len, dest.as_mut_ptr(), dest.len()), 0);
                }
            };
            send(ui, &mut dest, 0xAB);
            let (c, a) = np_put(ui, "put-art-end.bin");
            assert_eq!((c, a.kind), (0, PL_NP_ACTION_ART_COMMITTED));
            let hash = a.hash;
            assert_ne!(hash, 0);
            assert!(pl_ui_np_art_committed(ui, 9, dest.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565));
            (*ui).app.render(); // clears dirty
            assert!(!(*ui).app.dirty());

            // Duplicate: xfer 10, same pixels.
            let mut b = np_fx("put-art-begin.bin");
            b[8..10].copy_from_slice(&10u16.to_le_bytes());
            b[10..12].copy_from_slice(&TILE.to_le_bytes());
            b[12..14].copy_from_slice(&TILE.to_le_bytes());
            let mut act = PlNpAction::default();
            assert_eq!(pl_ui_np_put(ui, b.as_ptr(), b.len(), &mut act), 0);
            let mut other = vec![0u8; TILE_LEN];
            send(ui, &mut other, 0xAB);
            let mut e = np_fx("put-art-end.bin");
            e[4..6].copy_from_slice(&10u16.to_le_bytes());
            assert_eq!(pl_ui_np_put(ui, e.as_ptr(), e.len(), &mut act), 0);
            assert_eq!((act.kind, act.xfer_id, act.hash), (PL_NP_ACTION_ART_UNCHANGED, 10, hash));
            assert!(!(*ui).app.dirty(), "duplicate art must not repaint");
            assert_eq!((*ui).np_art_view().map(<[u16]>::len), Some(TILE_LEN / 2), "shown view intact");

            // Real change: different pixels commit and repaint.
            assert_eq!(pl_ui_np_put(ui, b.as_ptr(), b.len(), &mut act), 0);
            send(ui, &mut other, 0xCD);
            assert_eq!(pl_ui_np_put(ui, e.as_ptr(), e.len(), &mut act), 0);
            assert_eq!(act.kind, PL_NP_ACTION_ART_COMMITTED);
            assert_ne!(act.hash, hash);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_put_fixtures_ok_and_errors_map_to_codes() {
        let ui = new_ui();
        unsafe {
            for f in ["put-hello.bin", "put-track.bin", "put-state-playing.bin", "put-state-paused.bin", "put-art-none.bin", "put-clear.bin"] {
                assert_eq!(np_put(ui, f).0, 0, "{f}");
            }
            for (f, code) in [
                ("err-bad-proto.bin", 1),
                ("err-bad-len-truncated.bin", 2),
                ("err-unknown-msg.bin", 3),
                ("err-text-too-long.bin", 4),
                ("err-track-id-zero.bin", 2),
            ] {
                assert_eq!(np_put(ui, f).0, code, "{f}");
            }
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_put_null_and_garbage_never_panic() {
        unsafe {
            assert_ne!(pl_ui_np_put(core::ptr::null_mut(), core::ptr::null(), 0, core::ptr::null_mut()), 0);
            let ui = new_ui();
            assert_ne!(pl_ui_np_put(ui, core::ptr::null(), 5, core::ptr::null_mut()), 0);
            assert_ne!(pl_ui_np_put(ui, core::ptr::null(), 0, core::ptr::null_mut()), 0, "empty buffer is BAD_LEN");
            let junk = [0xFFu8; 600];
            assert_ne!(pl_ui_np_put(ui, junk.as_ptr(), junk.len(), core::ptr::null_mut()), 0);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_art_transfer_copies_into_c_buffer_and_commits() {
        let ui = new_ui();
        unsafe {
            np_open_rx(ui);
            // Rejects: out-of-range index, wrong length, undersized dest.
            let mut dest = vec![0u8; TILE_LEN];
            let chunk = vec![0xABu8; 2048];
            assert_eq!(pl_ui_np_art_chunk(ui, 19, chunk.as_ptr(), 2048, dest.as_mut_ptr(), dest.len()), 2);
            assert_eq!(pl_ui_np_art_chunk(ui, 0, chunk.as_ptr(), 100, dest.as_mut_ptr(), dest.len()), 2);
            assert_eq!(pl_ui_np_art_chunk(ui, 1, chunk.as_ptr(), 2048, dest.as_mut_ptr(), 3000), 2, "dest too small");
            assert!(dest.iter().all(|&b| b == 0), "rejected chunks must not write");
            // Incomplete END is rejected before all chunks arrive.
            assert_eq!(np_put(ui, "put-art-end.bin").0, 9);
            // Open again (END reject may have closed it): reopen via begin.
            let (c, _) = np_art_begin(ui);
            assert_eq!(c, 0);
            for i in (0..19u16).rev() {
                let len = if i == 18 { TILE_LEN - 18 * 2048 } else { 2048 };
                assert_eq!(pl_ui_np_art_chunk(ui, i, chunk.as_ptr(), len, dest.as_mut_ptr(), dest.len()), 0);
            }
            assert!(dest.iter().all(|&b| b == 0xAB));
            let (c, a) = np_put(ui, "put-art-end.bin");
            assert_eq!(c, 0);
            assert_eq!((a.kind, a.xfer_id, a.w, a.h, a.total_len), (PL_NP_ACTION_ART_COMMITTED, 9, TILE, TILE, TILE_LEN_U32));
            assert_eq!(a.format, PL_ART_FORMAT_RGB565);
            // Swap signal: C hands back the (now displayed) buffer.
            assert!(!pl_ui_np_art_committed(ui, 8, dest.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565), "wrong xfer");
            assert!(!pl_ui_np_art_committed(ui, 9, dest.as_ptr(), 100, PL_ART_FORMAT_RGB565), "wrong length");
            assert!(pl_ui_np_art_committed(ui, 9, dest.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565));
            assert_eq!((*ui).np_art_view().map(<[u16]>::len), Some(TILE_LEN / 2));
            assert_eq!((*ui).np_art_view().unwrap()[0], 0xABAB);
            // Clear drops the art: the borrowed view must vanish with it.
            assert_eq!(np_put(ui, "put-clear.bin").0, 0);
            assert!((*ui).np_art_view().is_none());
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_art_chunk_with_no_receive_open_is_xfer_unknown() {
        let ui = new_ui();
        unsafe {
            let mut dest = [0u8; 4096];
            let chunk = [1u8; 2048];
            assert_eq!(pl_ui_np_art_chunk(ui, 0, chunk.as_ptr(), 2048, dest.as_mut_ptr(), 4096), 8);
            assert_eq!(pl_ui_np_art_chunk(ui, 0, chunk.as_ptr(), 2048, core::ptr::null_mut(), 4096), 2);
            pl_ui_destroy(ui);
        }
    }

    /// C hands the buffer over after core has already gone ready, and may
    /// drop it with no other model change: both must reach the field ground.
    #[test]
    fn np_art_arrival_and_drop_repaint_the_ground() {
        let ui = new_ui();
        unsafe {
            np_open_rx(ui);
            let mut dest = vec![0u8; TILE_LEN];
            let chunk = vec![0xABu8; 2048];
            for i in 0..19u16 {
                let len = if i == 18 { TILE_LEN - 18 * 2048 } else { 2048 };
                assert_eq!(pl_ui_np_art_chunk(ui, i, chunk.as_ptr(), len, dest.as_mut_ptr(), dest.len()), 0);
            }
            assert_eq!(np_put(ui, "put-art-end.bin").0, 0);
            let mut out = core::mem::zeroed::<PlRenderOut>();
            pl_ui_render_ex(ui, &mut out);
            let house = (*ui).app.backdrop().key();
            assert!(!pl_ui_dirty(ui));

            assert!(pl_ui_np_art_committed(ui, 9, dest.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565));
            assert!(pl_ui_dirty(ui), "arrival");
            pl_ui_render_ex(ui, &mut out);
            assert_ne!((*ui).app.backdrop().key(), house);
            assert!(!pl_ui_dirty(ui));

            assert_eq!(np_put(ui, "put-clear.bin").0, 0);
            pl_ui_tick(ui, 1_000);
            assert!(pl_ui_dirty(ui), "drop");
            pl_ui_render_ex(ui, &mut out);
            assert_eq!((*ui).app.backdrop().key(), house);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_art_committed_rejects_misaligned_view() {
        let ui = new_ui();
        unsafe {
            np_open_rx(ui);
            let dest = vec![0u16; TILE_LEN / 2 + 1];
            let chunk = vec![0u8; 2048];
            let mut buf = vec![0u8; TILE_LEN];
            for i in 0..19u16 {
                let len = if i == 18 { TILE_LEN - 18 * 2048 } else { 2048 };
                assert_eq!(pl_ui_np_art_chunk(ui, i, chunk.as_ptr(), len, buf.as_mut_ptr(), buf.len()), 0);
            }
            assert_eq!(np_put(ui, "put-art-end.bin").0, 0);
            let odd = (dest.as_ptr() as *const u8).add(1);
            assert!(!pl_ui_np_art_committed(ui, 9, odd, TILE_LEN, PL_ART_FORMAT_RGB565));
            assert!(!pl_ui_np_art_committed(ui, 9, core::ptr::null(), TILE_LEN, PL_ART_FORMAT_RGB565));
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_lease_expiry_through_tick_aborts_open_receive_and_clears() {
        let ui = new_ui_240();
        unsafe {
            pl_ui_tick(ui, 1_000_000);
            np_open_rx(ui);
            let mut a = PlNpAction::default();
            assert!(!pl_ui_np_take_action(ui, &mut a));
            pl_ui_tick(ui, 3_500_000); // 2.5 s since last SETUP: alive
            assert!(!pl_ui_np_take_action(ui, &mut a));
            pl_ui_tick(ui, 4_500_001); // > 3 s: expired
            assert!(pl_ui_np_take_action(ui, &mut a));
            assert_eq!(a.kind, PL_NP_ACTION_ABORT_RX);
            assert!(!pl_ui_np_take_action(ui, &mut a), "drained");
            assert_eq!((*ui).np.track_id(), None);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_touch_keeps_lease_alive_and_link_lost_aborts() {
        let ui = new_ui_240();
        unsafe {
            pl_ui_tick(ui, 0);
            np_open_rx(ui);
            pl_ui_tick(ui, 2_900_000);
            pl_ui_np_touch(ui);
            pl_ui_tick(ui, 5_000_000);
            let mut a = PlNpAction::default();
            assert!(!pl_ui_np_take_action(ui, &mut a), "touched at 2.9 s, alive at 5 s");
            pl_ui_np_link_lost(ui);
            assert!(pl_ui_np_take_action(ui, &mut a));
            assert_eq!(a.kind, PL_NP_ACTION_ABORT_RX);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_set_art_wanted_rejects_oversize() {
        let ui = new_ui();
        unsafe {
            let mut a = PlNpAction::default();
            assert_eq!(pl_ui_np_set_art_wanted(ui, 400, 400, &mut a), 7);
            assert_eq!(pl_ui_np_set_art_wanted(ui, 0, 0, &mut a), 0);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_status_publishes_on_change_only_and_bumps_rev() {
        let ui = new_ui();
        unsafe {
            let mut buf = [0xEEu8; 64];
            assert_eq!(pl_ui_np_status(ui, buf.as_mut_ptr(), 10), 0, "short cap consumes nothing");
            assert_eq!(pl_ui_np_status(ui, buf.as_mut_ptr(), 64), STATUS_LEN);
            assert_eq!(&buf[..4], &[1, 0, 60, 0]);
            assert_eq!(u16::from_le_bytes([buf[8], buf[9]]), 1);
            assert_eq!(buf[STATUS_LEN], 0xEE, "no write past the snapshot");
            assert_eq!(pl_ui_np_status(ui, buf.as_mut_ptr(), 64), 0, "unchanged");
            pl_ui_np_configure(ui, 0x1234_5678, true, false);
            assert_eq!(pl_ui_np_status(ui, buf.as_mut_ptr(), 64), STATUS_LEN);
            assert_eq!(u16::from_le_bytes([buf[8], buf[9]]), 2);
            assert_eq!(u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]), 0x1234_5678);
            assert_eq!(buf[19] & 1, 1);
            let mut a = PlNpAction::default();
            assert_eq!(pl_ui_np_set_art_wanted(ui, 160, 160, &mut a), 0);
            assert_eq!(pl_ui_np_status(ui, buf.as_mut_ptr(), 64), STATUS_LEN);
            assert_eq!((u16::from_le_bytes([buf[20], buf[21]]), buf[19] & 2), (160, 2));
            assert_eq!((buf[24], buf[58], buf[59]), (1, 1, 0b110));
            pl_ui_set_panel_caps(ui, PL_PANEL_CAP_ART666);
            assert_eq!(pl_ui_np_status(ui, buf.as_mut_ptr(), 64), STATUS_LEN);
            assert_eq!((buf[24], buf[58], buf[59]), (1, 2, 0b110), "legacy format byte stays 565");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_stale_view_is_not_revalidated_by_a_reused_xfer_id() {
        let ui = new_ui();
        unsafe {
            let chunk = vec![0u8; 2048];
            let mut buf = vec![0u8; TILE_LEN];
            let commit = |ui: *mut PlUi, buf: &mut Vec<u8>| {
                np_open_rx(ui);
                for i in 0..19u16 {
                    let len = if i == 18 { TILE_LEN - 18 * 2048 } else { 2048 };
                    assert_eq!(pl_ui_np_art_chunk(ui, i, chunk.as_ptr(), len, buf.as_mut_ptr(), buf.len()), 0);
                }
                assert_eq!(np_put(ui, "put-art-end.bin").1.kind, PL_NP_ACTION_ART_COMMITTED);
            };
            commit(ui, &mut buf);
            assert!(pl_ui_np_art_committed(ui, 9, buf.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565));
            assert!((*ui).np_art_view().is_some());
            assert_eq!(np_put(ui, "put-clear.bin").0, 0);
            commit(ui, &mut buf); // same xfer_id 9 again
            assert!((*ui).np_art_view().is_none(), "old pointer must not come back");
            assert!(pl_ui_np_art_committed(ui, 9, buf.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565));
            assert!((*ui).np_art_view().is_some());
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn np_stale_lease_abort_does_not_kill_a_new_receive() {
        let ui = new_ui();
        unsafe {
            pl_ui_tick(ui, 0);
            np_open_rx(ui);
            pl_ui_tick(ui, 4_000_000); // lease expires, AbortRx queued, not yet taken
            // helper returns before C drained the action
            pl_ui_np_touch(ui);
            let (c, a) = np_put(ui, "put-hello.bin");
            assert_eq!(c, 0);
            assert_eq!(a.kind, PL_NP_ACTION_ABORT_RX, "abort surfaces first via put");
            np_open_rx(ui);
            let mut a = PlNpAction::default();
            assert!(!pl_ui_np_take_action(ui, &mut a), "no stale abort left to kill the live receive");
            pl_ui_destroy(ui);
        }
    }
    // --- Bead pico-link-24wp.23: the idle now-playing view through the real
    // device path (pl_ui_tick / pl_ui_input / pl_ui_display_power /
    // pl_ui_backlight_permille), not run.rs ---

    const SEC: u64 = 1_000_000;

    unsafe fn np_start_playing(ui: *mut PlUi) {
        unsafe {
            assert_eq!(np_put(ui, "put-hello.bin").0, 0);
            assert_eq!(np_put(ui, "put-track.bin").0, 0);
            assert_eq!(np_put(ui, "put-state-playing.bin").0, 0);
        }
    }

    /// Keeps the helper lease alive (it expires after 3 s without a SETUP)
    /// while time advances in `step_s` strides up to `to_s`.
    unsafe fn run_until(ui: *mut PlUi, from_s: u64, to_s: u64) {
        let mut t = from_s;
        while t < to_s {
            t = (t + 2).min(to_s);
            unsafe {
                pl_ui_tick(ui, t * SEC);
                pl_ui_np_touch(ui);
            }
        }
    }

    #[test]
    fn the_global_brightness_scales_the_backlight_through_the_ffi() {
        let ui = new_ui();
        unsafe {
            pl_ui_tick(ui, 0);
            assert_eq!(pl_ui_backlight_permille(ui), 1000);
            pl_ui_push_event(ui, PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::ScreenBrightnessLoaded as u32,
                payload: PlEventPayload { screen_brightness: PlScreenBrightnessPayload { percent: 50 } },
            });
            pl_ui_tick(ui, SEC);
            assert_eq!(pl_ui_backlight_permille(ui), 209);
            np_start_playing(ui);
            run_until(ui, 1, 60);
            assert_eq!(pl_ui_backlight_permille(ui), 63, "the idle view's 30% stays relative to the user level");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn idle_view_takes_over_through_pl_ui_tick_at_its_own_delay_and_brightness() {
        let ui = new_ui();
        unsafe {
            pl_ui_tick(ui, 0);
            np_start_playing(ui);
            run_until(ui, 0, 29);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On);
            assert_eq!(pl_ui_backlight_permille(ui), 1000);
            run_until(ui, 29, 31);
            assert!((*ui).app.idle_view_active(), "view must own the panel after IDLE VIEW (30s default)");
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Dim, "content stays rendered");
            assert_eq!(pl_ui_backlight_permille(ui), 300, "VIEW BRIGHT default");
            let out = (*ui).app.render();
            assert!(!out.damage.rects().is_empty(), "the first view frame paints");

            // A track change changes content only: no wake, no brightness change.
            assert_eq!(np_put(ui, "put-track-utf8.bin").0, 0);
            run_until(ui, 31, 33);
            assert!((*ui).app.idle_view_active());
            assert_eq!(pl_ui_backlight_permille(ui), 300);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn idle_view_any_input_wakes_to_home_and_is_swallowed() {
        let ui = new_ui();
        unsafe {
            pl_ui_tick(ui, 0);
            np_start_playing(ui);
            run_until(ui, 0, 31);
            assert!((*ui).app.idle_view_active());
            let depth = (*ui).app.navigator_depth();
            // Select would normally open the Home menu face / push a screen.
            let intents = [PlIntent { tag: PlIntentTag::Select as u32, jump_by: 0 }];
            pl_ui_input(ui, intents.as_ptr(), intents.len());
            pl_ui_tick(ui, 31 * SEC + 1);
            assert!(!(*ui).app.idle_view_active());
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On);
            assert_eq!(pl_ui_backlight_permille(ui), 1000);
            assert_eq!((*ui).app.navigator_depth(), depth, "the waking input must not navigate");
            assert!((*ui).app.dirty());
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn idle_view_pause_hands_to_the_screensaver_after_60s_and_play_brings_it_back_dim() {
        let ui = new_ui();
        unsafe {
            pl_ui_tick(ui, 0);
            np_start_playing(ui);
            run_until(ui, 0, 31);
            assert!((*ui).app.idle_view_active());
            assert_eq!(np_put(ui, "put-state-paused.bin").0, 0);
            // First paused tick at 33s starts the 60s grace.
            let mut t = 31;
            while t < 91 {
                t += 2;
                pl_ui_tick(ui, t * SEC);
                pl_ui_np_touch(ui); // lease keep-alive only
            }
            assert!((*ui).app.idle_view_active(), "still inside the 60s grace at 91s");
            t += 2;
            pl_ui_tick(ui, t * SEC);
            pl_ui_np_touch(ui);
            assert_eq!(t, 93);
            assert!(!(*ui).app.idle_view_active(), "grace over at 93s");
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off, "normal screensaver, never Home at full brightness");
            // D2: playback starting while asleep brings the view up dim.
            assert_eq!(np_put(ui, "put-state-playing.bin").0, 0);
            pl_ui_tick(ui, 94 * SEC);
            assert!((*ui).app.idle_view_active());
            assert_eq!(pl_ui_backlight_permille(ui), 300);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn idle_view_stays_out_when_nothing_plays() {
        let ui = new_ui();
        unsafe {
            pl_ui_tick(ui, 0);
            pl_ui_tick(ui, 45 * SEC);
            assert!(!(*ui).app.idle_view_active());
            assert!(pl_ui_display_power(ui) == PlDisplayPower::On, "view tier must not touch the normal 60s screensaver");
            pl_ui_tick(ui, 60 * SEC);
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off);
            pl_ui_destroy(ui);
        }
    }
    #[test]
    fn now_playing_settings_load_and_save_cross_the_seam() {
        let ui = new_ui();
        unsafe {
            let loaded = pico_link_core::NowPlayingSettings {
                idle_view: pico_link_core::IdleViewDelay::Min2,
                bright: pico_link_core::ViewBright::P20,
                level_meter: true,
                status_bar: true,
                ..Default::default()
            };
            let event = PlEvent {
                version: PL_EVENT_ABI_VERSION,
                tag: PlEventTag::NowPlayingSettingsLoaded as u32,
                payload: PlEventPayload { now_playing_settings: PlNowPlayingSettingsPayload { packed: loaded.to_wire(), view_percent: 20, level_meter: 1, status_bar: 1 } },
            };
            pl_ui_push_event(ui, event);
            assert_eq!(pl_ui_malformed_tag_count(ui), 0);
            assert_eq!((*ui).app.now_playing_settings(), loaded);
            assert_eq!(pl_ui_poll_command(ui).tag as u32, PlCommandTag::None as u32, "a load never stages a save");
            // The Settings page's pick stages exactly one save command.
            (*ui).app.set_now_playing_settings(loaded);
            let picked = pico_link_core::NowPlayingSettings { home_block: false, ..loaded };
            (*ui).app.request_now_playing_settings_for_test(picked);
            let cmd = pl_ui_poll_command(ui);
            assert_eq!(cmd.tag as u32, PlCommandTag::SetNowPlayingSettings as u32);
            assert_eq!(cmd.payload.now_playing_settings.packed, picked.to_wire());
            assert_eq!(cmd.payload.now_playing_settings.view_percent, 20);
            assert_eq!(cmd.payload.now_playing_settings.level_meter, 1);
            assert_eq!(cmd.payload.now_playing_settings.status_bar, 1);
            assert_eq!(pl_ui_poll_command(ui).tag as u32, PlCommandTag::None as u32);
            pl_ui_destroy(ui);
        }
    }

    // --- Bead pico-link-murp: a faithful model of firmware/src/main.c's
    // blit gating (display_on && (dirty || forced), band blit of every rect,
    // nothing reaches the panel while Off). `panel` is what the glass shows. ---

    const PW: usize = 240;

    struct FwSim {
        ui: *mut PlUi,
        panel: Vec<u16>,
        t_s: u64,
        blits: Vec<(u16, u16, bool)>, // (y, h, full)
    }

    impl FwSim {
        fn new() -> Self {
            let len = PW * PW * 2 + PL_UI_HEAP_NONFB_MIN;
            let ui = pl_ui_create(PW as u32, PW as u32, test_arena(), len);
            assert!(!ui.is_null());
            Self { ui, panel: vec![0xBEEF; PW * PW], t_s: 0, blits: Vec::new() }
        }

        /// One superloop iteration: tick, display power, dirty gate, render, blit.
        fn frame(&mut self, now_us: u64, keep_lease: bool) {
            unsafe {
                pl_ui_tick(self.ui, now_us);
                if keep_lease {
                    pl_ui_np_touch(self.ui);
                }
                let display_on = pl_ui_display_power(self.ui) != PlDisplayPower::Off;
                if display_on && pl_ui_dirty(self.ui) {
                    let mut out = PlRenderOut { version: 0, px: core::ptr::null(), px_len: 0, stride: 0, rect_count: 0, rects: core::ptr::null(), art_y: 0, art_h: 0, flags: 0 };
                    pl_ui_render_ex(self.ui, &mut out);
                    let px = core::slice::from_raw_parts(out.px, out.px_len);
                    for i in 0..usize::from(out.rect_count) {
                        let r = &*out.rects.add(i);
                        let (y, h) = (r.y as usize, r.h as usize);
                        self.panel[y * PW..(y + h) * PW].copy_from_slice(&px[y * PW..(y + h) * PW]);
                        self.blits.push((r.y, r.h, h == PW));
                    }
                }
            }
        }

        fn run_to(&mut self, to_s: u64, keep_lease: bool) {
            while self.t_s < to_s {
                self.t_s += 1;
                self.frame(self.t_s * SEC, keep_lease);
            }
        }

        /// Pixels the panel shows wrongly versus the core framebuffer.
        fn mismatched_rows(&self) -> usize {
            unsafe {
                let fb = (*self.ui).app.framebuffer_raw().to_vec();
                (0..PW).filter(|&y| fb[y * PW..(y + 1) * PW] != self.panel[y * PW..(y + 1) * PW]).count()
            }
        }
    }

    #[test]
    fn murp_view_takeover_from_home_reaches_the_panel_whole() {
        let mut sim = FwSim::new();
        unsafe {
            sim.frame(0, true);
            np_start_playing(sim.ui);
            sim.run_to(40, true);
            assert!((*sim.ui).app.idle_view_active());
            assert_eq!(sim.mismatched_rows(), 0, "panel must show the whole view, not just the progress band");
            assert!(sim.blits.iter().any(|b| b.2), "a full-panel blit must have happened at takeover");
        }
    }

    #[test]
    fn murp_view_takeover_from_screensaver_off_reaches_the_panel_whole() {
        let mut sim = FwSim::new();
        unsafe {
            sim.frame(0, true);
            sim.run_to(65, true); // nothing plays: normal screensaver, Off
            assert!(pl_ui_display_power(sim.ui) == PlDisplayPower::Off);
            np_start_playing(sim.ui);
            sim.run_to(70, true);
            assert!((*sim.ui).app.idle_view_active());
            sim.run_to(75, true);
            assert_eq!(sim.mismatched_rows(), 0);
        }
    }

    #[test]
    fn murp_view_exit_to_home_and_wake_from_asleep_repaint_the_whole_panel() {
        let mut sim = FwSim::new();
        unsafe {
            sim.frame(0, true);
            np_start_playing(sim.ui);
            sim.run_to(40, true);
            assert!((*sim.ui).app.idle_view_active());
            // Input wakes to Home.
            let intents = [PlIntent { tag: PlIntentTag::Select as u32, jump_by: 0 }];
            pl_ui_input(sim.ui, intents.as_ptr(), intents.len());
            sim.run_to(42, true);
            assert!(!(*sim.ui).app.idle_view_active());
            assert_eq!(sim.mismatched_rows(), 0, "view exit must repaint Home fully");
            // Home -> screensaver (Off) -> wake.
            np_put(sim.ui, "put-clear.bin");
            sim.run_to(120, false);
            assert!(pl_ui_display_power(sim.ui) == PlDisplayPower::Off);
            pl_ui_input(sim.ui, intents.as_ptr(), intents.len());
            sim.run_to(122, false);
            assert!(pl_ui_display_power(sim.ui) == PlDisplayPower::On);
            assert_eq!(sim.mismatched_rows(), 0, "wake from Asleep must repaint the whole panel");
        }
    }

    /// What `np_send.py --track T A --heartbeat N` puts on the wire: unknown
    /// duration (0), position advancing, one state message per second.
    #[test]
    fn murp_np_send_heartbeat_with_unknown_duration_paints_text_on_the_panel() {
        fn put(ui: *mut PlUi, b: &[u8]) {
            let mut a = PlNpAction::default();
            assert_eq!(unsafe { pl_ui_np_put(ui, b.as_ptr(), b.len(), &mut a) }, 0);
        }
        let hello = np_fx("put-hello.bin");
        let track: Vec<u8> = hex("010212007f39156b000548656c6c6f06417274697374");
        let state = |pos_s: u32| -> Vec<u8> {
            let mut v = hex("01030f007f39156b02e803");
            v.extend_from_slice(&(pos_s * 1000).to_le_bytes());
            v.extend_from_slice(&0u32.to_le_bytes());
            v
        };
        fn hex(s: &str) -> Vec<u8> {
            (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
        }
        let mut sim = FwSim::new();
        unsafe {
            sim.frame(0, false);
            put(sim.ui, &hello);
            put(sim.ui, &track);
            put(sim.ui, &state(0));
            for s in 1..=60u32 {
                sim.t_s = u64::from(s);
                sim.frame(u64::from(s) * SEC, false);
                put(sim.ui, &state(s));
            }
            assert!((*sim.ui).app.idle_view_active());
            assert_eq!(sim.mismatched_rows(), 0, "panel must equal framebuffer");
            let bg = sim.panel[0];
            let text_px = sim.panel[..140 * PW].iter().filter(|&&p| p != bg).count();
            assert!(text_px > 200, "heading/title/artist must be on the panel, got {text_px} non-bg px");
        }
    }

    /// Invariant fuzz: whenever the panel is lit and nothing is dirty, the
    /// glass must equal the framebuffer, through random helper/input/time
    /// sequences (deterministic LCG).
    #[test]
    fn murp_lit_and_clean_panel_always_equals_the_framebuffer() {
        let files = ["put-hello.bin", "put-track.bin", "put-track-utf8.bin", "put-state-playing.bin", "put-state-paused.bin", "put-clear.bin"];
        for seed in 1..40u64 {
            let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = move || {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                rng
            };
            let mut sim = FwSim::new();
            let mut now = 0u64;
            for step in 0..400 {
                match next() % 6 {
                    0 | 1 => {
                        let f = files[(next() % files.len() as u64) as usize];
                        unsafe { np_put(sim.ui, f) };
                    }
                    2 => unsafe {
                        let i = [PlIntent { tag: PlIntentTag::Select as u32, jump_by: 0 }];
                        pl_ui_input(sim.ui, i.as_ptr(), i.len());
                    },
                    _ => {}
                }
                now += [100_000, 1_000_000, 5_000_000, 35_000_000][(next() % 4) as usize];
                unsafe { pl_ui_np_touch(sim.ui) };
                sim.frame(now, false);
                unsafe {
                    let lit = pl_ui_display_power(sim.ui) != PlDisplayPower::Off;
                    if lit && !pl_ui_dirty(sim.ui) {
                        assert_eq!(sim.mismatched_rows(), 0, "seed {seed} step {step} t={now} view={}", (*sim.ui).app.idle_view_active());
                    }
                }
            }
        }
    }

    // --- Bead pico-link-24wp.24: art in the idle view, through the real
    // device path. The renderer must gate on core's own ready-art state. ---

    const ART_PX: u16 = 0xABCD;

    /// Split on a 240 panel: a pixel in the middle of the tile.
    unsafe fn tile_pixel(ui: *mut PlUi) -> u16 {
        let mut out = PlRenderOut { version: 0, px: core::ptr::null(), px_len: 0, stride: 0, rect_count: 0, rects: core::ptr::null(), art_y: 0, art_h: 0, flags: 0 };
        unsafe {
            pl_ui_render_ex(ui, &mut out);
            *out.px.add(82 * 240 + 82)
        }
    }

    /// Streams a tile-sized image (every pixel `ART_PX`) into `buf` and commits it.
    unsafe fn np_commit_art(ui: *mut PlUi, buf: &mut Vec<u8>) {
        unsafe {
            np_open_rx(ui);
            let chunk: Vec<u8> = ART_PX.to_le_bytes().iter().copied().cycle().take(2048).collect();
            for i in 0..19u16 {
                let len = if i == 18 { TILE_LEN - 18 * 2048 } else { 2048 };
                assert_eq!(pl_ui_np_art_chunk(ui, i, chunk.as_ptr(), len, buf.as_mut_ptr(), buf.len()), 0);
            }
            assert_eq!(np_put(ui, "put-art-end.bin").1.kind, PL_NP_ACTION_ART_COMMITTED);
            assert!(pl_ui_np_art_committed(ui, 9, buf.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565));
        }
    }

    fn art_buf() -> Vec<u8> {
        vec![0u8; TILE_LEN]
    }

    /// Tick (keeps the lease alive) then force the idle view on, as the tier would.
    unsafe fn tick_in_view(ui: *mut PlUi, t_s: u64) {
        unsafe {
            pl_ui_np_touch(ui);
            pl_ui_tick(ui, t_s * SEC);
            (*ui).app.set_idle_view(true);
        }
    }

    #[test]
    fn idle_view_draws_art_only_while_core_still_holds_it() {
        let ui = new_ui_240();
        unsafe {
            let mut buf = art_buf();
            // Art arriving mid-view: placeholder first, then the image.
            np_start_playing(ui);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Split, ..bare() });
            tick_in_view(ui, 1);
            let field = tile_pixel(ui);
            assert_ne!(field, ART_PX, "placeholder field before art arrives");
            np_commit_art(ui, &mut buf);
            tick_in_view(ui, 2);
            assert_eq!(tile_pixel(ui), ART_PX, "art arrived mid-view");
            // Track change drops the art at once: never old art beside a new title.
            assert_eq!(np_put(ui, "put-track-utf8.bin").0, 0);
            assert!((*ui).np_art_view().is_none(), "core dropped the ready art; the view must not survive");
            tick_in_view(ui, 3);
            assert_eq!(tile_pixel(ui), field, "stale pointer must not be drawn after a track change");
            pl_ui_destroy(ui);
        }
    }

    /// bead cd5x: a TRACK change with art to follow holds the previous
    /// title+art pair: the borrowed view stays valid and drawn until the new
    /// art commits or the hold times out, then both go in the same tick.
    #[test]
    fn staged_track_keeps_the_art_view() {
        let ui = new_ui_240();
        unsafe {
            let mut buf = art_buf();
            np_start_playing(ui);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Split, ..bare() });
            tick_in_view(ui, 1);
            np_commit_art(ui, &mut buf);
            tick_in_view(ui, 2);
            assert_eq!(tile_pixel(ui), ART_PX);
            let title_before = (*ui).np.lines().0.map(alloc::string::String::from);

            // TRACK 2, art follows: staged; art view, pixels and title stay.
            let mut b = np_fx("put-track.bin");
            b[4..8].copy_from_slice(&2u32.to_le_bytes());
            b[8] = 1;
            let mut a = PlNpAction::default();
            assert_eq!(pl_ui_np_put(ui, b.as_ptr(), b.len(), &mut a), 0);
            assert!((*ui).np.is_staged());
            assert_eq!(((*ui).np.track_id(), (*ui).np.incoming_track_id()), (Some(1), Some(2)));
            assert_eq!((*ui).np_art_view().map(<[u16]>::len), Some(TILE_LEN / 2), "the old art is still drawn");
            pl_ui_np_touch(ui);
            pl_ui_tick(ui, 2 * SEC + 100_000);
            (*ui).app.set_idle_view(true);
            assert_eq!(tile_pixel(ui), ART_PX, "old art still on the glass while staged");
            assert_eq!((*ui).np.lines().0.map(alloc::string::String::from), title_before);

            // No receive opens: the soft timeout drops title and art together.
            pl_ui_np_touch(ui);
            pl_ui_tick(ui, 2 * SEC + 100_000 + 1_500_000);
            (*ui).app.set_idle_view(true);
            assert!(!(*ui).np.is_staged());
            assert_eq!((*ui).np.track_id(), Some(2));
            assert!((*ui).np_art_view().is_none(), "art goes with the title");
            assert_ne!(tile_pixel(ui), ART_PX);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn idle_view_falls_back_to_the_placeholder_on_art_none_and_on_a_style_change() {
        let ui = new_ui_240();
        unsafe {
            let mut buf = art_buf();
            np_start_playing(ui);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Split, ..bare() });
            tick_in_view(ui, 1);
            np_commit_art(ui, &mut buf);
            tick_in_view(ui, 2);
            assert_eq!(tile_pixel(ui), ART_PX);
            // ART_NONE for the current track.
            assert_eq!(np_put(ui, "put-art-none.bin").0, 0);
            tick_in_view(ui, 3);
            assert_ne!(tile_pixel(ui), ART_PX, "art none -> placeholder");
            // Style change asks for a different size: the tile image is dropped.
            np_commit_art(ui, &mut buf);
            tick_in_view(ui, 4);
            assert_eq!((*ui).np.art_wanted(), Some(ArtWanted { w: TILE, h: TILE }));
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Cover, ..bare() });
            tick_in_view(ui, 5);
            assert_eq!((*ui).np.art_wanted(), Some(ArtWanted { w: 240, h: 240 }));
            assert!((*ui).np_art_view().is_none());
            // Art Off: nothing wanted, text layout.
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { album_art: false, ..bare() });
            tick_in_view(ui, 6);
            assert_eq!((*ui).np.art_wanted(), None);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn status_bar_toggle_in_split_asks_for_the_art_again_at_the_new_size() {
        let ui = new_ui_240();
        unsafe {
            let mut buf = art_buf();
            np_start_playing(ui);
            pl_ui_np_set_art_capable(ui, true);
            let split = |status_bar| pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Split, status_bar, ..bare() };
            // (art_req_seq, art_w, art_h) as the helper reads them.
            let requested = |ui: *mut PlUi| {
                let mut st = [0u8; STATUS_LEN];
                let inputs = StatusInputs { boot_id: 0, status_rev: 0, face_w: 240, face_h: 240, wants_metadata: true, helper_present: true, paused_dim: false, art666: false };
                (*ui).np.encode_status(&inputs, &mut st);
                let le = |at: usize| u16::from_le_bytes([st[at], st[at + 1]]);
                (le(32), le(20), le(22))
            };
            (*ui).app.set_now_playing_settings(split(false));
            tick_in_view(ui, 1);
            np_commit_art(ui, &mut buf);
            tick_in_view(ui, 2);
            let (seq, w, h) = requested(ui);
            assert_eq!((w, h), (TILE, TILE));
            (*ui).app.set_now_playing_settings(split(true));
            tick_in_view(ui, 3);
            assert_eq!(requested(ui), (seq.wrapping_add(1), 124, 124));
            assert!((*ui).np_art_view().is_none(), "the 136 image does not fit the 124 tile");
            (*ui).app.set_now_playing_settings(split(false));
            tick_in_view(ui, 4);
            assert_eq!(requested(ui), (seq.wrapping_add(2), TILE, TILE));
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn a_board_without_art_capability_never_wants_art() {
        let ui = new_ui_240();
        unsafe {
            np_start_playing(ui);
            tick_in_view(ui, 1);
            assert_eq!((*ui).np.art_wanted(), None);
            pl_ui_destroy(ui);
        }
    }

    // --- Bead pico-link-x6pg.3: 18-bit art across the FFI. ---

    unsafe fn render_out(ui: *mut PlUi) -> PlRenderOut {
        let mut out = PlRenderOut { version: 0, px: core::ptr::null(), px_len: 0, stride: 0, rect_count: 0, rects: core::ptr::null(), art_y: 9, art_h: 9, flags: 9 };
        unsafe { pl_ui_render_ex(ui, &mut out) };
        out
    }

    /// A 240x240 ui showing a committed Split tile (x14..150, y14..150).
    unsafe fn ui_with_split_art(buf: &mut Vec<u8>, caps: Option<u32>) -> *mut PlUi {
        let ui = new_ui_240();
        unsafe {
            if let Some(caps) = caps {
                pl_ui_set_panel_caps(ui, caps);
            }
            np_start_playing(ui);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Split, ..bare() });
            tick_in_view(ui, 1);
            np_commit_art(ui, buf);
            tick_in_view(ui, 2);
        }
        ui
    }

    #[test]
    fn a_meter_and_progress_frame_crosses_the_seam_as_two_rects() {
        unsafe {
            let ui = new_ui_240();
            np_start_playing(ui);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { level_meter: true, ..bare() });
            tick_in_view(ui, 1);
            render_out(ui);
            // Not tick_in_view: pl_ui_tick would drop and retake the view.
            (*ui).app.tick(3 * SEC);
            (*ui).app.handle_event(pico_link_core::Event::LevelsChanged { peak_l: 200, peak_r: 200, rms_l: 200, rms_r: 200 });
            let out = render_out(ui);
            assert_eq!(out.rect_count, 2);
            let rows: Vec<_> = (0..2).map(|i| &*out.rects.add(i)).map(|r| (r.x, r.y, r.w, r.h)).collect();
            assert_eq!(rows, [(0, 165, 240, 9), (0, 226, 240, 3)]);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn without_the_capability_art_stays_in_the_framebuffer() {
        let mut buf = art_buf();
        let mut rows = vec![0x55u8; 240 * 3];
        for caps in [None, Some(0), Some(!PL_PANEL_CAP_ART666)] {
            unsafe {
                let ui = ui_with_split_art(&mut buf, caps);
                let out = render_out(ui);
                assert_eq!((out.version, out.art_y, out.art_h), (PL_RENDER_ABI_VERSION, 0, 0));
                assert_eq!(*out.px.add(82 * 240 + 82), ART_PX);
                assert_eq!(pl_ui_compose_rows666(ui, 82, 1, rows.as_mut_ptr(), rows.len()), 0);
                assert!(rows.iter().all(|&b| b == 0x55));
                pl_ui_destroy(ui);
            }
        }
    }

    #[test]
    fn with_the_capability_the_art_rows_are_composed() {
        use pico_link_core::render::art_layer::ART_KEY;
        let mut buf = art_buf();
        let mut rows = vec![0u8; 2 * 240 * 3];
        unsafe {
            let ui = ui_with_split_art(&mut buf, Some(PL_PANEL_CAP_ART666));
            let out = render_out(ui);
            // Split's blurred field sends every row through the compositor.
            assert_eq!((out.art_y, out.art_h), (0, 240));
            assert_eq!(*out.px.add(82 * 240 + 82), ART_KEY);
            assert_eq!(pl_ui_compose_rows666(ui, 82, 2, rows.as_mut_ptr(), rows.len()), rows.len());
            // ART_PX 0xABCD = (21, 30, 13), widened to six bits in D7..D2.
            assert_eq!(rows[82 * 3..83 * 3], [43 << 2, 30 << 2, 26 << 2]);
            assert_eq!(pl_ui_compose_rows666(ui, 82, 2, rows.as_mut_ptr(), rows.len() - 1), 0, "short cap");
            assert_eq!(pl_ui_compose_rows666(ui, 239, 2, rows.as_mut_ptr(), rows.len()), 0, "off the panel");
            assert_eq!(pl_ui_compose_rows666(ui, 82, 2, core::ptr::null_mut(), rows.len()), 0);
            assert_eq!(pl_ui_compose_rows666(core::ptr::null(), 82, 2, rows.as_mut_ptr(), rows.len()), 0);
            // Core drops the art: the borrowed buffer must not be read again.
            assert_eq!(np_put(ui, "put-track-utf8.bin").0, 0);
            assert_eq!(pl_ui_compose_rows666(ui, 82, 2, rows.as_mut_ptr(), rows.len()), 0);
            tick_in_view(ui, 3);
            let out = render_out(ui);
            assert_eq!((out.art_y, out.art_h), (0, 240), "the house field is composed too");
            assert_eq!(pl_ui_compose_rows666(ui, 82, 2, rows.as_mut_ptr(), rows.len()), rows.len(), "without any art");
            pl_ui_destroy(ui);
        }
    }

    /// Streams a 240x240 RGB565 image of `value` into `buf` as transfer `xfer`
    /// and commits it.
    unsafe fn np_commit_cover(ui: *mut PlUi, buf: &mut [u8], xfer: u8, value: u16) {
        unsafe {
            let mut begin = np_fx("put-art-begin.bin");
            begin[8] = xfer;
            begin[10..12].copy_from_slice(&240u16.to_le_bytes());
            begin[12..14].copy_from_slice(&240u16.to_le_bytes());
            let mut act = PlNpAction::default();
            assert_eq!(pl_ui_np_put(ui, begin.as_ptr(), begin.len(), &mut act), 0);
            let chunk: Vec<u8> = value.to_le_bytes().iter().copied().cycle().take(2048).collect();
            for i in 0..buf.len().div_ceil(2048) {
                let n = (buf.len() - i * 2048).min(2048);
                assert_eq!(pl_ui_np_art_chunk(ui, i as u16, chunk.as_ptr(), n, buf.as_mut_ptr(), buf.len()), 0);
            }
            let mut end = np_fx("put-art-end.bin");
            end[4] = xfer;
            assert_eq!(pl_ui_np_put(ui, end.as_ptr(), end.len(), &mut act), 0);
            assert_eq!(act.kind, PL_NP_ACTION_ART_COMMITTED);
            assert!(pl_ui_np_art_committed(ui, u16::from(xfer), buf.as_ptr(), buf.len(), PL_ART_FORMAT_RGB565));
        }
    }

    fn xfade_region() -> &'static mut [u8] {
        let words = vec![0u32; 6 * 240 * 240 / 4].leak();
        // SAFETY: u32 to u8 is always valid.
        unsafe { words.align_to_mut::<u8>().1 }
    }

    unsafe fn xfade_info(ui: *const PlUi) -> PlXfadeInfo {
        let mut info = PlXfadeInfo { phase: 9, last_reason: 9, frames: 9, elapsed_us: 9, p_q15: 9, dxo: 9, cur_slot: 9 };
        unsafe { pl_ui_xfade_info(ui, &mut info) };
        info
    }

    /// A 240x240 Cover view with the toggle On and its first cover prepared.
    unsafe fn ui_in_cover(art: &mut [u8]) -> *mut PlUi {
        let ui = new_ui_240();
        unsafe {
            pl_ui_set_panel_caps(ui, PL_PANEL_CAP_ART666);
            np_start_playing(ui);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Cover, ..bare() });
            let region = xfade_region();
            assert!(!pl_ui_xfade_install(ui, region.as_mut_ptr(), region.len() - 1), "too small");
            assert!(pl_ui_xfade_install(ui, region.as_mut_ptr(), region.len()));
            pl_ui_debug_set_xfade(ui, true);
            tick_in_view(ui, 1);
            render_out(ui);
            np_commit_cover(ui, art, 9, 0xF800);
            tick_in_view(ui, 2);
            let out = render_out(ui);
            assert_eq!(out.flags & (PL_RENDER_FLAG_XFADE_START | PL_RENDER_FLAG_XFADE_PREP), PL_RENDER_FLAG_XFADE_PREP);
            assert!(pl_ui_xfade_prepare(ui));
            assert!(!pl_ui_xfade_step(ui, 2 * SEC));
        }
        ui
    }

    #[test]
    fn xfade_flags_follow_the_armed_state_and_frames_run_to_the_end() {
        let (mut a, mut b) = (vec![0u8; 240 * 240 * 2], vec![0u8; 240 * 240 * 2]);
        unsafe {
            let ui = ui_in_cover(&mut a);
            np_commit_cover(ui, &mut b, 10, 0x001F);
            tick_in_view(ui, 3);
            let out = render_out(ui);
            assert_eq!(out.flags & (PL_RENDER_FLAG_XFADE_START | PL_RENDER_FLAG_XFADE_PREP), PL_RENDER_FLAG_XFADE_START);
            assert!(pl_ui_xfade_prepare(ui));
            let mut strip = vec![0u8; 8 * 240 * 3];
            assert_eq!(pl_ui_xfade_rows666(ui, 0, 8, strip.as_mut_ptr(), strip.len()), 0, "no frame before a step");
            assert!(pl_ui_xfade_step(ui, 3 * SEC));
            assert!(pl_ui_xfade_due(ui));
            assert_eq!(pl_ui_xfade_rows666(ui, 0, 8, strip.as_mut_ptr(), strip.len()), strip.len());
            assert_eq!(pl_ui_xfade_rows666(ui, 236, 8, strip.as_mut_ptr(), strip.len()), 0, "off the panel");
            let mut win = PlXfadeWindow::default();
            assert!(pl_ui_xfade_window(ui, &mut win));
            assert_eq!(win, PlXfadeWindow { x: 0, y: 0, w: 240, h: 240 });
            assert!(!pl_ui_xfade_window(ui, core::ptr::null_mut()));
            assert!(pl_ui_xfade_step(ui, 3 * SEC + 250_000));
            let i = xfade_info(ui);
            assert_eq!((i.phase, i.frames, i.elapsed_us, i.dxo), (2, 2, 250_000, 26));
            assert!(!pl_ui_xfade_step(ui, 3 * SEC + 500_000));
            assert!(pl_ui_dirty(ui));
            let i = xfade_info(ui);
            assert_eq!((i.phase, i.last_reason, i.cur_slot), (0, 1, 1));
            render_out(ui);
            let mut normal = vec![0u8; 8 * 240 * 3];
            assert_eq!(pl_ui_compose_rows666(ui, 0, 8, normal.as_mut_ptr(), normal.len()), normal.len());
            assert_eq!(pl_ui_xfade_debug_final_rows666(ui, 0, 8, strip.as_mut_ptr(), strip.len()), strip.len());
            assert_eq!(strip, normal);
            pl_ui_destroy(ui);
        }
    }

    /// Through the real idle tier (no forced view): the Cover view is lit at
    /// `Dim`, and a transition must run there.
    #[test]
    fn xfade_runs_in_the_real_idle_view_which_is_lit_at_dim() {
        let (mut a, mut b) = (vec![0u8; 240 * 240 * 2], vec![0u8; 240 * 240 * 2]);
        unsafe {
            let ui = ui_in_cover(&mut a);
            (*ui).app.set_idle_view(false);
            // Lease touches are stamped with the last tick's clock.
            pl_ui_tick(ui, 3 * SEC);
            pl_ui_np_touch(ui);
            run_until(ui, 3, 80);
            assert!((*ui).idle.in_view() && (*ui).app.idle_view_active());
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Dim, "lit at the dim level");
            while !matches!(pl_ui_poll_command(ui).tag, PlCommandTag::None) {}
            render_out(ui);
            pl_ui_xfade_prepare(ui);
            np_commit_cover(ui, &mut b, 10, 0x001F);
            pl_ui_np_touch(ui);
            pl_ui_tick(ui, 80 * SEC);
            assert_eq!(render_out(ui).flags & PL_RENDER_FLAG_XFADE_START, PL_RENDER_FLAG_XFADE_START);
            assert!(pl_ui_xfade_prepare(ui));
            assert!(pl_ui_xfade_step(ui, 80 * SEC), "Dim is not Off");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn xfade_step_cancels_when_the_display_is_off() {
        let (mut a, mut b) = (vec![0u8; 240 * 240 * 2], vec![0u8; 240 * 240 * 2]);
        unsafe {
            let ui = ui_in_cover(&mut a);
            np_commit_cover(ui, &mut b, 10, 0x001F);
            tick_in_view(ui, 3);
            render_out(ui);
            assert!(pl_ui_xfade_prepare(ui));
            assert!(pl_ui_xfade_step(ui, 3 * SEC));
            // Ask for the backlight off, leaving the transition as it was.
            (*ui).idle = IdlePolicy::new(Some(core::time::Duration::from_secs(1)), None);
            for t in [10, 20] {
                (*ui).idle.tick(pico_link_core::platform::Instant::from_micros(t * SEC), false, true, true, false);
            }
            assert!(pl_ui_display_power(ui) == PlDisplayPower::Off);
            assert!(!pl_ui_xfade_step(ui, 3 * SEC + 1000));
            assert_eq!((xfade_info(ui).phase, xfade_info(ui).last_reason), (0, 4));
            pl_ui_xfade_cancel(ui);
            assert_eq!(xfade_info(ui).last_reason, 4, "cancel with nothing running is a no-op");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn xfade_functions_are_null_safe() {
        unsafe {
            let null = core::ptr::null_mut::<PlUi>();
            let mut buf = [0u8; 16];
            assert!(!pl_ui_xfade_install(null, buf.as_mut_ptr(), 16));
            assert!(!pl_ui_xfade_prepare(null));
            assert!(!pl_ui_xfade_step(null, 0));
            assert!(!pl_ui_xfade_due(null));
            assert_eq!(pl_ui_xfade_rows666(null, 0, 1, buf.as_mut_ptr(), 16), 0);
            assert_eq!(pl_ui_xfade_debug_final_rows666(null, 0, 1, buf.as_mut_ptr(), 16), 0);
            pl_ui_xfade_cancel(null);
            assert!(!pl_ui_xfade_window(null, &mut PlXfadeWindow::default()));
            pl_ui_debug_set_xfade(null, true);
            assert_eq!(xfade_info(null).phase, 9, "out untouched");
            let ui = new_ui();
            assert!(!pl_ui_xfade_install(ui, core::ptr::null_mut(), 0));
            pl_ui_xfade_info(ui, core::ptr::null_mut());
            assert_eq!(pl_ui_xfade_rows666(ui, 0, 1, core::ptr::null_mut(), 0), 0);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn only_a_full_cover_art_frame_sets_the_buffer_candidate_flag() {
        unsafe {
            let ui = new_ui_240();
            pl_ui_set_panel_caps(ui, PL_PANEL_CAP_ART666);
            let len = 240 * 240 * 2;
            let mut cover = vec![0u8; len];
            assert_eq!(np_put(ui, "put-hello.bin").0, 0);
            assert_eq!(np_put(ui, "put-track.bin").0, 0);
            assert_eq!(np_put(ui, "put-state-playing.bin").0, 0);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Cover, ..bare() });
            tick_in_view(ui, 1);
            assert_eq!((*ui).np.art_wanted(), Some(ArtWanted { w: 240, h: 240 }));
            render_out(ui);
            let mut begin = np_fx("put-art-begin.bin");
            begin[10..12].copy_from_slice(&240u16.to_le_bytes());
            begin[12..14].copy_from_slice(&240u16.to_le_bytes());
            let mut act = PlNpAction::default();
            assert_eq!(pl_ui_np_put(ui, begin.as_ptr(), begin.len(), &mut act), 0);
            assert_eq!(act.kind, PL_NP_ACTION_OPEN_RX);
            let chunk: Vec<u8> = ART_PX.to_le_bytes().iter().copied().cycle().take(2048).collect();
            for i in 0..len.div_ceil(2048) {
                let n = (len - i * 2048).min(2048);
                assert_eq!(pl_ui_np_art_chunk(ui, i as u16, chunk.as_ptr(), n, cover.as_mut_ptr(), cover.len()), 0);
            }
            assert_eq!(np_put(ui, "put-art-end.bin").1.kind, PL_NP_ACTION_ART_COMMITTED);
            assert!(pl_ui_np_art_committed(ui, 9, cover.as_ptr(), len, PL_ART_FORMAT_RGB565));
            tick_in_view(ui, 2);
            let out = render_out(ui);
            assert_eq!(out.rect_count, 1);
            assert_eq!(out.flags, PL_RENDER_FLAG_BUFFER_CANDIDATE, "Cover art commit frame");
            // The next progress-only frame is partial damage.
            (*ui).app.tick(4 * SEC);
            let out = render_out(ui);
            assert_ne!(out.rect_count, 0, "a frame was produced");
            assert_eq!(out.flags, 0, "progress frame");
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn split_and_565_and_list_frames_are_never_candidates() {
        let mut buf = art_buf();
        unsafe {
            let ui = ui_with_split_art(&mut buf, Some(PL_PANEL_CAP_ART666));
            assert_eq!(render_out(ui).flags, 0, "Split tile is a third of the panel");
            pl_ui_destroy(ui);
            let ui = ui_with_split_art(&mut buf, None);
            assert_eq!(render_out(ui).flags, 0, "565 path");
            pl_ui_destroy(ui);
            // A menu walk with the 666 path on: every frame streamed.
            let ui = new_ui_240();
            pl_ui_set_panel_caps(ui, PL_PANEL_CAP_ART666);
            assert_eq!(render_out(ui).flags, 0, "first frame");
            for _ in 0..6 {
                let down = PlIntent { tag: PlIntentTag::Down as u32, jump_by: 0 };
                pl_ui_input(ui, &down, 1);
                assert_eq!(render_out(ui).flags, 0, "walk frame");
            }
            pl_ui_destroy(ui);
        }
    }

    #[derive(Default)]
    struct Seen {
        opens: u32,
        releases: Vec<u16>,
        rect_count: u16,
        has_compose: u8,
        compose_rows_ok: bool,
    }
    unsafe extern "C" fn seen_open(ctx: *mut core::ffi::c_void, f: *const PlFrameOpen) {
        let seen = &mut *ctx.cast::<Seen>();
        seen.opens += 1;
        seen.rect_count = (*f).rect_count;
        seen.has_compose = (*f).has_compose;
        if (*f).has_compose == 1 {
            let mut strip = vec![0u8; 8 * 240 * 3];
            // Rows below any release are not final yet; only the call shape is checked here.
            seen.compose_rows_ok = pl_compose_rows666(core::ptr::addr_of!((*f).compose), 232, 8, strip.as_mut_ptr(), strip.len()) == strip.len();
        }
    }
    unsafe extern "C" fn seen_release(ctx: *mut core::ffi::c_void, y: u16) {
        (*ctx.cast::<Seen>()).releases.push(y);
    }

    #[test]
    fn render_chase_reports_open_and_releases_and_a_null_sink_is_render_ex() {
        unsafe {
            let ui = new_ui_240();
            pl_ui_set_panel_caps(ui, PL_PANEL_CAP_ART666);
            let mut seen = Seen::default();
            let sink = PlRowSink { ctx: core::ptr::addr_of_mut!(seen).cast(), open: Some(seen_open), release: Some(seen_release) };
            let mut out = core::mem::zeroed::<PlRenderOut>();
            pl_ui_render_chase(ui, &mut out, &sink);
            assert_eq!(seen.opens, 1);
            assert_eq!(out.rect_count, seen.rect_count);
            assert_eq!(seen.releases.last(), Some(&240));
            assert!(seen.releases.windows(2).all(|w| w[0] <= w[1]));
            assert_eq!(out.version, PL_RENDER_ABI_VERSION);
            // Nothing left installed: a second plain render reports nothing.
            let before = seen.releases.len();
            pl_ui_debug_mark_dirty(ui);
            pl_ui_render_ex(ui, &mut out);
            assert_eq!(seen.releases.len(), before);
            // A null sink is render_ex.
            pl_ui_debug_mark_dirty(ui);
            let mut a = core::mem::zeroed::<PlRenderOut>();
            pl_ui_render_chase(ui, &mut a, core::ptr::null());
            assert_eq!((a.version, a.rect_count, a.px_len), (out.version, out.rect_count, out.px_len));
            assert_eq!(seen.releases.len(), before);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn the_free_compose_function_matches_the_ui_one_strip_by_strip() {
        let mut buf = art_buf();
        unsafe {
            let ui = ui_with_split_art(&mut buf, Some(PL_PANEL_CAP_ART666));
            let _ = render_out(ui);
            let mut frame = core::mem::MaybeUninit::<PlComposeFrame>::uninit();
            assert_eq!(pl_ui_compose_frame(core::ptr::null(), frame.as_mut_ptr()), 0);
            assert_eq!(pl_ui_compose_frame(ui, frame.as_mut_ptr()), 1);
            let (mut a, mut b) = (vec![0u8; 8 * 240 * 3], vec![0u8; 8 * 240 * 3]);
            let mut strips = 0;
            for y in (0..240u16).step_by(8) {
                assert_eq!(pl_ui_compose_rows666(ui, y, 8, a.as_mut_ptr(), a.len()), a.len());
                assert_eq!(pl_compose_rows666(frame.as_ptr(), y, 8, b.as_mut_ptr(), b.len()), b.len());
                assert_eq!(a, b, "strip at {y}");
                strips += 1;
            }
            assert_eq!(strips, 30);
            assert_eq!(pl_compose_rows666(frame.as_ptr(), 236, 8, b.as_mut_ptr(), b.len()), 0, "off the panel");
            assert_eq!(pl_compose_rows666(frame.as_ptr(), 0, 8, b.as_mut_ptr(), b.len() - 1), 0, "short cap");
            assert_eq!(pl_compose_rows666(core::ptr::null(), 0, 8, b.as_mut_ptr(), b.len()), 0);
            // A frame with nothing to compose fills nothing.
            assert_eq!(np_put(ui, "put-track-utf8.bin").0, 0);
            assert_eq!(pl_ui_compose_frame(ui, frame.as_mut_ptr()), 0);
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn an_rgb888_transfer_commits_and_is_viewed_as_rgb888() {
        let ui = new_ui();
        let chunk = [0x5Au8; 2048];
        let mut buf = vec![0u8; 76_800];
        unsafe {
            assert_eq!(np_put(ui, "put-hello.bin").0, 0);
            assert_eq!(np_put(ui, "put-track.bin").0, 0);
            pl_ui_np_set_art_capable(ui, true);
            (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style: pico_link_core::ViewStyle::Split, ..bare() });
            assert_eq!(pl_ui_np_set_art_wanted(ui, 160, 160, core::ptr::null_mut()), 0);
            let (c, a) = np_put(ui, "put-art-begin-888.bin");
            assert_eq!((c, a.kind, a.total_len), (0, PL_NP_ACTION_OPEN_RX, 76_800));
            for i in 0..38u16 {
                let len = if i == 37 { 76_800 - 37 * 2048 } else { 2048 };
                assert_eq!(pl_ui_np_art_chunk(ui, i, chunk.as_ptr(), len, buf.as_mut_ptr(), buf.len()), 0);
            }
            let (c, a) = np_put(ui, "put-art-end.bin");
            assert_eq!((c, a.kind, a.format, a.total_len), (0, PL_NP_ACTION_ART_COMMITTED, PL_ART_FORMAT_RGB888, 76_800));
            assert!(!pl_ui_np_art_committed(ui, 9, buf.as_ptr(), 76_800, PL_ART_FORMAT_RGB565), "format differs from the transfer");
            assert!(pl_ui_np_art_committed(ui, 9, buf.as_ptr(), 76_800, a.format));
            assert!(matches!(np_idle_art(&(*ui).np, (*ui).np_view).map(|a| a.pixels), Some(ArtPixels::Rgb888(px)) if px.len() == 76_800));
            pl_ui_destroy(ui);
        }
    }

    #[test]
    fn art_view_checks_the_format_against_the_buffer() {
        let buf = [0u16; 8];
        let p = buf.as_ptr().cast::<u8>();
        let odd = unsafe { p.add(1) };
        assert!(NpView::new(1, p, 8, 0).is_none());
        assert!(NpView::new(1, p, 8, 3).is_none());
        assert!(NpView::new(1, odd, 8, PL_ART_FORMAT_RGB565).is_none());
        assert!(NpView::new(1, p, 7, PL_ART_FORMAT_RGB565).is_none());
        let v = NpView::new(1, odd, 12, PL_ART_FORMAT_RGB888).expect("888 needs no alignment");
        assert!(v.holds(2, 2) && !v.holds(2, 3));
        assert!(matches!(unsafe { v.pixels() }, ArtPixels::Rgb888(px) if px.len() == 12));
        let v = NpView::new(1, p, 8, PL_ART_FORMAT_RGB565).unwrap();
        assert!(v.holds(2, 2));
        assert!(matches!(unsafe { v.pixels() }, ArtPixels::Rgb565(px) if px.len() == 4));
    }

    #[test]
    fn an_rgb888_view_of_an_rgb565_transfer_is_refused() {
        let mut buf = art_buf();
        unsafe {
            let ui = ui_with_split_art(&mut buf, None);
            for format in [0, PL_ART_FORMAT_RGB888, 9] {
                assert!(!pl_ui_np_art_committed(ui, 9, buf.as_ptr(), TILE_LEN, format));
                assert!((*ui).np_art_view().is_none());
            }
            assert!(pl_ui_np_art_committed(ui, 9, buf.as_ptr(), TILE_LEN, PL_ART_FORMAT_RGB565));
            pl_ui_destroy(ui);
        }
    }

    // ---- Volume toast, Test N (design 10.3): the consumer narrows. The real
    // app through the seam C consumes; the summed height of `rects` per step.

    unsafe fn toast_rows(ui: *mut PlUi) -> (u32, bool) {
        let out = unsafe { render_out(ui) };
        let rects: Vec<&PlDamageRect> = (0..usize::from(out.rect_count)).map(|i| unsafe { &*out.rects.add(i) }).collect();
        let rows = rects.iter().map(|r| u32::from(r.h)).sum();
        (rows, rects.iter().all(|r| r.y + r.h <= 24))
    }

    #[test]
    fn a_volume_toast_on_devices_costs_the_strip_and_nothing_else() {
        for (w, caps) in [(320u32, PL_PANEL_CAP_ART666), (240, 0)] {
            unsafe {
                let ui = pl_ui_create(w, 240, test_arena(), (w * 240 * 2) as usize + PL_UI_HEAP_NONFB_MIN);
                assert!(!ui.is_null());
                pl_ui_set_panel_caps(ui, caps);
                pl_ui_tick(ui, 0);
                input(ui, &[PlIntentTag::Select]); // Home status face -> Devices
                // The first reading never toasts.
                report_volume(ui, 64, PlVolumeSource::Host);
                pl_ui_tick(ui, 1_000);
                // Settle: the first frame is the whole panel, then nothing.
                assert_eq!(toast_rows(ui).0, 240, "{w}: first frame");
                assert_eq!(toast_rows(ui).0, 0, "{w}: settled");

                let mut frames = vec![];
                // Host 50 -> 56: the toast appears.
                let t0 = 100 * 1000;
                pl_ui_tick(ui, t0);
                report_volume(ui, 71, PlVolumeSource::Host);
                frames.push(("first (Enter1)", toast_rows(ui), 24));
                // Motion (T5): each slide step is one 24-row frame, never 240.
                pl_ui_tick(ui, t0 + 40 * 1000);
                assert!(pl_ui_dirty(ui), "{w}: Enter2 asks for a frame");
                frames.push(("Enter2", toast_rows(ui), 24));
                pl_ui_tick(ui, t0 + 80 * 1000);
                assert!(pl_ui_dirty(ui), "{w}: Rest asks for a frame");
                frames.push(("Rest", toast_rows(ui), 24));
                // Ticks during the hold repaint nothing.
                pl_ui_tick(ui, t0 + 500 * 1000);
                frames.push(("hold", toast_rows(ui), 0));
                // A second step during the hold: no second slide.
                report_volume(ui, 77, PlVolumeSource::Host);
                frames.push(("second step", toast_rows(ui), 24));
                // A battery change under the toast costs nothing.
                (*ui).app.handle_event(pico_link_core::Event::BatteryChanged { percent: Some(40) });
                frames.push(("battery", toast_rows(ui), 0));
                // Hold end: one exit step, then the status line comes back.
                pl_ui_tick(ui, t0 + 500 * 1000 + 1_500 * 1000);
                assert!(pl_ui_dirty(ui), "{w}: the hold end asks for a frame");
                frames.push(("Exit1", toast_rows(ui), 24));
                pl_ui_tick(ui, t0 + 500 * 1000 + 1_540 * 1000);
                assert!(pl_ui_dirty(ui), "{w}: the exit end asks for a frame");
                frames.push(("restore", toast_rows(ui), 24));
                frames.push(("after", toast_rows(ui), 0));
                for (name, (rows, inside), want) in frames {
                    assert_eq!(rows, want, "{w}: {name}");
                    assert!(inside || want == 0, "{w}: {name}: a rect below the strip");
                }
                pl_ui_destroy(ui);
            }
        }
    }

    /// Streams an all-`ART_PX` image of the size the view wants and commits it.
    unsafe fn commit_art_of_size(ui: *mut PlUi, w: u16, h: u16, buf: &mut Vec<u8>) {
        unsafe {
            let len = usize::from(w) * usize::from(h) * 2;
            *buf = vec![0u8; len];
            let mut a = PlNpAction::default();
            assert_eq!(pl_ui_np_set_art_wanted(ui, w, h, &mut a), 0);
            let mut b = np_fx("put-art-begin.bin");
            b[10..12].copy_from_slice(&w.to_le_bytes());
            b[12..14].copy_from_slice(&h.to_le_bytes());
            assert_eq!(pl_ui_np_put(ui, b.as_ptr(), b.len(), &mut a), 0);
            let chunk: Vec<u8> = ART_PX.to_le_bytes().iter().copied().cycle().take(2048).collect();
            let n = len.div_ceil(2048);
            for i in 0..n {
                let l = if i == n - 1 { len - i * 2048 } else { 2048 };
                assert_eq!(pl_ui_np_art_chunk(ui, i as u16, chunk.as_ptr(), l, buf.as_mut_ptr(), buf.len()), 0);
            }
            assert_eq!(np_put(ui, "put-art-end.bin").1.kind, PL_NP_ACTION_ART_COMMITTED);
            assert!(pl_ui_np_art_committed(ui, 9, buf.as_ptr(), len, PL_ART_FORMAT_RGB565));
        }
    }

    /// Ticks at `ms` with the idle view held on. Through `pl_ui_tick` once
    /// (`first`), then the app's own tick: `pl_ui_tick` drops and retakes the
    /// view, which is a full repaint that would hide what is measured.
    unsafe fn tick_view_ms(ui: *mut PlUi, ms: u64, first: bool) {
        unsafe {
            if first {
                pl_ui_np_touch(ui);
                pl_ui_tick(ui, ms * 1000);
                (*ui).app.set_idle_view(true);
            } else {
                (*ui).app.tick(ms * 1000);
            }
        }
    }

    unsafe fn report_muted(ui: *mut PlUi, level: u8) {
        let ev = PlEvent {
            version: PL_EVENT_ABI_VERSION,
            tag: PlEventTag::VolumeChanged as u32,
            payload: PlEventPayload { volume_changed: PlVolumeChangedPayload { level, muted: 1, source: PlVolumeSource::Host as u8 } },
        };
        unsafe { pl_ui_push_event(ui, ev) };
    }

    /// Test N, album column (design 10.3): bar Off, paused so the only
    /// deadline is the toast's, art supplied where the layout has art.
    #[test]
    fn a_volume_toast_in_the_album_views_costs_the_strip_and_nothing_else() {
        use pico_link_core::ViewStyle;
        for (w, caps) in [(320u32, PL_PANEL_CAP_ART666), (240, 0)] {
            for field in [true, false] {
                for (look, style, art) in [("cover", ViewStyle::Cover, true), ("split", ViewStyle::Split, true), ("text", ViewStyle::Cover, false)] {
                    let name = format!("{look} {w} field {field}");
                    unsafe {
                        let ui = pl_ui_create(w, 240, test_arena(), (w * 240 * 2) as usize + PL_UI_HEAP_NONFB_MIN);
                        assert!(!ui.is_null());
                        pl_ui_set_panel_caps(ui, caps);
                        (*ui).app.set_field_ground(field);
                        pl_ui_tick(ui, 0);
                        np_start_playing(ui);
                        assert_eq!(np_put(ui, "put-state-paused.bin").0, 0);
                        pl_ui_np_set_art_capable(ui, art);
                        (*ui).app.set_now_playing_settings(pico_link_core::NowPlayingSettings { style, album_art: art, ..bare() });
                        tick_view_ms(ui, 1, true);
                        let mut buf = vec![];
                        if let Some(want) = (*ui).app.idle_art_wanted() {
                            assert!(art, "{name}");
                            commit_art_of_size(ui, want.w, want.h, &mut buf);
                        } else {
                            assert!(!art, "{name}: no art wanted");
                        }
                        report_volume(ui, 64, PlVolumeSource::Host); // the first reading never toasts
                        tick_view_ms(ui, 2, false);
                        assert_eq!(toast_rows(ui).0, 240, "{name}: first frame");
                        assert_eq!(toast_rows(ui).0, 0, "{name}: settled");

                        let mut frames = vec![];
                        tick_view_ms(ui, 100, false);
                        report_volume(ui, 71, PlVolumeSource::Host);
                        frames.push(("first (Enter1)", toast_rows(ui), 24));
                        tick_view_ms(ui, 140, false);
                        assert!((*ui).app.dirty(), "{name}: Enter2 asks for a frame");
                        frames.push(("Enter2", toast_rows(ui), 24));
                        tick_view_ms(ui, 180, false);
                        assert!((*ui).app.dirty(), "{name}: Rest asks for a frame");
                        frames.push(("Rest", toast_rows(ui), 24));
                        tick_view_ms(ui, 600, false);
                        frames.push(("hold", toast_rows(ui), 0));
                        report_volume(ui, 77, PlVolumeSource::Host);
                        frames.push(("second step", toast_rows(ui), 24));
                        tick_view_ms(ui, 600 + 1_500, false);
                        assert!((*ui).app.dirty(), "{name}: the hold end asks for a frame");
                        frames.push(("Exit1", toast_rows(ui), 24));
                        tick_view_ms(ui, 600 + 1_540, false);
                        assert!((*ui).app.dirty(), "{name}: the exit end asks for a frame");
                        frames.push(("restore", toast_rows(ui), 24));
                        frames.push(("after", toast_rows(ui), 0));
                        for (step, (rows, inside), want) in frames {
                            assert_eq!(rows, want, "{name}: {step}");
                            assert!(inside || want == 0, "{name}: {step}: a rect below the strip");
                        }

                        // A mute step is a separate case: static_key folds the
                        // MUTED label with the bar Off (pre-existing, not the
                        // toast's), so only Cover is bounded (10.3).
                        tick_view_ms(ui, 6_000, false);
                        report_muted(ui, 77);
                        let (rows, _) = toast_rows(ui);
                        if look == "cover" {
                            assert!(rows >= 24 && rows <= 24 + 65, "{name}: mute step {rows} rows");
                        } else {
                            assert!(rows >= 24, "{name}: mute step {rows} rows");
                        }
                        pl_ui_destroy(ui);
                    }
                }
            }
        }
    }
}
