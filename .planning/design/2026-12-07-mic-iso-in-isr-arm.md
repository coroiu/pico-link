# Arming the mic's ISO IN endpoint from true USB ISR context

**Bead:** pico-link-1q4u.11 (bug: USB mic capture intermittently broken).
**SDK patch:** `firmware/sdk-patches/README.md` section 07.
**Flag:** `PL_USB_MIC_XFER_ISR` (`firmware/src/tusb_config.h`, default 1;
`cmake -B build -DPL_USB_MIC_XFER_ISR=OFF` is the A/B control).

## Context

Per open, a recording from the USB mic was either clean or had hundreds of
breaks. The device's own ring counters (`under`/`trim`/`drop`) read 0 in both
states, so three rounds of investigation had no instrument that separated the
two cases.

The cause was established by measurement before this change was designed:

* **Host side.** `IOUSBHostFamily` logs it itself, at default level, no sudo:
  `AppleUSBIORequest::complete: device 1 (Pico Link Audio Dongle) endpoint
  0x86: status 0xe00002ed` -- `kIOReturnNotResponding`, a bus transaction
  error -- followed by `AppleUSBXHCIPipe::abortGated` and an input engine
  reset. Read from the shipping `AppleUSBAudio` binary (720.24):
  `processRead` resets the engine for any completion status outside
  {`kIOReturnSuccess`, underrun `0xe00002e7`, overrun `0xe00002e8`, aborted
  `0xe00002eb`}. `NotResponding` is not in that set, so no device-side
  pacing or descriptor change can make the host tolerate it.
* **Device side.** Sampling `EP 0x86`'s raw `USB_BUF_CTRL_AVAIL` bit from
  true SOF ISR context (`pl_usb_sof_isr_sample`, patch 03): per-trial
  transaction errors equalled per-trial runs of SOFs with the endpoint
  UNARMED, exactly in 17/20 trials and off by one in 3/20. Zero unarmed SOFs
  in every one of 23 clean trials. Every trial with a transaction error was
  damaged (77940-92997 of 96000 samples); every trial without one was a
  perfect 96000 with zero discontinuities.
* **Not a start-up race.** Never in the first 5 ms of an alt-1 open (n=0 of
  66); 4 of 66 at 5-50 ms; 62 of 66 after 50 ms.
* **Ruled out by measurement:** the audio data path (one run with the test
  tone off, ring permanently empty, constant 16-sample packets -- transaction
  errors unchanged), the packet-size servo, ring under/trim/drop, zero-fill
  form, the host skipping polls, double-arm and inactive-xfer counts, engine
  grouping, and the macOS input safety offset (irrelevant: the status is a
  bus transaction error, not lateness).

## Why the endpoint was unarmed

Stock TinyUSB 0.18 re-arms an ISO IN endpoint in `audiod_tx_done_cb()`,
reached from `audiod_xfer_cb()` -- i.e. only from `tud_task()`. On this
firmware `tud_task()` runs inside `pl_usb_pump_worker_irq`, a 0xC0 user IRQ
pended by our own free-running 1 ms timer. The phase of that timer against
the USB bus is arbitrary and drifts, so the re-arm periodically lands *after*
the host's next IN token. This is structurally the same defect bead
pico-link-2ap had on the ISO **OUT** side, which patches 04+05 fixed by
moving the OUT re-arm into true ISR context; patch 04 simply never covered
IN.

Bead pico-link-1q4u.5 had already noticed the hazard and mitigated it with
`tud_event_hook_cb` pending the 0xC0 worker as soon as a completion was
queued. That mitigation is defeated whenever
`mutex_try_enter(&pl_usb_mutex)` in the worker's fast path fails: the run is
dropped with no retry. Measured: that explains 23 of 66 unarmed events, not
all of them -- which is why the fast-skip counter alone never separated clean
from broken recordings. The remaining 43 were simply the 1 ms timer's own
phase.

## Decision

