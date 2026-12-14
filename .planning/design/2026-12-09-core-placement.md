# Core placement: is core 1 free, why LDAC loads core 0, and should Bluetooth or rendering move

Ada, 2026-12-09. Bead `pico-link-pafr`. Desk design, no code, no hardware round.
Answers Andreas's questions of 2026-12-09. Builds on, and does not overturn:
`decisions/2026-09-02-core1-allocation-and-the-repaint-ceiling.md`,
`decisions/2026-09-03-ldac-encoder-on-core1.md` (sec 4.3, 11.0, 11.3, 12),
`design/2026-09-23-core1-encoder-default.md`, `design/2026-12-08-field-speed.md`
(sec 5-6).

## 0. Answers in five lines

1. **Core 1 has spare time, not spare bandwidth.** About 65% of its time is idle at
   LDAC 990. But both cores share one 16 KB XIP cache, the QSPI flash port and the
   SRAM fabric, so work placed there still slows core 0.
2. **LDAC loads core 0 through the send path, not the encoder.** At 990 kbps core 0
   pushes ~190 packets/s of 679 B through BTstack and the CYW43 gSPI bus. That bus
   is CPU-driven, in 64-byte chunks. All of it runs in the 0xFF background *IRQ*,
   so a spin loop counts it as "interrupt load".
3. **Do not move Bluetooth to core 1 now.** It is an epic-sized concurrency rewrite.
   The core1 quiesce handshake deadlocks by construction if left as is. Its payoff
   is unmeasured, and a much cheaper fix to the same cost (`pico-link-lyv`) has
   never been tried.
4. **Do not move rendering to core 1.** The 2026-09-02 ruling stands: it puts Rust
   on two cores and shares core 1 with the encoder without a scheduler.
5. **Measure first:** one instrumentation bead on both boards. Then `lyv` if the
   send path dominates on the Pimoroni. Option A only on the trigger in sec 4.

## 1. Figures: measured vs assumed

### Measured (source in brackets)

| Figure | Value | Source |
|---|---|---|
| Core 1 encode per 2667 us block (128 samples @ 48 kHz), LDAC 990, libldac in SRAM | 809-945 us, **30-35% of core 1** | bead `pafr` description (a2dp `enc_mean_us` report) |
| Core 0 SRAM spin loop lost to interrupts, streaming LDAC 990 | **50%** (flash 50 MHz); **42%** at 75 MHz flash | field-speed sec 5; `isko.26` DEMO |
| Same, before the link is up | 8% | field-speed sec 5 |
| Full frame, own time before streaming / under LDAC | ~32 ms / 60-80 ms (50 MHz flash); 62 ms median at 75 MHz | field-speed sec 5, 6 |
| XIP misses under LDAC | ~500k/s, "mostly interrupt/core1 traffic" | field-speed sec 5 |
| G0 core 0 split, encoder still on core 0 (Sep 2026) | encode 56.2%, **send path (grant handler) 22.1%**, ring/level/seal 3.6%, USB pump + cyw43 bg + run loop ~11% (by subtraction) | core1 ADR sec 11.0 (`nli.1`) |
| Send path per media packet | ~1190 us CPU at 186-192 pkt/s, 679 B payload | core1 ADR sec 11.3 |
| Contention footprint of core 1 on core 0 (libldac then in flash) | 1.61x of the 6.1x G3 render factor | `pico-link-7s1` |
| PCM ring | 32 KB = ~170 ms at 48 kHz/16-bit stereo | `pcm_ring.h:46` |

### Read from code (structural, not a measurement)

- `pl_a2dp_send_media_packet`, BTstack, the cyw43 driver and every BTstack timer run
  in the async_context background IRQ at 0xFF on core 0 (`bt_transport_cyw43.c:1`,
  `bt_transport_esp32.c:5-30`). The USB pump is a 0xC0 user IRQ (`usb_pump.c:42`)
  that runs `tud_task`, `pl_usb_audio_task` and the drain servo every 1 ms. DSP and
  the encode run on core 1 (`a2dp.c:1952`).
- CYW43 SPI: `CYW43_BUS_MAX_BLOCK_SIZE` 64. `cybt_mem_write` splits a ~683 B ACL
  write into ~11 chunks, and each chunk sets and restores the backplane window
  (core1 ADR sec 11.3). This is CPU-polled bus work, not DMA-then-sleep.
- Custom board: HCI goes over UART1 at 3 Mbaud with DMA on both directions, and one
  shared `DMA_IRQ_1` handler only polls BTstack data sources
  (`hal_uart_dma_rp2350.c:11,84`). Per packet: one DMA kick, one completion IRQ.

### Assumed / unknown (must not be designed against)

- **How today's 42-50% splits.** G0's ~33% non-encode share is from September, with
  a different instrument and older code (no aptX/DSP/mic/volume yet). The 50%
  share was never split by source.
