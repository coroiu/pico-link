# Rust UI heap sized per board

Bead `pico-link-24wp.15` (L6 of `2026-12-06-two-face-layout.md`). Ada, 2026-12-06.
Design and measurement plan only. Implementation goes to Ruby.

## 1. Facts (measured on main 8421eea, both boards built in a scratch dir)

| | Pimoroni (240x240) | pico_link_hw (320x240) |
|---|---|---|
| Rust arena `ui_ffi::HEAP_MEM` (`ui-ffi/src/lib.rs:157`) | 196,608 B (192 KiB) | 196,608 B |
| Framebuffer (W*H*2) | 115,200 B | 153,600 B |
| **Non-FB room in the arena** | **81,408 B (79.5 KiB)** | **43,008 B (42.0 KiB)** |
| `.data` / `.bss` | 41,784 / 288,704 B | 8,400 / 261,584 B |
| `__end__` (end of static RAM) + 2 KB `.heap` | 0x20052D70 + 0x800 | 0x20044118 + 0x800 |
| core0 stack (48 KiB, `PICO_STACK_SIZE=0xC000`) | 0x20076000..0x20082000 | same |
| **Free SRAM between `.heap` and stack bottom** | **142,992 B (139.6 KiB)** | **202,472 B (197.7 KiB)** |

The two-face doc's "~77 KiB / ~38 KiB" was slightly low; the real figures are
79.5 / 42.0 KiB. Its conclusion stands: the custom board loses 38,400 B of
non-FB room.

What the free gap is: newlib `malloc` space. Its `_sbrk` grows from `__end__` to
`__HeapLimit` = 0x20080000. The only C `malloc` users are libldac
(`ldacBT_get_handle` / `init_handle_encode`, once, lazily on the first LDAC
stream; size not on record). The hw build never streams LDAC (no BT), so its gap
is truly unused today.

Two hazards that already exist, outside this bead (suggest one follow-up bead):
`_sbrk`'s limit (0x20080000) lies 40 KiB *inside* the core0 stack, so nothing
stops a C malloc from colliding with a deep stack. The 48 KiB stack also runs
through SCRATCH_X. That is harmless only because core1 runs on its own
`s_core1_stack` (`a2dp.c:2816`).

There is **no heap high-water counter**. `LlffHeap` exposes `used()`/`free()`
(current values only). Nobody has measured peak use, so today's 81 KiB of headroom
is known to be enough but not known to be needed.

## 2. Measurement plan (do this first, Ruby)

### 2a. Counter

In `ui-ffi` (not `core`: the allocator is platform plumbing), wrap `LlffHeap`.

```rust
struct CountingHeap { inner: LlffHeap, peak: AtomicUsize, fails: AtomicU32 }
// GlobalAlloc::alloc: p = inner.alloc(l);
//   if p.is_null() { fails += 1 } else { peak.fetch_max(inner.used()) }
// dealloc: inner.dealloc(..)   (no bookkeeping, used() is LLFF's own O(1) field)
```

Use `inner.used()`, not a sum of `layout.size()`. LLFF rounds every block up to
8 B alignment with a 16 B minimum, and widget trees are many small blocks, so
`layout.size()` would under-count. The cost is one extra critical section per
alloc. `rebuild_root` runs about 20 times a second, so that is negligible.

New FFI, global (no `ui` pointer, so it also works when `pl_ui_create` failed):

```c
typedef struct { uint32_t version, arena_bytes, used_bytes, peak_bytes, fail_count; } PlHeapStats;
void pl_ui_heap_stats(PlHeapStats *out);   /* version = 1 */
```

### 2b. Reading it over CDC

`main.c` already logs once a second (the shared report clock near
`main.c:990`). Add one line, printed after `pl_ui_create` and then only when
`peak_bytes` has changed:

```
heap: arena=196608 used=N peak=N nonfb_peak=N fails=0 c_arena=N
```

`nonfb_peak = peak - W*H*2`. `c_arena = mallinfo().arena`, which is newlib's
`sbrk` high-water and covers the C side as well. `ldac_bench.c:84` already uses
`mallinfo`. Capture with `cdc_reader.py`.

### 2c. Workload (under 10 minutes, Pimoroni, `PL_DEBUG_REMOTE=ON`, intents via `cdc_sender.py`)

Visit every root and every sub-page once. Then cover the paths that allocate the
most:
- a scan in a busy RF room (longest device list);
- the EQ preset list at the maximum preset count, plus one web-companion
  library fetch and one AutoEQ import (`HOST_OP`);
- a filled fault strip;
- 30 s of LDAC streaming, which also gives `c_arena` with the libldac handle
  live.

Record the final `peak`/`nonfb_peak`. If `fails` is not 0, the run is a finding,
not a measurement.

### 2d. 320x240 projection

The custom board cannot reach the BT screens (no radio). So project it:
`peak_320 = 153,600 + nonfb_peak_240 * r + 0.5 KB`.
- `r` is the ratio of non-FB peaks, 320 vs 240, over the same tour in the
  headless emulator at both panel sizes. Put the same `CountingHeap` wrapper on
  the emulator's `#[global_allocator]` behind a feature flag. Host pointers are
  8 B, so host absolute numbers over-count; only the ratio is used.
