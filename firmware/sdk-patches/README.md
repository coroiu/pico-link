# Vendored pico-sdk patches

The SDK lives OUTSIDE this repo (`$PICO_SDK_PATH`, normally
`~/.pico-sdk/sdk/2.1.1`). Anything we change there is untracked, machine-local,
and silently lost on an SDK reinstall or on a second machine. So every SDK
change we depend on is vendored here, applied by a script, and **enforced at
CMake configure time** -- `firmware/CMakeLists.txt` reads the SDK source and
calls `message(FATAL_ERROR ...)` if the patch is missing. A build that silently
diverges from version control is the specific trap this directory exists to
prevent, so the check fails the build; it does not warn.

Apply with:

    tools/apply-sdk-patches.sh          # idempotent, safe to re-run

## 01-tinyusb-rp2040-double-arm.patch

`rp2040_usb.c:108`, `_hw_endpoint_buffer_control_update32()`. Stock TinyUSB
calls `panic("ep %02X was already available")` when an endpoint buffer is
re-armed while `USB_BUF_CTRL_AVAIL` is still set -- the arm/complete race.

Two things make this fatal for us rather than merely noisy:

  * `panic()` is a **pico-sdk** function, not `assert()`. `NDEBUG` does NOT
    elide it, and pico-sdk forces `CMAKE_BUILD_TYPE=Release` when the caller
    sets none -- so it is live in our default build.
  * It fires from an **IRQ path** (`__tusb_irq_path_func`) and ends in
    `__breakpoint()`. With no debugger attached that is a hard lockup: the USB
    device stays enumerated but completely unresponsive, which is
    indistinguishable from any other wedge and costs a physical BOOTSEL press.

USBPods (the known-good reference on this exact silicon) ships precisely this
one-line patch and comments the panic out. Andreas confirmed on 2026-08-30 that
the bare `*** PANIC ***` seen previously on this project is this same panic.

**We do not merely silence it -- we COUNT it.** Commenting the panic out the
way USBPods does would remove the symptom and leave us blind to a race that may
or may not be corrupting the ISO-OUT stream, which is what bead pico-link-okx
is actually about. Instead the panic is replaced by an increment of
`pl_ep_double_arm_count[]` (defined in `firmware/src/usb_pump.c`, reported in
the `usb-pump-race:` line), indexed by endpoint number and direction. That
turns a fatal, unmeasurable event into a per-endpoint rate we can watch.

Beads: pico-link-06m (the panic), rides with pico-link-okx.

## 02-tinyusb-rp2040-inactive-xfer.patch

`rp2040_usb.c:315`, `hw_endpoint_xfer_continue()`. Stock TinyUSB calls
`panic("Can't continue xfer on inactive ep %02X")` when a buffer-status
completion arrives for an endpoint whose `ep->active` is 0 -- a stale
completion for an endpoint torn down mid-transfer, which is exactly what an
abrupt alt0 teardown produces. Same arm/complete disorder as patch 01, a
different fatal exit, same IRQ path, same hard lockup.

This is arguably the MORE likely door the historical teardown wedges went
through, because the double-arm site (01) fires at stream START while this one
fires at stream TEARDOWN.

Recovery is deliberately **not** "count and fall through":

  * falling through runs `_hw_endpoint_xfer_sync(ep)` against torn-down state;
  * returning `true` would hand the stack a bogus `dcd_event_xfer_complete()`
    carrying a stale `xferred_len`.

So it counts into `pl_ep_inactive_xfer_count[]` (a SEPARATE counter from patch
01's, so the two sites are distinguishable in one report line -- see
`usb-pump-inactxfer:`), releases the entry lock, and returns `false`. The
caller then neither completes nor resets the transfer, which is the correct
handling of "there is no transfer here". The `buf_status` bit is already
cleared by `dcd_rp2040.c:157` before the call, so returning cannot cause an
interrupt storm.

Verified in the linked binary: no `bl panic` remains in the function; the
counter increment and `return false` are compiled in at `0x20001078`.

## 03-tinyusb-usbd-sof-isr-sample.patch

