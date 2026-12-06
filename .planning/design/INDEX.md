# Design documents index

One design per file, `YYYY-MM-DD-short-title.md`. Newest last within each group.
Research lives in `.research/findings/`; decisions in `.planning/decisions/`;
status in `.planning/progress.md`.

**Do not delete superseded entries — mark them Superseded/Amended and say by what.**

## UI / UX

| Date | Doc | What it settles | Status |
|---|---|---|---|
| 2026-08-28 | `2026-08-28-on-device-ui.md` | The whole on-device UI (v5): navigation model, Home, the nine Home states, the fallback chain, the wizard, settings, the three-tier enabling work list. **The parent design of record.** | Live; sections 6.1/6.3 amended by the meter and volume docs below |
| 2026-08-29 | `2026-08-29-button-rail-edge-region.md` | The button rail and the chrome edge region; `PanelOrientation`'s `button_edge`/`slot_order` | Live |
| 2026-09-01 | `2026-09-01-home-alignment-grid.md` | Home's one grid, two rules; kills the accumulating `cursor_y` rhythm and the Bitwarden shield | Live |
| 2026-09-01 | `2026-09-01-home-fault-strip.md` | Red fault rows bottom-anchored in the hero body (abs y164..218) | **Superseded** by `2026-09-07-home-fault-strip.md` (the concept survives; the row anatomy, width budget, value slot, freshness windows and the no-X ruling do not) |
| 2026-09-02 | `2026-09-02-a-button-label-rule.md` | A's label and liveness come from `Widget::activation` alone, never a `ChromeContribution` | Live |
| 2026-09-02 | `2026-09-02-device-page.md` | Per-device settings, codec choice, the field-list mechanic | Live |
| 2026-09-02 | `2026-09-02-field-list-widget-ruling.md` | One row primitive, two containers | Live |
| 2026-09-03 | `2026-09-03-vertical-out-meter.md` | The vertical stereo OUT meter beside the rail; geometry, gap rhythm, absent-never-frozen. **Supersedes the parent doc's horizontal-meter placement.** Section 8 carries the forward constraint that killed a `gauge_edge()` VOL strip. | Live (32 segments as of `pico-link-53c`) |
| 2026-09-07 | `2026-09-07-volume-on-display.md` | Volume is a number in the title bar, not a bar beside the meter; the mute word; the banner remedies; the screensaver wake policy by `source`; the `None` rule. **Amends the parent doc's 6.3 and the volume-sync doc's section 10.** | Design of record, unbuilt (`pico-link-4v2.6`) |
| 2026-09-07 | `2026-09-07-ldac-quality-selector.md` | The four-entry LDAC quality picker (990/660/330/Adaptive), live-apply-on-press with no confirm, and what Adaptive shows on Home: the live number plus a dim `ADAPTIVE` tag. **Supersedes the device-page doc's 3.2** (which rendered the word `Adaptive` in place of a number) and renames the row to `QUALITY`. **AMENDMENT 5 (2026-09-08, `pico-link-zl75`)** adds §7.1: the disconnected presence gate `ldac_quality != 0` is withdrawn (it made the row reachable only by having already used it) in favour of a separate persisted `ldac_seen` capability bit. | Design of record, unbuilt (`pico-link-7jol.2`) |
| 2026-09-07 | `2026-09-07-audio-fault-model.md` | Every way the audio path can degrade, walked from source (25 modes; 18 currently invisible). The six-key fault catalogue with its glyph/severity/wake attributes, the ruling that retires `OVERRUN`/`UNDERRUN` as a display pair, the 1 Hz counter-delta evaluator with its raise-on-1/clear-on-3 asymmetry, the quiet tripwires, and event tag 15 across the FFI. **The taxonomy half of `2026-09-07-home-fault-strip.md`**; supplies the catalogue h62 left open and corrects its `ENC OVERRUN` name. | Design of record, unbuilt (`pico-link-9eq2.3`) |
| 2026-09-07 | `2026-09-07-home-fault-strip.md` | The home fault strip v2: the 145px row budget the OUT meter left behind, the three-glyph vocabulary (up=filled buffer, down=starved, square=neither) that makes over-run and under-run distinguishable without reading, 20s Live / 120s retire dwell, wake-on-fault with a 20s hold and four anti-strobe limiters, and the `why?` detail page on X. **Amended 2026-09-08 (§6.2/§6.4 overflow ruling: recency selects the 3 displayed keys, first-seen orders them; row slot and 16-char cap now measured, both hold).** **Supersedes `2026-09-01-home-fault-strip.md`**; amends the parent doc's X binding, the idle-policy doc (`IdlePolicy` gains a third, expiring floor) and the volume doc's wake table. | Design of record, unbuilt (`pico-link-9eq2.2`) |
| 2026-09-25 | `2026-09-25-adaptive-floor-ux.md` | Name/place/panel for the LDAC Adaptive floor setting: width budget, the device-page `DOWN TO` row and picker (per-device preference, section 7), and the shipped **global** variant, Settings > `LDAC MIN` under `BUFFER` (section 6, per Ada's global ruling — see the doc's own header note). Home/quality-readout behaviour at the floor is unchanged (no at-floor indicator). | Design of record, unbuilt (`pico-link-d42g.4`) |