- Expect `r` close to 1. Allocations scale with widget count, not pixels, and
  the landscape face adds width, not rows.
- The 0.5 KB is the now-playing model. Its strings are fixed arrays
  (title/artist 128 B each, host 32 B, `now-playing-protocol.md:245`) inside
  `App`. Art lives in PSRAM regions owned by C, never in this heap
  (`psram-bringup.md` D6).

**Expected outcome:** the 320 board needs `153,600 + nonfb_peak_240 + ~0.5 KB`.
It fits in 43,008 B of non-FB room unless the 240 peak is already above about
42 KiB, which the measurement decides.

## 3. Mechanism: C-owned arena, sized in `board.h`, handed to `pl_ui_create`

### Options

| Option | Verdict |
|---|---|
| **A. C-owned arena** (Fern's recommendation) | **Chosen.** All board geometry stays in one file. Size is a C `_Static_assert`-able constant. The staticlib stays board-agnostic. |
| B. Link-time symbol (`__pl_ui_heap_start/end` from the linker script) | Rejected. pico-sdk 2.1.1 has no linker-fragment hook (`CMakeLists.txt:269`). We would have to fork `memmap_default.ld` for one number. |
| C. Build-time const (CMake -> env -> ui-ffi `build.rs`) | Rejected. **This is the quick fix that bites.** Both boards share one cargo target dir, so a heap size baked into `libui_ffi.a` survives a board switch unless cargo's rerun-if-env-changed is perfect. A stale arena is invisible until it OOMs. |
| D. Give Rust all free SRAM (`__end__` to stack bottom) | Rejected. It takes newlib's `sbrk` space, and libldac's malloc then fails. |

### Exact change

`board.h`, one shared line plus geometry already there:

```c
#define PL_UI_HEAP_NONFB_BYTES 81408u   /* today's measured-safe non-FB room; revise from sec 2 */
#define PL_BOARD_UI_HEAP_BYTES \
    ((uint32_t)PL_BOARD_LCD_WIDTH * PL_BOARD_LCD_HEIGHT * 2u + PL_UI_HEAP_NONFB_BYTES)
```

- Pimoroni: 115,200 + 81,408 = **196,608 B**, exactly today's value.
- hw: 153,600 + 81,408 = **235,008 B** (+38,400 B).

`main.c`:

```c
static uint8_t s_ui_heap[PL_BOARD_UI_HEAP_BYTES] __attribute__((aligned(8)));
_Static_assert(PL_BOARD_UI_HEAP_BYTES >= PL_BOARD_LCD_WIDTH * PL_BOARD_LCD_HEIGHT * 2u + PL_UI_HEAP_NONFB_MIN, "...");
struct PlUi *ui = pl_ui_create(PANEL_WIDTH, PANEL_HEIGHT, s_ui_heap, sizeof s_ui_heap);
```

`ui-ffi`, with the signature extended rather than a second init call, so the
arena cannot be forgotten:

```rust
pub extern "C" fn pl_ui_create(width: u32, height: u32, heap: *mut u8, heap_len: usize) -> *mut PlUi
pub const PL_UI_HEAP_NONFB_MIN: usize = 16 * 1024; // also emitted to the header by cbindgen
```

- The Rust `HEAP_MEM` static and the `HEAP_SIZE` const are deleted.
  `ensure_heap_initialized(heap, heap_len)` keeps its once-only latch.
- The first call latches `(heap, heap_len)`. A later call (after
  `pl_ui_destroy`) must pass the identical pair, else it returns null.
- Before `App::new`, return null if any of these hold:
  - `heap` is null or not 8-aligned;
  - `heap_len < w*h*2 + PL_UI_HEAP_NONFB_MIN`;
  - the latch mismatches.

  This replaces "OOM inside App::new, then panic" with a clean null.
- Under `cfg(test)` the arguments are validated and otherwise ignored (std
  allocator), as today.
- Callers to update: `main.c:408`, `ldac_bench.c`, and the ui-ffi doc/tests.
  This is a C ABI break, but both sides build together and the header is
  regenerated by cbindgen (`CMakeLists.txt:243`), so no version field is needed.

`PL_UI_HEAP_NONFB_MIN` (16 KiB) is a sanity floor, not the sizing target. Set it
from the section 2 measurement: about 1.25 x `nonfb_peak_240`. It is the
compile-time tripwire. `PL_UI_HEAP_NONFB_BYTES` is the generous runtime size.

Pixels are unaffected: the arena moves from a Rust `.bss` symbol to a C `.bss`
symbol of the same size on the Pimoroni. 240x240 output stays byte-identical.

## 4. SRAM headroom (custom board)

- Today the free gap is 202,472 B. After +38,400 B it is **164,072 B
  (160.2 KiB)**. This displaces nothing: the hw build has no libldac malloc and
  no BTstack.
- Future BT over ESP32 HCI: the Pimoroni-minus-hw static delta (BTstack, A2DP,
  LDAC `.data`) is 60,504 B. Today's cyw43 share of that will not carry over, so
  this is an upper bound. That leaves **~103 KB** minus the libldac handle (the
  `c_arena` reading from sec 2).
- The heap could grow by roughly another 100 KB on the hw board before BT
  arrives, and by ~60 KB after it. The 38 KB the 320 face needs is about a third
  of the current slack.
- Pimoroni: 142,992 B free, unchanged by this bead.

## 5. Framebuffer outside the Rust heap (C-owned)

### What it would take

- `FrameBuffer565` (`core/src/render/framebuffer.rs:53,75`, today
  `HeapBuffer(Vec<u16>)`) gains a borrowed-storage backend (`&'static mut [u16]`).
  That is still platform-free, so the seam is fine.
- The emulator keeps `Vec`.
- FFI becomes `pl_ui_create(w, h, fb, fb_len, heap, heap_len)`.

### Effect on damage-rect blits

None functionally. C already DMAs from the pointer that `pl_ui_render_ex`
returns, under the "borrowed until the next mutating call" contract
(`lib.rs:26`). With a C-owned framebuffer that pointer would simply be C's own
buffer. The contract keeps C from reading while Rust holds `&mut`, so there is no
new aliasing.

### Gains

- The Rust heap becomes panel-independent (one 81 KiB constant for both boards).
- The framebuffer becomes a named, map-visible symbol.
- Double-buffering or a PSRAM framebuffer (ADR 2026-09-02 A4,
  `psram-bringup.md` free region) becomes a C decision with no Rust change.

### Costs

- A core render-type change touching `core`, the emulator and the tests.
- A `'static mut` slice in ui-ffi.
- Total SRAM is the same.

### Verdict

**Not now.** Option A alone fixes the problem with no change to `core`. A
framebuffer inside the heap is a "cheap and right" choice: it is load-bearing
only through the one sizing formula above. Switch when its trigger fires: the
first time anyone wants a second framebuffer, or wants the framebuffer in a
specific memory (PSRAM or a fixed bank for DMA). At that point, do it as its own
bead.

## 6. Failure behaviour at boot

### Today

An OOM inside `pl_ui_create` (for example, the arena is too small for a new
panel) runs this chain:

1. The default alloc-error panic fires.
2. `pl_ui_panic_hook` calls `pl_panic_record_rust` and reboots.
3. `pl_panic_report_and_clear()` (`main.c:207`) runs *before* `pl_ui_create`
   (`main.c:408`), so the retry flag is cleared on every boot.
4. It panics again.

The result is an **infinite panic/reboot loop**. USB re-enumerates every cycle,
which is the macOS pattern the CDC-panic notes warn about, and the main loop
never runs, so CDC BOOTSEL is unavailable.

The existing `ui == NULL` path also has a gap: it spins in
`tight_loop_contents()` without draining the log ring, so its own
"pl_ui_create FAILED" line is never seen.

### Design

1. **Compile time:** `_Static_assert` in `main.c` (sec 3). A misconfigured
   `board.h` fails the build.
2. **Run time:** `pl_ui_create` pre-validates the arena (sec 3) and returns
   null. The framebuffer is the first and largest allocation, and after that
   check `App::new` can only fail if `PL_UI_HEAP_NONFB_MIN` is under-sized,
   which the measurement prevents.
3. **The C null path** becomes a *serviced* halt with no reboot:
   - fill the panel solid red (`st7789` is already up at `main.c:227`);
   - log `pl_ui_create FAILED` together with `pl_ui_heap_stats`;
   - loop on `pl_log_ring_drain(); sleep_ms(10);` forever.

   USB stays alive because `tud_task` runs on the 0xC0 worker IRQ, not the
   superloop. So the iface-4 control-transfer BOOTSEL (needs no debug build)
   still reflashes it without a button press.
4. **OOM at runtime** (after boot) keeps today's behaviour: panic, record,
   reboot. The panic message is "memory allocation of N bytes failed". The new
   `fail_count` and `peak_bytes` are worth adding to the panic record in a
   follow-up, not here. A runtime OOM is not deterministic at boot, so it does
   not loop.

## 7. Tasks (Ruby, one bead each)

1. `CountingHeap` + `pl_ui_heap_stats` + the CDC `heap:` line + the emulator
   feature-flag wrapper. Tess runs the sec 2c tour on the Pimoroni and the 2d
   ratio in the emulator, then banks `nonfb_peak_240`, `r` and `c_arena` on this
   bead.
2. Arena move:
   - `board.h` constants;
   - the `pl_ui_create` signature;
   - pre-validation;
   - `_Static_assert`;
   - the serviced-halt null path.

   Acceptance: Pimoroni goldens and panel byte-identical; Pimoroni arena still
   196,608 B; hw arena 235,008 B, read from the `heap:` line on the custom
   board.
3. (Optional follow-up, not this epic) Cap `_sbrk` at `__StackBottom` instead of
   0x20080000.

Task 2 does not depend on task 1's numbers to ship: `PL_UI_HEAP_NONFB_BYTES =
81408` preserves today's headroom on both boards. Task 1's numbers then set
`PL_UI_HEAP_NONFB_MIN` and decide whether 81,408 B is generous or tight.