`usbd.c:1194`, `dcd_event_handler()`'s `DCD_EVENT_SOF` case. This case runs in
**true ISR context** -- the comment right above it says so -- but the app-level
hook TinyUSB offers there, `tud_sof_cb()`, is NOT actually reached from ISR
context in this build. The case only calls it by re-queuing a `DCD_EVENT_SOF`
event (gated on the `SOF_CONSUMER_USER` bit, set via `tud_sof_cb_enable(true)`
in `usb_pump.c`'s `tud_mount_cb()`), and that queued event is drained later by
`tud_task()` -- on this firmware, from inside `pl_usb_pump_worker_irq`'s 0xC0
IRQ (`usb_pump.c`), up to ~1ms after the real start of frame, at a phase set
by our own 1ms timer rather than by the bus.

Bead pico-link-2ap's ISO-OUT AVAIL-bit discriminator (`usb-sof-2ap:` in the
report) was originally sampled from that worker-dispatched `tud_sof_cb()` --
which is why its `hw_unavail` reading collapsed from ~99.9% in health to
near-zero in collapse: the *sample point* moved relative to packet arrival,
not the endpoint's actual readiness. That made the `miss_avail` vs
`miss_unavail` split a phase artifact, not a host-vs-us discriminator, until
this patch (bead pico-link-wbq) fixed it.

This patch calls `pl_usb_sof_isr_sample()` (`firmware/src/usb_pump.c`)
directly from inside the `DCD_EVENT_SOF` case, before the re-queue -- i.e. at
the exact instant the host is entitled to start a transaction for the new
frame, not at whatever phase the worker's own timer happens to be at.
`usb_pump.c`'s `tud_mount_cb()` (unchanged by this bead) is still what keeps
`SOF_CONSUMER_USER` set and therefore the raw SOF hardware interrupt enabled
at all -- without it `DCD_EVENT_SOF` never fires and this patch's call site
is never reached, regardless of the patch itself being applied.

Beads: pico-link-wbq (E2, fix 1), rides with pico-link-2ap.

## 04. ISO-OUT re-arm in TRUE ISR context (EXPERIMENT, default OFF)

`usbd_pvt.h`, `usbd.c`, `audio_device.h`, `audio_device.c`. Backports the
mechanism of upstream TinyUSB PR #3150 ("audio: manage ISO transfer in ISR",
landed 0.19.0) onto our vendored 0.18.0, WITHOUT the surrounding 0.18->0.19
refactor (see 0.19.0's release notes for the full change list -- this patch
takes only the `xfer_isr` class-driver hook mechanism).