## Render / framework

| Date | Doc | What it settles | Status |
|---|---|---|---|
| 2026-09-02 | `2026-09-02-device-page-seam.md` | The C/Rust seam for codec pinning, per-device settings, live signals | Live |
| 2026-09-02 | `2026-09-02-dirty-gate-across-the-ffi-seam.md` | The dirty gate across the FFI seam | Live |
| 2026-09-06 | `2026-09-06-damage-rect-render-and-partial-blit.md` | `PaintKey`, `damage_hint`, `damage_region_key`, partial blit. Cut a repaint from 100-200ms to ~0.5ms. | Live |
| 2026-09-07 | `2026-09-07-composite-damage-and-paint-plan.md` | Why Home still repaints all 240 rows (three serially-blocking defects, not one), the `PaintPlan` region-set contract that replaces `paint_key`/`damage_hint`/`damage_region_key`, per-segment meter damage, and the App-level regression test. | Live |
| 2026-09-07 | `2026-09-07-device-page-and-single-select-picker.md` | The device page and the generic single-select picker are **composition** over the existing `FieldList`; the one missing capability is `ScreenId` + a stack-wide `refresh_stack`, retiring the `title_at(1) == DEVICES_TITLE` hack. | Live |
| 2026-09-08 | `2026-09-08-link-state-vs-discovery-axis.md` | Splits `LinkState`'s two conflated axes: the A2DP link lifecycle stays on `LinkState` (which **loses** `Scanning`), discovery moves to a new `BtModel::discovering` bool fed by additive event tag 17. Invariants L1/L2 make a non-link cause of the connected-model wipe unrepresentable rather than merely unlikely; all four honesty guarantees keep their old rule verbatim. Introduces `LinkGlyph` so the chrome takes a resolved glyph, not a domain enum. **Amends** `ChromeContribution::link`'s reuse-`LinkState` doc ruling. `PL_EVENT_ABI_VERSION` stays 5. | Design of record, unbuilt (`pico-link-88xs`) |

## Audio / Bluetooth / USB