Extend the existing `xfer_isr` class-driver hook (patches 04a-04d, the
backport of upstream TinyUSB PR #3150) to the IN direction, so the mic's
endpoint is re-armed inside `USBCTRL_IRQ`, microseconds after the completion,
instead of up to ~2 ms later from a timer-pended worker.

Scope kept deliberately narrow:

* The IN branch replicates **only** the branch of `audiod_tx_done_cb()` this
  project compiles (`!CFG_TUD_AUDIO_ENABLE_ENCODING`,
  `!CFG_TUD_AUDIO_EP_IN_FLOW_CONTROL`, `USE_LINEAR_BUFFER_TX == 1`). Every
  other configuration is `#if`'d out and defers to the unchanged
  task-context path.
* Gated separately from `PL_USB_ISO_XFER_ISR`, so the IN half can be turned
  off for a control build without reverting the proven OUT fix.
* No change to patch 05 (`hw_endpoint_reset_transfer` before notify), which
  is already the hard dependency that makes a same-ISR re-arm safe for *any*
  endpoint, IN included.

### Error handling differs from the OUT branch, on purpose

On `usbd_edpt_xfer()` failure the IN branch returns `false`, not `true`.
`true` would mean "handled", leaving the endpoint permanently unarmed -- a
dead stream until the host resets the engine. `false` hands the completion to
the unchanged `audiod_xfer_cb()` path, which calls the pre-load callback
again and therefore costs exactly one frame of application data. One
16-sample glitch beats a dead stream. The event is counted in
`pl_usb_mic_arm_fail` (`af=` in `MIC STATUS`) so a nonzero rate is visible
rather than inferred.

### Concurrency

The mic sample ring (`firmware/src/usb_mic_ring.c`) is a lock-free SPSC ring.
This change moves its **consumer** from the 0xC0 worker into the 0x80
`USBCTRL_IRQ`.

* **Producer vs consumer.** `pl_usb_mic_write` (voice path) and
  `pl_usb_mic_tick` (test tone) run in thread context or at 0xC0, neither of
  which can preempt 0x80, and the consumer only ever reads up to the
  producer's last released `head`. A producer preempted mid-write is
  therefore still safe -- unchanged reasoning, the direction of possible
  preemption just reversed.
* **Alt-setting changes.** `pl_usb_mic_set_alt()` runs in `tud_task()`
  context and used to flush the ring directly -- which would now write the
  ring's tail from a context the ISR consumer can preempt. It sets
  `s_flush_req` instead, and the consumer performs the flush before its next
  pull. The ring keeps exactly one tail writer.
* **TinyUSB's own ordering at an alt-1 open.** `audiod_set_interface()` loads
  the first frame (`audiod_tx_done_cb`, which is also the arming call) and
  only *then* calls `tud_audio_set_itf_cb` -> `pl_usb_mic_set_alt`. So the
  first frame of an open may still carry pre-open samples; the flush takes
  effect from the second frame. This ordering predates this change and is
  unaffected by it.
* **`ep_in_ff`** (TinyUSB's own IN FIFO) is now written and read entirely
  within the one ISR invocation, and nothing else in this firmware touches
  it. `CFG_FIFO_MUTEX` is 0 (`CFG_TUSB_OS == OPT_OS_NONE`), so no OS mutex is
  taken from ISR context.
* **Teardown.** `audiod_set_interface()` clears `audio->ep_in` to 0 on alt 0,
  so a stale completion arriving after teardown matches no function in the
  IN branch and falls through to the unchanged path.

## Instrument

`MIC STATUS` slot 5 (`micd ...`) gained two fields:

* `il=` -- frames loaded on the ISR path this open. Should equal `frames`.
  **`il` reading 0 while `frames` climbs means the patch is absent or the
  flag is off** -- the silent-revert case the CMake `FATAL_ERROR` guard also
  covers.
* `af=` -- cumulative `usbd_edpt_xfer` failures on the ISR path.

The pre-existing fields are what prove the fix rather than assert it:
`mu` (SOFs with the endpoint unarmed and no arrival), `ur`/`ux` (unarmed run
count and longest run), and `gx`/`l1`/`l2` (the load-to-load gap, whose
maximum drops from ~1.4-2.2 ms to ~1.04 ms once the arming is ISR-driven).

**Reading `ur` after the fix:** isolated runs of length 1 (`ux=1`) with
`ug` ~ 1000 us are the SOF sample landing inside the few microseconds between
the host taking the packet and the ISR re-arming within the same frame. They
do not cost a token and do not produce a transaction error -- confirmed by
`txerr=0` in trials that had them. The host-side transaction-error count from
`IOUSBHostFamily`, not `ur`, is the acceptance criterion.

## Consequences

* `tud_event_hook_cb`'s mic fast-pend self-disables: with the hook handling
  the completion, `dcd_event_handler` never queues the event, so
  `queue_event` -- and therefore the hook -- is not reached for EP 0x86. The
  code is left in place for the `PL_USB_MIC_XFER_ISR=OFF` control build.
* The mic's frame load (ring pull, gain, FIFO write) now runs at 0x80 for
  ~1000 frames/s. It is integer-only and allocation-free; no floating point
  and no logging on that path.
* This is the second endpoint to leave `tud_task()`. If a third follows, the
  right move is to rebase onto TinyUSB 0.19+, where `xfer_isr` is upstream,
  rather than grow the vendored patch set further.