Stock 0.18.0's ISO-OUT re-arm (`usbd_edpt_xfer()` inside `audiod_rx_done_cb()`,
called from `audiod_xfer_cb()`) only ever runs from **task context**: the
completing IRQ (`dcd_rp2040.c`'s `hw_handle_buff_status()`) calls
`dcd_event_xfer_complete()`, which unconditionally queues a
`DCD_EVENT_XFER_COMPLETE` event that `tud_task_ext()` drains later --  on this
firmware, from inside the pico-link-tfj 0xC0 `pl_usb_pump_worker_irq`, up to
~1ms after the real completion, at a phase set by our own free-running 1ms
timer rather than the USB bus. Bead pico-link-2ap's 0.500-packets-per-SOF
halving has that phase drift as its last live candidate mechanism (see the
bead) after ten other eliminations, all of them host-side or descriptor-side.

This patch adds an OPTIONAL `xfer_isr` field to `usbd_class_driver_t`
(`usbd_pvt.h`) and a `DCD_EVENT_XFER_COMPLETE` case in `dcd_event_handler()`
(`usbd.c`) that, when the owning driver provides one, calls it FIRST, from
true ISR context, before the event would otherwise be queued; the hook
returns `true` to mean "fully handled, do not also queue" or `false` to defer
to the existing `xfer_cb()` task-context path unchanged. `audiod_xfer_isr()`
(`audio_device.c`) is wired into the AUDIO driver's table entry
unconditionally (matching upstream) but is itself gated by
`PL_USB_ISO_XFER_ISR` (`firmware/src/tusb_config.h`, default `0`, also a
`cmake -B build -DPL_USB_ISO_XFER_ISR=ON` option) -- with the flag off it
always returns `false` and every completion goes through the unchanged
`audiod_xfer_cb()` path, i.e. this whole patch is a no-op. Only claims our
ISO-OUT endpoint (`audio->ep_out`); every other endpoint, and
`CFG_TUD_AUDIO_ENABLE_DECODING` (which this project leaves at its default 0,
so is untested), defer to `xfer_cb()` regardless of the flag.

**Patch 05 is a hard dependency of this patch, not optional** -- see below.

Beads: pico-link-2ap.6 (EXPERIMENT). See bead for the A/B soak result once run.

## 05. Reset transfer state BEFORE notifying the stack (upstream PR #3203)

`dcd_rp2040.c`'s `hw_handle_buff_status()`. Backports upstream TinyUSB PR
#3203 ("fix rp2 iso transfer with new audio driver"), which HiFiPhile's own
PR #3150 needed a companion fix for on RP2040 specifically.

Stock 0.18.0 (and, unpatched, 0.19.0+) calls `dcd_event_xfer_complete()`
BEFORE `hw_endpoint_reset_transfer(ep)`. That ordering is harmless when the
notification only ever gets queued (the stock path, and this patch set with
`PL_USB_ISO_XFER_ISR` off) -- but patch 04 lets `dcd_event_xfer_complete()`
call SYNCHRONOUSLY into a class driver's `xfer_isr()` from inside this same
ISR, and that hook may re-arm the SAME endpoint via `usbd_edpt_xfer()` before
`dcd_event_xfer_complete()` even returns. Re-arming before
`hw_endpoint_reset_transfer()` has cleared `ep->active` and the endpoint's
transfer bookkeeping is exactly the arm/complete disorder patches 01 and 02
exist to survive -- except here it would be self-inflicted by this patch set,
not a host/device race, so the correct fix is to remove the cause (reorder)
rather than add a third counter for a symptom we created ourselves.

Applied UNCONDITIONALLY, not gated by `PL_USB_ISO_XFER_ISR`: it is a pure
reordering that does not change what gets sent to the stack (same event, same
`xferred_len`, captured into a local before `hw_endpoint_reset_transfer()`
clears it) when the flag is off, only when it runs relative to hw state that
nothing else reads in between.

**Not backported: upstream's separate "abort transfer if active in
`iso_activate()`" RP2040 fix** (`hw_endpoint_abort_xfer()`, merged 2026-03-05,
before #3150). Read during this bead's investigation and confirmed unrelated
to `xfer_isr` correctness -- it changes `dcd_edpt_iso_activate()` (SET_INTERFACE
handling on alt-setting change), a code path patch 04/05 do not touch, so our
existing (unpatched) behaviour there is no worse than before this bead. Left
out to keep the backport minimal per this bead's scope; revisit only if
alt-setting-switch robustness becomes its own investigation.

Beads: pico-link-2ap.6 (EXPERIMENT).

## 06. Count bytes `tu_fifo_write_n` silently drops in `audiod_xfer_isr`

`audio_device.c`, `audiod_xfer_isr()` (added by patch 04d). `tu_fifo_write_n()`
returns the number of bytes it **actually wrote** -- clamped to the FIFO's
remaining room on a non-overwritable FIFO, `tusb_fifo.c:469-488` -- not a
bool. `audiod_xfer_isr`'s original `if (!tu_fifo_write_n(...)) return false;`
only reacts to a return of exactly 0 (the FIFO already completely full): a
**partial** write, where the FIFO has room for some but not all of
`xferred_bytes`, makes that condition false and the packet's tail is dropped
with nothing counting it.

This is bead pico-link-9ziq's root cause for the OFF-build ring starvation
(design doc `.planning/design/2026-09-23-usb-out-fifo-loss-off-build.md`):
about 1.5 packets/s lost this way, silently, between the rx callback and
`tud_audio_read`.

The patch captures the return value into `written` and, whenever
`written < xferred_bytes`, adds the shortfall to
`pl_usb_fifo_shortfall_bytes` (defined in `firmware/src/usb_pump.c`, printed
in the `usb-pump-loss:` report line) -- covering both the partial case and
the already-handled full-FIFO (`written == 0`) case in one counter. The
existing `return false` on `written == 0` is preserved exactly: **behaviour
is unchanged, this is measurement only.**

Beads: pico-link-9ziq (F2), rides with pico-link-0gtk.

## 07. ISO-IN (mic) re-arm in TRUE ISR context

`audio_device.c`, `audiod_xfer_isr()`. Patch 04 moved only the **ISO-OUT**
re-arm into ISR context. The mic's **ISO IN** endpoint (`EP 0x86`, bead
pico-link-1q4u.5) was still re-armed from `audiod_tx_done_cb()` via
`audiod_xfer_cb()`, i.e. from `tud_task()` -- on this firmware from inside
`pl_usb_pump_worker_irq`'s 1 ms timer-pended 0xC0 IRQ, at a phase against the
USB bus set by our own timer. Patch 04's doc above describes the identical
mechanism for OUT.