| Date | Doc | What it settles | Status |
|---|---|---|---|
| 2026-08-29 | `2026-08-29-a2dp-source-pipeline.md` | M4 A2DP source pipeline | Live |
| 2026-08-29 | `2026-08-29-usb-audio-alt1.md` | Why macOS refused UAC2 alt 1, and the fix | Live |
| 2026-08-30 | `2026-08-30-a2dp-drain.md` | Decoupling fill from send | Live |
| 2026-08-30 | `2026-08-30-ldac.md` | LDAC design of record | Live |
| 2026-08-30 | `2026-08-30-pcm-pacing.md` | What `pbv` actually measured, and the two defects behind it | Live |
| 2026-09-01 | `2026-09-01-2ap-tolerate-undersupply.md` | Tolerating a host that halves ISO-OUT supply | Live |
| 2026-09-02 | `2026-09-02-media-keys.md` | AVRCP passthrough -> USB HID consumer control | Live |
| 2026-09-02 | `2026-09-02-volume-sync.md` | Host <-> dongle <-> headphones volume: canonical 0..127, the loop-breaking rule, event tag 14 with `source`. Section 6's M1/M2 recommendation is **superseded** (VT4a measured that macOS does act on the UAC2 status interrupt EP); section 10's UX split is answered by the 2026-09-07 volume doc. | Live, partly superseded |
| 2026-09-07 | `2026-09-07-ldac-abr-control-loop.md` | LDAC adaptive bitrate: the 5-rung ladder, tx-queue-depth EMA as the control input, asymmetric dwell, and why a rung change is purely encoder-side. Records Andreas's ruling that a manual quality pick PINS. | Live |
| 2026-09-23 | `2026-09-23-core1-encoder-default.md` | Root-causes core1's LDAC encode saturating its 2ms fill budget: the accounting is correct, the encode itself is 2-2.8x slower on core1, lead cause libldac running from flash (XIP cache eviction against core0's concurrent work). P1 instrumentation + P2 objcopy-into-SRAM fix; does NOT flip `PL_ENCODER_ON_CORE1`'s default (blocked on pico-link-quzf). | Live, implemented on pico-link-nli.9 |
| 2026-09-23 | `2026-09-23-core1-resync-trim.md` | Core1-safe resync trim: DECIDE on core0 / APPLY on the tail owner / COMPLETE on core0, same split as the 7jol.3 ABR controller. Required cancel at stream (re)arm, SKIPTICKS injection for core1, and the quiesce/flash-lockout timeout counters `pl_a2dp_report` was missing. One of several preconditions before `PL_ENCODER_ON_CORE1`'s default flips OFF -> ON. | Live, implemented on pico-link-quzf |
| 2026-09-23 | `2026-09-23-usb-out-fifo-loss-off-build.md` | OFF-build ring starvation is USB OUT packet loss inside TinyUSB, not a clock problem: a priority inversion on `pl_usb_mutex` (thread-mode holders preempted by the 0xFF BTstack/LDAC IRQ) makes the 0xC0 worker skip ticks, overflowing the 4-packet EP-OUT FIFO; `audiod_xfer_isr`'s `tu_fifo_write_n` truncates the overflow silently. Fix: run the audio drain + feedback outside `pl_usb_mutex` under `PL_USB_ISO_XFER_ISR` (the default); count the FIFO shortfall and `usb_lost_bytes`. Not the fix: bigger FIFO, underfill resync. | Live, implemented on pico-link-9ziq |
| 2026-09-23 | `2026-09-23-on-arm-ring-collapse.md` | ON-build `und`/`stop_ring_empty` climb is 5 discrete ring-collapse episodes (boot, pause/resume, a foreign-ACL-triggered tx stall), not continuous drift; OFF settles identically. Fix A: core1's WFE-resume edge no longer books the idle gap as accrued credit. Fix B (both builds): `pl_a2dp_resync_apply` subtracts the trim's dropped frames from `samples_owed`, floored at 0. Fix C: `underrun_events` edge-counted per starvation episode instead of per poll, plus a new `starved_us`; `stop_ring_empty` stays the raw per-poll counter. One of several preconditions before `PL_ENCODER_ON_CORE1`'s default flips OFF -> ON -- the 10-min hardware re-soak is still open. | Live, implemented on pico-link-rzqd |
| 2026-09-25 | `2026-09-25-adaptive-floor.md` | Adaptive floor: global PL:S:2, libldac rail to Q5, 9-rung ladder (pico-link-d42g) | Live |
| 2026-09-25 | `2026-09-25-dsp-effects-stage.md` | DSP effects fixed-rate stage on core1 (`pl_a2dp_fill`, `pl_dsp_rt_*` kernel, two-bank generation-acked program handoff, structural bypass, one-block crossfade), the `PL:P:<slot>` preset store, and the C/Rust FFI split (Rust owns coefficients, C owns the realtime kernel). Child bead breakdown ryw.1-ryw.8. | Design of record; ryw.1 (C DSP engine) implemented |
| 2026-09-25 | `2026-09-25-dsp-effects-ux.md` | DSP effects UX (Uma): effects list, one-screen editor (Left/Right value rows), delete confirm, device page EFFECT row/picker, Home FX line. Implementation notes at the bottom record the save-immediately ruling and two other deviations. | Design of record; implemented on pico-link-ryw.7 |
| 2026-09-25 | `2026-09-25-device-switch-break-before-make.md` | Break-before-make device switching (Ada): firmware-owned switch state machine in bt.c (gap_disconnect the full ACL, wait for the HCI slot, page B), scan-mode gate, additive ConnectStep Disconnecting, MRU stays on failed-switch A. Bead pico-link-sfw6. | Design of record; implemented on pico-link-sfw6 |