- Whether USB audio was streaming in the "8% before link up" reading.
- **The custom board's core 0 interrupt load under LDAC. Never measured.** I expect
  it to be far lower than the Pimoroni's because UART DMA replaces polled gSPI.
  That expectation is the single most decision-relevant unknown.
- What core 0 gains from removing work. Sec 12.1 of the core1 ADR is the standing
  warning: freed core-0 time is not gained throughput while the cores contend.

## 2. Why LDAC raises core 0 load (the mechanism)

At LDAC 990 core 0 still owns, per second: ~190 media packets through
BTstack/L2CAP/HCI and the transport, 1000 USB pump ticks, the BTstack run loop and
timers, and the cyw43 background poll. With the encoder gone, the send path was
two-thirds of the remaining steal at G0. On the Pimoroni each packet costs
~11 polled gSPI chunk transactions plus window changes.

All of this code runs from flash. That is why going from 50 to 75 MHz flash cut the
interrupt share from 50% to 42%: the IRQ work is fetch-bound, not wire-bound.
Render runs in thread context and is preempted by all of it, so the frame time
roughly doubles (32 -> 60-80 ms).

## 3. Options

### A. BTstack + HCI transport + their IRQs on core 1, with the encoder

What must change (inventory, from code):

1. **Init core.** async_context binds its IRQ to the core that initialises it, so
   `cyw43_arch_init` (Pimoroni) or our `async_context_threadsafe_background` (custom)
   must run on core 1. The cyw43 host-wake GPIO IRQ, PIO and DMA follow. Every
   cyw43 call made from core 0 must then hold the async_context lock.
2. **The two rings across the seam.** The UI->BT pending queue and the BT->UI event
   ring (`bt.c` ~1300-1360, `pl_bt_ring_push`) are locked with
   `save_and_disable_interrupts`. That lock does nothing across cores. Both must
   move to spin-lock critical sections.
3. **Shared-state audit.** There are ~59 interrupts-off sections: persist 17,
   volume 10, usb_config_itf 11, bt 5, usb_np_itf 4, media_keys 3, pl_log_ring 3,
   and others. Each one that guards state shared with BTstack context becomes a
   cross-core race. Every multi-word status snapshot the UI reads (codec, bitrate,
   scan list, connection state) needs a seqlock or a copy-out.
4. **Logging.** BTstack-context code calls `pl_log`, and `pl_log_ring` is
   explicitly not core-1 safe (core1 ADR invariant 4). It needs a cross-core ring.
5. **Flash writes reverse direction.** `persist.c` writes run from the BTstack
   pending queue, so they would run on core 1, with core 0 as the lockout victim.
   Core 0 then parks with interrupts off while it holds the USB ISO path and Rust
   render from XIP. `flash_lockout.c` and its START/END timeout ruling (sec 7.1)
   are built one-way and must become symmetric.
6. **The quiesce handshake deadlocks (load-bearing).**
   `pl_a2dp_core1_quiesce_and_wait` (`a2dp.c:2901`) spins in BTstack context
   until the core 1 thread reports it is quiesced. It is called from
   STREAM_ESTABLISHED (`a2dp.c:4227`) and from the release path. With BTstack on
   core 1 the spinning IRQ preempts the thread it waits for. It always times out
   at 5 ms and then writes shared fields while an encode is half done. The encoder
   has to become an IRQ-level task, or the quiesce has to become asynchronous. That
   is a redesign of the 2026-09-03 ADR's sec 4, not a port.
7. **Invariants flip.** Core1 ADR sec 4.3 invariants 4, 5 and 6 (no pl_log, no
   BTstack/cyw43/flash, no bt ring pushes on core 1) all invert. That ADR needs
   superseding.