**This one is a behaviour fix with a measured cause, not an experiment.** The
measurement (bead pico-link-1q4u.11, custom board, n=20+20+10 fresh 6 s
captures):

  * Device side, sampled in true SOF ISR context: runs of consecutive SOFs
    with `EP 0x86`'s `USB_BUF_CTRL_AVAIL` **clear** -- the endpoint unarmed at
    the instant the host is entitled to send an IN token.
  * Host side, from `IOUSBHostFamily` at default log level (no sudo):
    `AppleUSBIORequest::complete: ... endpoint 0x86: status 0xe00002ed`
    (`kIOReturnNotResponding`, a bus transaction error), then
    `AppleUSBXHCIPipe::abortGated` and an engine reset.
  * Per-trial those two counts matched **exactly in 17/20 trials and off by
    one in 3/20**. Zero unarmed SOFs in every one of 23 clean trials. Every
    trial with a transaction error was audibly damaged; every trial without
    one was a perfect 96000 samples with zero discontinuities.
  * Read from the shipping `AppleUSBAudio` binary (720.24): `processRead`
    resets the engine for any completion status outside {success, underrun
    `0xe00002e7`, overrun `0xe00002e8`, aborted `0xe00002eb`} -- so
    `NotResponding` resets and there is no device-side way to make the host
    tolerate it. The endpoint must simply be armed.

The patch adds an `ep_in` branch to `audiod_xfer_isr()` that replicates
**only** the branch of `audiod_tx_done_cb()` this project's config actually
compiles: `!CFG_TUD_AUDIO_ENABLE_ENCODING`,
`!CFG_TUD_AUDIO_EP_IN_FLOW_CONTROL`, `USE_LINEAR_BUFFER_TX == 1` (always 1 on
RP2040/RP2350 -- `audio_device.c:100`). Any other configuration is `#if`'d out
and defers to the unchanged task-context path. Gated by `PL_USB_MIC_XFER_ISR`
(`firmware/src/tusb_config.h`, default 1; `-DPL_USB_MIC_XFER_ISR=OFF` for the
A/B control), **separately** from `PL_USB_ISO_XFER_ISR` so the IN half can be
reverted without also reverting the proven, unrelated OUT fix.

Two deliberate differences from the OUT branch:

  * **On `usbd_edpt_xfer()` failure it returns `false`, not `true`.** Returning
    `true` would leave the endpoint permanently unarmed -- a dead stream.
    Returning `false` hands the completion to the unchanged `audiod_xfer_cb()`
    path, which calls the pre-load callback a second time and so costs exactly
    one frame of app data. One 16-sample glitch beats a dead stream. Counted
    in `pl_usb_mic_arm_fail` (`usb_pump`-style extern, defined in
    `firmware/src/usb_mic.c`, printed as `af=` in `MIC STATUS`).
  * **It counts its own loads** into `pl_usb_mic_isr_loads` (`il=` in
    `MIC STATUS`), so "the re-arm actually moved into the ISR" is a reading
    and not an assumption. `il` reading 0 while `frames` climbs means this
    patch is absent or the flag is off -- exactly the silent-revert case the
    CMake `FATAL_ERROR` guard also covers.

Firmware-side consequence, handled in `firmware/src/usb_mic.c`: the mic ring's
**consumer** now runs in `USBCTRL_IRQ`, which preempts `tud_task()`. So
`pl_usb_mic_set_alt()` (task context) must not write the ring's tail -- it
sets `s_flush_req` and the ISR consumer performs the flush before its next
pull. The ring stays strictly single-producer/single-consumer. Producer side
is unchanged and safe: `pl_usb_mic_write`/`pl_usb_mic_tick` run at 0xC0 or in
thread context and cannot preempt the 0x80 USB ISR, while the ISR consumer
only ever reads up to the producer's last released `head`.

Beads: pico-link-1q4u.11. Design note:
`.planning/design/2026-12-07-mic-iso-in-isr-arm.md`.

## 08. EP0 OUT data stage as ONE multi-packet DCD transfer (opt-in, default OFF)

`usbd_control.c`. Stock TinyUSB arms the EP0 OUT data stage one 64 B packet at
a time into `_ctrl_epbuf` and re-arms from `tud_task()` after each packet
(`data_stage_xact` / `usbd_control_xfer_cb`), so EP0 is unarmed (the host gets
NAKs) for a worker round trip per packet. Measured on the custom board
(bead pico-link-yw8j.2, art over iface 7): ~33 worker runs per ~2 KB chunk,
~4.0 ms SETUP->ACK per chunk, ~380 KB/s.