## Platform / power / tooling

| Date | Doc | What it settles | Status |
|---|---|---|---|
| 2026-08-29 | `2026-08-29-picotool-reset-composite.md` | BOOTSEL reset on the audio-composite firmware | Live (see also the CDC `--bootsel` path in CLAUDE.md) |
| 2026-08-30 | `2026-08-30-watchdog.md` | Watchdog for the single-core superloop | Live |
| 2026-09-01 | `2026-09-01-idle-policy-across-the-ffi-seam.md` | `pl_ui_display_power` as a pull-based level; **the firmware does not run `core/src/run.rs`** | Live |
| 2026-09-01 | `2026-09-01-remembered-devices.md` | Remembered-device model, store schema, FFI delta | Live |
| 2026-09-24 | `2026-09-24-congestion-cushion.md` | Cushioning audio against congested air: trim hold timer + ABR, measurement round, PL:S:1 setting (pico-link-8pp1) | Live |
| 2026-09-27 | `2026-09-27-visual-identity.md` | New visual identity (Uma): three palette directions (Iris / Orchid / Ink) in RGB565 + web dark/light tokens replacing the Bitwarden-era palette, new METER_SAFE token, contrast + CVD checks; 48-segment meter at 2px+1px (1 dB/segment). Bead pico-link-5ful. | Proposed; awaiting direction pick (Uma recommends Orchid) |
| 2026-12-06 | `2026-12-06-now-playing-ui.md` | Now-playing UI (Uma), round 2: Home track block in the banner gap (fault strip keeps 4 rows), fullscreen idle view overriding the screensaver while playing (own delay + brightness), 160x160 art in PSRAM, Now playing settings sub-page, layout-scaling facts for the 320x240 landscape face. Bead pico-link-1peq. | Proposed |
| 2026-12-06 | `2026-12-06-psram-bringup.md` | PSRAM bring-up (Ada): APS6404L on CS1/GPIO47 on both boards, init in main() before tusb_init, uncached alias 0x15000000 only, static region table (2x153.6 KB art + 53.8 KB band), no SRAM fallback, T0-T5 hardware test plan with pass criteria. Bead pico-link-24wp.2. | Proposed |
| 2026-12-06 | `2026-12-06-custom-board-bluetooth.md` | Custom-board Bluetooth (Ada): BTstack H4 over uart1+DMA to the ESP32 HCI controller, own async_context_threadsafe_background (run-loop model unchanged), EN reset + boot wait, pl_bt_transport_init seam, PL_DIAG_SKIP_BT lifted for pico_link_hw, 921600 caps LDAC at 330 so target 3 Mbaud; 6-bead split. Bead pico-link-6r79. | Proposed |
| 2026-12-06 | `2026-12-06-esp32-hci-controller-recipe.md` | ESP32 HCI controller build recipe (desk research): ESP-IDF v5.4.5, BR/EDR-only sdkconfig + enable-mode patch, pins, flashing at 115200, 3 Mbaud not selectable in Kconfig (range tops at 921600), unverified ACL/flow-control/throughput. Bead pico-link-6r79.5. | Proposed |
| 2026-12-06 | `2026-12-06-device-state-export-import.md` | Device state backup/restore via the web companion (Ada): core-owned versioned binary image in a JSON envelope, iface-6 ops 14-20 + GET_BACKUP 0x09 with offset chunking, PLAN-then-APPLY non-destructive merge (devices by addr, effects by name, ids remapped), no link keys (address-bound; adoption ruled out by Andreas), keyless remembered devices with derived bonded flag so settings re-attach on re-pair; 8-bead split. Bead pico-link-vu67.1. | Proposed |