Budget on core 1, assumed: encode 30-35% + send path (22% at G0, possibly more,
because core 1 would now fetch BTstack code against core 0's render) + run loop
≈ 60-75%. It fits, but headroom halves. The encoder gains preemption jitter, and
the 170 ms PCM ring absorbs it. Its gain on core 0 is everything BTstack-side, but
**the size of that gain is unmeasured**, and the contention it leaves behind
(ADR 12.1) is not removed.

Cost: an epic of 6-10 beads, mostly concurrency correctness. These are the bugs
this project has paid most for ("fixes introduce their own races").
**Verdict: not now. Trigger in sec 4.**

### B. Rendering on core 1

Rejected for the reasons recorded in the 2026-09-02 ADR: allocator, `PlUi`
ownership, SPI1/DMA, and Rust entered from two cores. New since then: core 1
already has a thread-mode tenant and no scheduler. Render (~32 ms monolithic) and
encode (one block per 2.67 ms) can only share it if the encoder becomes a
high-priority core-1 IRQ. Best case, assumed: a full frame is ~32/0.65 ≈ 50 ms
plus contention. That is barely better than today's 62 ms and costs more than A.
**Verdict: reject.**

### C. Status quo placement, less work on core 0

- **`pico-link-lyv` (send path).** Measure-only bead, open since September, never
  run. It is the largest known item: 22% at G0. The suspected fix is
  contained and upstreamable: keep the backplane window across one contiguous
  `cybt_mem_write`. Pimoroni only; the custom board has no gSPI.
- **Render work.** Ground fill measured at 15 ms (~39 cycles/px) against the 7 ms
  assumed (field-speed sec 5), so it still has room. Fewer consecutive full frames
  per transition. Both belong to Fern.
- Cheap, reversible, and no seams move. **Verdict: this is the path.**

### D. USB / IRQ placement only

- The cyw43 bus is polled, not IRQ-driven, so there is no small IRQ to move apart
  from BTstack itself, which is option A.
- Moving USBCTRL plus the 0xC0 pump to core 1 would make it a lockout victim with
  the real-time ISO path. The G0 tail containing the pump was ~11% combined.
- **Verdict: reject unless the measurement shows USB at 10 points or more of
  core 0.**

## 4. Recommendation: measure-first plan and stopping rule

**M1, one bead (Ruby builds, Tess measures), both boards, no behaviour change:**

- **Per-IRQ cycle accounting.** At init, wrap each installed vector: read the
  handler with `irq_get_vtable_handler`, then install a trampoline that reads
  DWT CYCCNT on entry and exit and calls the original. Cover USBCTRL, the pump
  user IRQ, the async_context background IRQ, the cyw43 GPIO/PIO/DMA IRQs, DMA_IRQ_1
  (custom board) and TIMER alarms.
  - Accounting is per core and nesting-aware: subtract child time from the parent
    with a small per-core depth stack.
  - Plus busy-us timers inside the background IRQ around `pl_a2dp_send_media_packet`,
    the same style as G0.
  - Plus the SRAM spin probe from `isko.26` as the closing total.
  - Report through a `pl_prio` slot, not `pl_log`.
- **Runs.** LDAC 990, 60 s per arm:
  - Arms: link up and idle, streaming with render idle, streaming with the menu
    being driven.
  - Pimoroni and custom board. The custom board needs no panel for the IRQ split.
- **Pass condition for the instrument.** The per-source sum is within 10 points
  of the spin-probe total, as G0 closed to 0.9 points. If it does not close, the
  instrument is wrong. Do not read the split.

**Decide from M1:**

1. Pimoroni send path ≥ 15 points of core 0 -> run `lyv` (measure, then patch the
   driver per sec 11.3's preference order).
2. Custom board total interrupt load ≤ 20% -> core placement is closed for that
   board. UI speed is a render-work question (C).
3. **Option A is reopened only if all three hold** after `lyv` (and C) land:
   - (a) on the board that matters, BTstack plus transport is still ≥ 20 points of
     core 0;
   - (b) a full frame under LDAC is still > 45 ms, or a focus move > 25 ms, at
     75 MHz flash;
   - (c) Andreas accepts a 6-10 bead concurrency epic for it.

   A must then begin with a design for item 6 (quiesce), not with code.

**Stopping rule.** At most two hardware rounds for M1, each held to ~10 min
(Andreas's cap). If the sum still does not close after round two, stop and record
the split as unattributed. Do not chase the tail (the core1 ADR 11.5 precedent). Do
not start A on an unclosed measurement.

## 5. Risks and documents touched

- **Measurement traps** already learned: the screensaver must be defeated (render
  numbers go false otherwise); the CDC console is not line-atomic; a zero reading
  means the counter never ran. Trampoline overhead is ~10-20 cycles x ~2-3k IRQs/s
  (assumed), which is negligible; state it in the result.
- Wrapping SDK vectors must happen after every `irq_set_exclusive_handler` and
  shared-handler install, or it silently misses one. Assert the trampoline count
  at boot.
- `lyv` is a vendored-driver patch, with the fork debt flagged in core1 ADR 11.3.
- Touches: `decisions/2026-09-02-core1-allocation-and-the-repaint-ceiling.md`
  (B is re-affirmed); `decisions/2026-09-03-ldac-encoder-on-core1.md`
  (A would supersede sec 4.2-4.3 and sec 6); `design/2026-12-08-field-speed.md`
  (C's render items); bead `pico-link-lyv` (promoted to the first fix).
  No ADR changes unless A triggers.

## 6. Tasks

1. M1 per-IRQ accounting + spin probe, both boards -> Ruby (build), Tess
   (measure). New bead, child of nothing, related to `pafr` and `lyv`.
2. `pico-link-lyv`, gated on M1 rule 1 -> Ruby + Tess.
3. Render work under C -> Fern design first (ground-fill kernel, frames per
   transition).
4. Option A -> no bead until the sec 4 trigger fires.