The RP2040/RP2350 DCD already continues a multi-packet transfer **inside the
USB ISR** (`hw_endpoint_xfer_continue` copies each 64 B and arms the next) and
completes **once** with the total length. The patch adds
`tud_control_xfer_out_direct(rhport, request, buffer, len)`, which arms the
whole data stage (`wLength` bytes) as one `usbd_edpt_xfer` straight into the
caller's buffer. In `usbd_control_xfer_cb` a direct completion skips the
`_ctrl_epbuf` memcpy and is treated as the end of the data stage
unconditionally.

Design deviation worth knowing: the completion test is NOT
"total==wLength or xferred%64 != 0". A host that ends early on a multiple of
64 (e.g. 1024 of 2040 bytes then a ZLP) completes with xferred=1024, which
that rule would treat as "more data" and re-arm, never reaching the status
stage. The DCD completes only at remaining==0 or on a short packet/ZLP, so a
direct completion is always the end of the data stage.

Opt-in per transfer; everything else on EP0 (enumeration, audio SET_CUR, CDC,
iface 6 web page, BOOTSEL on iface 4, restore chunks) takes the stock path.
Falls back to stock unless OUT, `wLength > 0` and `len >= wLength`.

Gated by `PL_USB_EP0_OUT_DIRECT` (`firmware/src/tusb_config.h`; CMake option of
the same name, **default OFF**). OFF compiles `usbd_control.c` to the stock
code token for token: the release image is byte-identical to a build without
this patch. CMake checks the patch is applied only when the knob is ON.
Counters (ON only): `pl_ep0_direct_counts(arms, done, fallbacks)`.

Aborts: a SETUP mid data stage runs `reset_ep0()` in the DCD (aborts the EP0
OUT buffer, `active=false`), the next request overwrites `_ctrl_xfer`
(`direct` is cleared by every stock setup path); a bus reset runs
`usbd_control_reset()` (`tu_varclr`) which clears it too. The partly written
buffer is never reported complete. A stale EP0-OUT buffer-status bit after the
abort is absorbed by patch 02 (`pl_ep_inactive_xfer_count`), which must read 0
in the hardware proof.

Beads: pico-link-yw8j.3 (design: pico-link-yw8j, Ada).

## 09-tinyusb-rp2040-ep0-no-endpoint-control.patch

`rp2040_usb.c`, `_hw_endpoint_xfer_sync()`. **Endpoint 0 has no endpoint
control register.** `dcd_rp2040.c`'s `hw_endpoint_init()` leaves
`ep->endpoint_control == NULL` for endpoint 0 (the EP0 buffer offsets are
fixed in dpram), so the stock double-buffer test

```c
if ((*ep->endpoint_control) & EP_CTRL_DOUBLE_BUFFERED_BITS) {
```

dereferences NULL. On RP2350 that reads the bootrom at `0x00000000`, measured
on the custom board to be `0xF0000000` -- bit 30 (`EP_CTRL_DOUBLE_BUFFERED`)
reads back SET. The double-buffer branch is therefore ALWAYS taken for EP0:
`sync_ep_buffer(ep, 1)` reads the unused high half of the EP0 buffer control
register, sees 0 bytes, treats that as a short packet and sets
`ep->remaining_len = 0`.

For stock EP0 traffic this is invisible -- `usbd_control.c` arms one packet per
data-stage transaction, so `remaining_len` is already 0 and the bogus buffer-1
sync copies 0 bytes. But it ends a MULTI-PACKET EP0 OUT transfer (patch 08)
after its FIRST 64 B packet. The stack then arms the status-stage ZLP while the
host is still sending data packets, and the control transfer deadlocks until
the host times out. Measured on hardware (bead pico-link-yw8j.5) as
`ch setup=2 arm_ok=2 data=2 ack=0`, with EP0 OUT left `FULL|len=64` and EP0 IN
left armed with a ZLP. This is why patch 08 passed a read-only code review and
still failed on silicon: the bug is one level below it, in the DCD.

The patch adds a `ep->endpoint_control != NULL` guard. Gated by
`PL_USB_EP0_OUT_DIRECT` (same knob as patch 08) so OFF builds stay
byte-identical; CMake checks it is applied when the knob is ON.

Not patched, deliberately: `hw_endpoint_start_next_buffer()` reads AND writes
`*ep->endpoint_control` for EP0 too. The read value is discarded on the
single-buffered path and the write to address 0 is swallowed by the ROM, so
that NULL access is harmless today and has been exercised by every control
transfer this firmware has ever done. Left alone rather than changing a proven
path.

Beads: pico-link-yw8j.5 (fixes pico-link-yw8j.3 on hardware).

## Deliberately NOT patched: dcd_rp2040.c:333 `panic("Unhandled IRQ")`

Assessed 2026-08-30 and left FATAL on purpose. `if (status ^ handled) panic(...)`
fires when a USB interrupt bit is asserted that the handler has no code for --
and therefore **does not clear**. Counting and returning would leave the
interrupt asserted, so the ISR would immediately re-enter: an unbounded
interrupt storm that starves the main loop and wedges the board anyway, but
silently and with no diagnosis. A loud death is strictly more diagnosable than
a silent livelock.

This is the structural difference from patches 01 and 02: in both of those the
interrupt source is already acknowledged (01 proceeds to write the buffer
control as normal; 02's `buf_status` bit is cleared by the caller), so
continuing is genuinely recoverable. Here it is not.

If this ever fires, the right change is a BREADCRUMB -- record `status ^ handled`
to the watchdog scratch registers before dying -- not a counter. Do not silence
it.

## 10-btstack-hfp-ag-run-reentrancy.patch

`lib/btstack/src/classic/hfp_ag.c`, `hfp_ag_run_for_context()`. Measured on the
Pimoroni board with a Sony WH-1000XM4 (bead pico-link-f8f8): the AG answered ONE
`AT+BAC=1,2` with FIVE `OK`s. The function sends the response (`hfp_ag_send_ok`
-> `rfcomm_send`) and only afterwards clears `hfp_connection->command` and
advances `->state`; the send re-enters `hfp_ag_run_for_context()` synchronously
(a tap on BTstack's own HFP log showed `state` still W4_NOTIFY_ON_CODECS and
`command` still BAC on all five sends), and each nested call sends another OK.

The XM4 treats every OK as the reply to its next queued command, so it raced
ahead through `CIND=?`, `CIND?`, `CMER`, `NREC`, `CLIP`, `XAPL`, `VGS` while the
AG, whose single `command` slot was overwritten by each, never sent the
indicator lists. The AG stuck in W4_RETRIEVE_INDICATORS, the SLC never came up,
`pl_hfp_audio_available()` stayed false and the device showed no voice/mic
support. (The XM3 tolerates the extra OKs.)

The patch skips a nested call for the same connection. The outer call has just
sent, so it clears `command` and re-requests RFCOMM can-send-now itself and the
next step runs from the event loop. Enforced by CMake (marker
`pl_hfp_ag_run_active`).

Bead: pico-link-f8f8.

## 12-btstack-hci-connection-collision.patch

`lib/btstack/src/hci.c`. Backport of upstream BTstack be7469f189 (2025-01-22),
f1a2ef6a50 (2025-10-24) and 76a5b563c3 (2025-10-27), which postdate the SDK's
snapshot.

When we page a headset while it pages us, both use one `hci_connection_t`. The
controller fails our page with 0x0b, stock code frees the struct, and the
incoming link then completes OK into nothing. The controller keeps that link, so
every later connect fails with 0x0b until the radio is reset (stock Pico 2 W,
bead pico-link-g40i.5). The patch ignores Page Timeout and Connection Exists
while the struct is accepting an incoming request, and marks an accepted link as
slave.

`pl_hci_collision_ignored` counts the event; `pl_hci_collision_patch_enabled`
is cleared only by a `PL_DEBUG_COLLPATCH_OFF` build. Both are weak in `hci.c` and
defined in `firmware/src/bt.c`. Enforced by CMake.

Drop this patch when the SDK carries BTstack 1.8 or later.

Bead: pico-link-g40i.5.
## 11-tinyusb-audio-uac1-header.patch

`lib/tinyusb/src/class/audio/audio_device.c`. Stock 0.18.0 cannot drive a UAC1
function: `audiod_open()` rejects an AC interface whose `bInterfaceProtocol` is
not `0x20`, and three lookups (AS interface, entity, endpoint) read the
class-specific AC header's `wTotalLength` through the UAC2 struct (offset 6;
UAC1 has it at offset 5, having no `bCategory`). The patch accepts protocol
`0x00` and picks the offset from `bcdADC`. A UAC2 descriptor is read exactly as
before, so it is applied unconditionally. Only the UAC1 descriptor set (chosen at runtime, usb_class.h) uses the
UAC1 path. Upstream UAC1 support is TinyUSB 0.20.0; upgrading replaces this
patch. Enforced by CMake (marker `pl_ac_total_len`).

Bead: pico-link-tn0q.
