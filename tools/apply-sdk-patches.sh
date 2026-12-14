#!/bin/bash
# Idempotent applier for the vendored pico-sdk patches (bead pico-link-06m).
#
# Uses exact-string replacement rather than patch(1) on purpose: it is
# idempotent, it can distinguish "already applied" from "unknown SDK version"
# (patch(1) reports both as a failed hunk), and it needs no fuzz. The .patch
# files in firmware/sdk-patches/ remain the human-readable source of truth.
set -euo pipefail
SDK="${PICO_SDK_PATH:-$HOME/.pico-sdk/sdk/2.1.1}"
python3 - "$SDK" <<'PY'
import sys, pathlib
sdk = pathlib.Path(sys.argv[1])
f = sdk / "lib/tinyusb/src/portable/raspberrypi/rp2040/rp2040_usb.c"
if not f.exists():
    sys.exit(f"FAIL: not found: {f}\nIs PICO_SDK_PATH correct? (got {sdk})")
src = f.read_text()

STOCK = '        panic("ep %02X was already available", ep->ep_addr);'
MARK  = "pl_ep_double_arm_count"
PATCHED = """        // pico-link (bead pico-link-06m): was
        //   panic("ep %02X was already available", ep->ep_addr);
        // panic() is a pico-sdk function -- NDEBUG does NOT elide it -- called
        // from an IRQ path and ending in __breakpoint(), i.e. a hard lockup
        // needing a physical BOOTSEL press. USBPods comments this out; we
        // COUNT it instead so the arm/complete race stays measurable.
        // Defined in firmware/src/usb_pump.c. See firmware/sdk-patches/README.md.
        { extern volatile unsigned int pl_ep_double_arm_count[32];
          pl_ep_double_arm_count[((ep->ep_addr & 0x0fu) << 1) | ((ep->ep_addr & 0x80u) ? 1u : 0u)]++; }"""

if MARK in src:
    print("ok: 01-tinyusb-rp2040-double-arm already applied")
elif STOCK in src:
    src = src.replace(STOCK, PATCHED, 1)
    f.write_text(src)
    print(f"APPLIED: 01-tinyusb-rp2040-double-arm -> {f}")
else:
    sys.exit("FAIL: rp2040_usb.c matches neither the stock nor the patched form.\n"
             "Unknown SDK version -- inspect it by hand before proceeding.")

# --- 02: stale completion on an inactive endpoint ------------------------
# hw_endpoint_xfer_continue() panics if a buffer-status completion arrives for
# an endpoint with ep->active == 0 -- exactly what an abrupt alt0 teardown
# produces. Same arm/complete disorder as 01, different fatal exit.
#
# Recovery is NOT "count and fall through": _hw_endpoint_xfer_sync() would run
# against torn-down state, and returning true would hand the stack a bogus
# dcd_event_xfer_complete() with a stale xferred_len. The correct action is to
# treat it as a stale completion -- release the lock taken on entry (the panic
# never had to, we do) and return false, so hw_handle_buff_status() neither
# completes nor resets the transfer. The buf_status bit is already cleared by
# the caller before this call (dcd_rp2040.c:157), so returning changes nothing
# about interrupt acknowledgement and cannot cause a storm.
STOCK2 = '  // Part way through a transfer\n  if (!ep->active) {\n    panic("Can\'t continue xfer on inactive ep %02X", ep->ep_addr);\n  }'
MARK2 = "pl_ep_inactive_xfer_count"
PATCHED2 = """  // Part way through a transfer
  if (!ep->active) {
    // pico-link (bead pico-link-06m): was
    //   panic("Can't continue xfer on inactive ep %02X", ep->ep_addr);
    // A stale completion for an endpoint torn down mid-transfer (abrupt alt0).
    // Counting and RETURNING is the correct recovery -- falling through would
    // sync against torn-down state, and returning true would deliver a bogus
    // xfer_complete with a stale xferred_len. Must release the lock taken on
    // entry above, which the panic never needed to. See sdk-patches/README.md.
    { extern volatile unsigned int pl_ep_inactive_xfer_count[32];
      pl_ep_inactive_xfer_count[((ep->ep_addr & 0x0fu) << 1) | ((ep->ep_addr & 0x80u) ? 1u : 0u)]++; }
    hw_endpoint_lock_update(ep, -1);
    return false;
  }"""

src = f.read_text()
if MARK2 in src:
    print("ok: 02-tinyusb-rp2040-inactive-xfer already applied")
elif STOCK2 in src:
    f.write_text(src.replace(STOCK2, PATCHED2, 1))
    print(f"APPLIED: 02-tinyusb-rp2040-inactive-xfer -> {f}")
else:
    sys.exit("FAIL: hw_endpoint_xfer_continue matches neither stock nor patched form.")

# --- 03: sample the ISO-OUT AVAIL bit in TRUE ISR context (bead pico-link-wbq) ---
# usbd.c's DCD_EVENT_SOF case in dcd_event_handler() runs in real ISR context,
# but only calls the app's tud_sof_cb() by RE-QUEUING an event that is later
# drained by tud_task() -- on this firmware, from inside the 0xC0
# pl_usb_pump_worker_irq. Sampling from there measures AVAIL up to ~1ms after
# the real start of frame, at a phase set by our own 1ms timer, not the bus.
# This patch calls pl_usb_sof_isr_sample() (firmware/src/usb_pump.c) directly
# from inside the ISR case, before any re-queuing happens.
f3 = sdk / "lib/tinyusb/src/device/usbd.c"
if not f3.exists():
    sys.exit(f"FAIL: not found: {f3}\nIs PICO_SDK_PATH correct? (got {sdk})")
src3 = f3.read_text()

STOCK3 = """    case DCD_EVENT_SOF:
      // SOF driver handler in ISR context
      for (uint8_t i = 0; i < TOTAL_DRIVER_COUNT; i++) {"""
MARK3 = "pl_usb_sof_isr_sample"
PATCHED3 = """    case DCD_EVENT_SOF:
      // SOF driver handler in ISR context
      // pico-link (bead pico-link-wbq): sample the raw ISO-OUT AVAIL bit
      // HERE, in true ISR context, before this event is (maybe) re-queued
      // for tud_task() below. Defined in firmware/src/usb_pump.c. See
      // firmware/sdk-patches/README.md.
      { extern void pl_usb_sof_isr_sample(uint32_t frame_count);
        pl_usb_sof_isr_sample(event->sof.frame_count); }
      for (uint8_t i = 0; i < TOTAL_DRIVER_COUNT; i++) {"""

if MARK3 in src3:
    print("ok: 03-tinyusb-usbd-sof-isr-sample already applied")
elif STOCK3 in src3:
    f3.write_text(src3.replace(STOCK3, PATCHED3, 1))
    print(f"APPLIED: 03-tinyusb-usbd-sof-isr-sample -> {f3}")
else:
    sys.exit("FAIL: usbd.c's DCD_EVENT_SOF case matches neither stock nor patched form.\n"
             "Unknown SDK version -- inspect it by hand before proceeding.")

# --- 04: ISO-OUT re-arm in TRUE ISR context (bead pico-link-2ap.6, EXPERIMENT) ---
# Backports the mechanism of upstream TinyUSB PR #3150 ("Move ISO transfers
# into xfer_isr", 0.19.0) without the surrounding 0.18->0.19 refactor: a new
# optional xfer_isr class-driver hook, called directly from dcd_event_handler
# (true USB ISR context) instead of only via tud_task()'s queued
# DCD_EVENT_XFER_COMPLETE. Gated end-to-end by PL_USB_ISO_XFER_ISR (default
# 0, see firmware/src/tusb_config.h) -- with the flag off this patch is a
# no-op: audiod_xfer_isr() always exists (wired into usbd's driver table and
# called from dcd_event_handler unconditionally, like upstream) but always
# returns false when the flag is off, deferring every completion to the
# existing audiod_xfer_cb() task-context path unchanged.
#
# 04a: usbd_pvt.h -- add the xfer_isr field to usbd_class_driver_t.
f4a = sdk / "lib/tinyusb/src/device/usbd_pvt.h"
if not f4a.exists():
    sys.exit(f"FAIL: not found: {f4a}\nIs PICO_SDK_PATH correct? (got {sdk})")
src4a = f4a.read_text()
STOCK4A = """  bool     (* xfer_cb          ) (uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes);
  void     (* sof              ) (uint8_t rhport, uint32_t frame_count); // optional
} usbd_class_driver_t;"""
MARK4A = "xfer_isr"
PATCHED4A = """  bool     (* xfer_cb          ) (uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes);
  // pico-link (bead pico-link-2ap.6): OPTIONAL. Called from true USB ISR
  // context (dcd_event_handler) before the completion would otherwise be
  // queued for xfer_cb() -- return true to mean "fully handled, do not also
  // queue", false to defer to the normal xfer_cb() task-context path. NULL
  // (the default -- omitted fields are zero-initialized) means every
  // completion on that driver's endpoints goes through xfer_cb() as before.
  // See firmware/sdk-patches/README.md.
  bool     (* xfer_isr         ) (uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes); // optional
  void     (* sof              ) (uint8_t rhport, uint32_t frame_count); // optional
} usbd_class_driver_t;"""

if MARK4A in src4a:
    print("ok: 04a-tinyusb-usbd-pvt-xfer-isr already applied")
elif STOCK4A in src4a:
    f4a.write_text(src4a.replace(STOCK4A, PATCHED4A, 1))
    print(f"APPLIED: 04a-tinyusb-usbd-pvt-xfer-isr -> {f4a}")
else:
    sys.exit("FAIL: usbd_pvt.h's usbd_class_driver_t matches neither stock nor patched form.")

# 04b: usbd.c -- wire audiod_xfer_isr into the AUDIO driver table entry, and
# dispatch to it from dcd_event_handler's DCD_EVENT_XFER_COMPLETE (a case
# that does not exist in stock 0.18.0 -- that event always falls to
# `default: send = true;` and is unconditionally queued).
src3_now = f3.read_text()
STOCK4B_TABLE = """        .control_xfer_cb  = audiod_control_xfer_cb,
        .xfer_cb          = audiod_xfer_cb,
        .sof              = audiod_sof_isr"""
MARK4B_TABLE = "audiod_xfer_isr"
PATCHED4B_TABLE = """        .control_xfer_cb  = audiod_control_xfer_cb,
        .xfer_cb          = audiod_xfer_cb,
        // pico-link (bead pico-link-2ap.6): always wired (like upstream PR
        // #3150) -- audiod_xfer_isr() itself is a no-op deferring to
        // xfer_cb() unless PL_USB_ISO_XFER_ISR is 1. See
        // firmware/src/tusb_config.h and sdk-patches/README.md.
        .xfer_isr         = audiod_xfer_isr,
        .sof              = audiod_sof_isr"""

STOCK4B_HANDLER = """    case DCD_EVENT_SETUP_RECEIVED:
      TU_ASSERT(_usbd_queued_setup > 0,);
      _usbd_queued_setup--;"""

if MARK4B_TABLE in src3_now:
    print("ok: 04b-tinyusb-usbd-xfer-isr-wiring already applied")
else:
    if STOCK4B_TABLE not in src3_now:
        sys.exit("FAIL: usbd.c's AUDIO driver table entry matches neither stock nor patched form.")
    src3_now = src3_now.replace(STOCK4B_TABLE, PATCHED4B_TABLE, 1)

    STOCK4B_XFER = """      case DCD_EVENT_XFER_COMPLETE: {
        // Invoke the class callback associated with the endpoint address
        uint8_t const ep_addr = event.xfer_complete.ep_addr;
        uint8_t const epnum = tu_edpt_number(ep_addr);
        uint8_t const ep_dir = tu_edpt_dir(ep_addr);

        TU_LOG_USBD("on EP %02X with %u bytes\\r\\n", ep_addr, (unsigned int) event.xfer_complete.len);

        _usbd_dev.ep_status[epnum][ep_dir].busy = 0;
        _usbd_dev.ep_status[epnum][ep_dir].claimed = 0;

        if (0 == epnum) {"""
    if STOCK4B_XFER not in src3_now:
        sys.exit("FAIL: usbd.c's tud_task_ext DCD_EVENT_XFER_COMPLETE case matches neither stock nor patched form (04b xfer).")
    # tud_task_ext's DCD_EVENT_XFER_COMPLETE case is left untouched -- it is
    # only reached when xfer_isr declined (or the driver has none), in which
    # case ep_status was already reverted to busy/claimed=1 below in
    # dcd_event_handler, so re-clearing it here is correct and matches the
    # unconditional-queue path's existing behaviour exactly.
    STOCK4B_HANDLER_FULL = """    case DCD_EVENT_SETUP_RECEIVED:
      _usbd_queued_setup++;
      send = true;
      break;

    default:
      send = true;
      break;
  }"""
    PATCHED4B_HANDLER = """    case DCD_EVENT_SETUP_RECEIVED:
      _usbd_queued_setup++;
      send = true;
      break;

    // pico-link (bead pico-link-2ap.6): if the owning class driver offers an
    // xfer_isr hook, give it first refusal on the completion HERE, in true
    // ISR context, instead of unconditionally queuing for tud_task(). NULL
    // (every driver but AUDIO, and AUDIO itself unless PL_USB_ISO_XFER_ISR
    // is 1) falls straight through to the unconditional queue below,
    // identical to stock. xfer_isr() returning true means it fully handled
    // the completion (including any re-arm) and this event must NOT also be
    // queued for xfer_cb; false defers to the existing task-context path.
    // ep_status housekeeping mirrors tud_task_ext()'s DCD_EVENT_XFER_COMPLETE
    // case so xfer_cb() sees identical state on whichever path ran.
    case DCD_EVENT_XFER_COMPLETE: {
      uint8_t const ep_addr = event->xfer_complete.ep_addr;
      uint8_t const epnum = tu_edpt_number(ep_addr);
      uint8_t const ep_dir = tu_edpt_dir(ep_addr);

      send = true;
      if (epnum > 0) {
        usbd_class_driver_t const* driver = get_driver(_usbd_dev.ep2drv[epnum][ep_dir]);
        if (driver && driver->xfer_isr) {
          _usbd_dev.ep_status[epnum][ep_dir].busy = 0;
          _usbd_dev.ep_status[epnum][ep_dir].claimed = 0;

          send = !driver->xfer_isr(event->rhport, ep_addr, (xfer_result_t) event->xfer_complete.result, event->xfer_complete.len);

          // xfer_isr() deferred to xfer_cb() -- revert busy/claimed status
          if (send) {
            _usbd_dev.ep_status[epnum][ep_dir].busy = 1;
            _usbd_dev.ep_status[epnum][ep_dir].claimed = 1;
          }
        }
      }
      break;
    }

    default:
      send = true;
      break;
  }"""
    if STOCK4B_HANDLER_FULL not in src3_now:
        sys.exit("FAIL: usbd.c's dcd_event_handler tail (SETUP_RECEIVED..default) matches neither stock nor patched form.")
    src3_now = src3_now.replace(STOCK4B_HANDLER_FULL, PATCHED4B_HANDLER, 1)
    f3.write_text(src3_now)
    print(f"APPLIED: 04b-tinyusb-usbd-xfer-isr-wiring -> {f3}")

# 04c: audio_device.h -- declare audiod_xfer_isr.
f4c = sdk / "lib/tinyusb/src/class/audio/audio_device.h"
if not f4c.exists():
    sys.exit(f"FAIL: not found: {f4c}\nIs PICO_SDK_PATH correct? (got {sdk})")
src4c = f4c.read_text()
STOCK4C = """bool     audiod_xfer_cb        (uint8_t rhport, uint8_t edpt_addr, xfer_result_t result, uint32_t xferred_bytes);
void     audiod_sof_isr        (uint8_t rhport, uint32_t frame_count);"""
MARK4C = "audiod_xfer_isr"
PATCHED4C = """bool     audiod_xfer_cb        (uint8_t rhport, uint8_t edpt_addr, xfer_result_t result, uint32_t xferred_bytes);
// pico-link (bead pico-link-2ap.6): see sdk-patches/README.md and usbd_pvt.h's
// xfer_isr doc comment.
bool     audiod_xfer_isr       (uint8_t rhport, uint8_t edpt_addr, xfer_result_t result, uint32_t xferred_bytes);
void     audiod_sof_isr        (uint8_t rhport, uint32_t frame_count);"""

if MARK4C in src4c:
    print("ok: 04c-tinyusb-audio-device-h-decl already applied")
elif STOCK4C in src4c:
    f4c.write_text(src4c.replace(STOCK4C, PATCHED4C, 1))
    print(f"APPLIED: 04c-tinyusb-audio-device-h-decl -> {f4c}")
else:
    sys.exit("FAIL: audio_device.h's audiod_xfer_cb/audiod_sof_isr declarations match neither stock nor patched form.")

# 04d: audio_device.c -- define audiod_xfer_isr. Real work only when
# PL_USB_ISO_XFER_ISR is 1 AND CFG_TUD_AUDIO_ENABLE_EP_OUT (always true in
# this project) AND !CFG_TUD_AUDIO_ENABLE_DECODING (this project's config --
# see tusb_config.h). Any other combination returns false unconditionally,
# deferring to audiod_xfer_cb() exactly as stock 0.18.0 always did.
f4d = sdk / "lib/tinyusb/src/class/audio/audio_device.c"
if not f4d.exists():
    sys.exit(f"FAIL: not found: {f4d}\nIs PICO_SDK_PATH correct? (got {sdk})")
src4d = f4d.read_text()
STOCK4D = "#endif//CFG_TUD_AUDIO_ENABLE_EP_OUT\n\n// The following functions are used in case CFG_TUD_AUDIO_ENABLE_DECODING"
MARK4D = "audiod_xfer_isr(uint8_t rhport"
PATCHED4D = '''// pico-link (bead pico-link-2ap.6): ISR-context ISO-OUT re-arm, gated by
// PL_USB_ISO_XFER_ISR (see tusb_config.h; default 0, a no-op). Called
// directly from dcd_event_handler in TRUE USB ISR context (rp2040_usb.c's
// USBCTRL_IRQ via patch 04b), NOT from tud_task() -- backports the
// mechanism of upstream TinyUSB PR #3150 without the surrounding 0.18->0.19
// refactor. Only claims our ISO-OUT endpoint (audio->ep_out); every other
// endpoint (ep_in, ep_fb, ep_int) and every other configuration this
// project does not use (CFG_TUD_AUDIO_ENABLE_DECODING, which is 0 here)
// returns false so usbd.c falls back to the unchanged audiod_xfer_cb()
// task-context path. Body replicates audiod_rx_done_cb()'s
// !CFG_TUD_AUDIO_ENABLE_DECODING / USE_LINEAR_BUFFER_RX branch (this
// project's config): copy the just-received packet out of the linear
// buffer into the OUT FIFO, THEN re-arm -- re-arming first would let
// TinyUSB overwrite lin_buf_out before this copy runs.
bool audiod_xfer_isr(uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes) {
  (void) result;
#if PL_USB_ISO_XFER_ISR && CFG_TUD_AUDIO_ENABLE_EP_OUT && !CFG_TUD_AUDIO_ENABLE_DECODING && USE_LINEAR_BUFFER_RX
  for (uint8_t func_id = 0; func_id < CFG_TUD_AUDIO; func_id++) {
    audiod_function_t *audio = &_audiod_fct[func_id];
    if (audio->ep_out != ep_addr) {
      continue;
    }

    uint8_t idxItf = 0;
    uint8_t const *dummy2;
    uint8_t idx_audio_fct = audiod_get_audio_fct_idx(audio);
    if (!audiod_get_AS_interface_index(audio->ep_out_as_intf_num, audio, &idxItf, &dummy2)) {
      return false;
    }

    // Weak callback: informs the app a packet arrived, before FIFO write.
    if (!tud_audio_rx_done_pre_read_cb(rhport, (uint16_t) xferred_bytes, idx_audio_fct, audio->ep_out, audio->alt_setting[idxItf])) {
      return false;
    }

    // Data currently is in the linear buffer -- copy into the EP OUT FIFO
    // BEFORE re-arming, since re-arming lets TinyUSB overwrite lin_buf_out.
    if (!tu_fifo_write_n(&audio->ep_out_ff, audio->lin_buf_out, (uint16_t) xferred_bytes)) {
      return false;
    }

    // Re-arm for next receive -- THE point of this patch: this call now
    // happens from true ISR context instead of tud_task().
    if (!usbd_edpt_xfer(rhport, audio->ep_out, audio->lin_buf_out, audio->ep_out_sz)) {
      return false;
    }

  #if CFG_TUD_AUDIO_ENABLE_FEEDBACK_EP
    if (audio->feedback.compute_method == AUDIO_FEEDBACK_METHOD_FIFO_COUNT) {
      audiod_fb_fifo_count_update(audio, tu_fifo_count(&audio->ep_out_ff));
    }
  #endif

    // Weak callback: informs the app decoding/FIFO-write completed.
    if (!tud_audio_rx_done_post_read_cb(rhport, (uint16_t) xferred_bytes, idx_audio_fct, audio->ep_out, audio->alt_setting[idxItf])) {
      return false;
    }

    return true;
  }
#else
  (void) rhport;
  (void) ep_addr;
  (void) xferred_bytes;
#endif
  return false;
}

#endif//CFG_TUD_AUDIO_ENABLE_EP_OUT

// The following functions are used in case CFG_TUD_AUDIO_ENABLE_DECODING'''

if MARK4D in src4d:
    print("ok: 04d-tinyusb-audio-device-c-isr already applied")
elif STOCK4D in src4d:
    f4d.write_text(src4d.replace(STOCK4D, PATCHED4D, 1))
    print(f"APPLIED: 04d-tinyusb-audio-device-c-isr -> {f4d}")
else:
    sys.exit("FAIL: audio_device.c's CFG_TUD_AUDIO_ENABLE_EP_OUT closing #endif matches neither stock nor patched form.")

# --- 05: reset transfer state BEFORE notifying the stack (upstream TinyUSB
# PR #3203, "fix rp2 iso transfer with new audio driver") ------------------
# HARD DEPENDENCY of patch 04, not optional and not gated by
# PL_USB_ISO_XFER_ISR: stock 0.18.0's hw_handle_buff_status() calls
# dcd_event_xfer_complete() (which patch 04b can now dispatch SYNCHRONOUSLY
# into audiod_xfer_isr() from true ISR context) BEFORE hw_endpoint_reset_transfer(ep)
# clears ep->active and the endpoint's transfer bookkeeping. With patch 04
# enabled, xfer_isr's re-arm (usbd_edpt_xfer) would then run against a
# still-active endpoint struct -- exactly the arm/complete disorder patches
# 01/02 exist to survive, except here it is self-inflicted by this patch set
# rather than a host/device race, and reordering removes the cause instead
# of just counting the symptom. Applied unconditionally (not gated by
# PL_USB_ISO_XFER_ISR) because it is a pure reordering with no observable
# effect on the existing queued xfer_cb path: dcd_event_xfer_complete()
# still queues (or, with 04b + the flag off, xfer_isr defers) exactly the
# same event with exactly the same xferred_len, just after hw state is
# already clean instead of before.
f5 = sdk / "lib/tinyusb/src/portable/raspberrypi/rp2040/dcd_rp2040.c"
if not f5.exists():
    sys.exit(f"FAIL: not found: {f5}\nIs PICO_SDK_PATH correct? (got {sdk})")
src5 = f5.read_text()

STOCK5 = """      bool done = hw_endpoint_xfer_continue(ep);
      if (done) {
        // Notify
        dcd_event_xfer_complete(0, ep->ep_addr, ep->xferred_len, XFER_RESULT_SUCCESS, true);
        hw_endpoint_reset_transfer(ep);
      }"""
MARK5 = "const uint16_t xferred_len = ep->xferred_len"
PATCHED5 = """      bool done = hw_endpoint_xfer_continue(ep);
      if (done) {
        // pico-link (bead pico-link-2ap.6, upstream TinyUSB PR #3203 "fix rp2
        // iso transfer with new audio driver"): reset transfer state BEFORE
        // notifying the stack, not after. dcd_event_xfer_complete() below can
        // now (patch 04) synchronously call into a class driver's xfer_isr()
        // from THIS ISR, which may re-arm the SAME endpoint via
        // usbd_edpt_xfer() before returning -- that re-arm must not race
        // hw_endpoint_reset_transfer() clearing ep->active and friends.
        // Capture xferred_len first since reset_transfer() clears it.
        const uint16_t xferred_len = ep->xferred_len;
        hw_endpoint_reset_transfer(ep);
        dcd_event_xfer_complete(0, ep->ep_addr, xferred_len, XFER_RESULT_SUCCESS, true);
      }"""

if MARK5 in src5:
    print("ok: 05-tinyusb-rp2040-reset-before-notify already applied")
elif STOCK5 in src5:
    f5.write_text(src5.replace(STOCK5, PATCHED5, 1))
    print(f"APPLIED: 05-tinyusb-rp2040-reset-before-notify -> {f5}")
else:
    sys.exit("FAIL: dcd_rp2040.c's hw_handle_buff_status done-branch matches neither stock nor patched form.")

# --- 06: count bytes tu_fifo_write_n silently drops in audiod_xfer_isr ----
# (bead pico-link-9ziq, F2). tu_fifo_write_n() returns the number of bytes it
# ACTUALLY wrote, clamped to the FIFO's remaining room -- not a bool -- but
# audiod_xfer_isr's `if (!tu_fifo_write_n(...)) return false;` only reacts to
# a return of exactly 0 (a completely full FIFO). A PARTIAL write (FIFO had
# room for some but not all of xferred_bytes) makes that condition false, so
# the tail of the packet is dropped with nothing counting it -- Ada's finding
# for this bead. This patch captures the return value and adds the shortfall
# (xferred_bytes - written) to pl_usb_fifo_shortfall_bytes (defined in
# firmware/src/usb_pump.c) whenever it is nonzero, covering both the partial
# case and the full-FIFO (written == 0) case already handled by the existing
# `return false`. Behaviour (what gets re-armed, what gets returned) is
# UNCHANGED -- this is measurement only, per this bead's design doc.
f6 = sdk / "lib/tinyusb/src/class/audio/audio_device.c"
src6 = f6.read_text()
STOCK6 = """    // Data currently is in the linear buffer -- copy into the EP OUT FIFO
    // BEFORE re-arming, since re-arming lets TinyUSB overwrite lin_buf_out.
    if (!tu_fifo_write_n(&audio->ep_out_ff, audio->lin_buf_out, (uint16_t) xferred_bytes)) {
      return false;
    }"""
MARK6 = "pl_usb_fifo_shortfall_bytes"
PATCHED6 = """    // Data currently is in the linear buffer -- copy into the EP OUT FIFO
    // BEFORE re-arming, since re-arming lets TinyUSB overwrite lin_buf_out.
    // pico-link (bead pico-link-9ziq, F2): tu_fifo_write_n() returns bytes
    // ACTUALLY written (clamped on a non-overwritable FIFO), not a bool --
    // a partial write silently drops the tail with the old `if (!...)` test
    // alone. Count the shortfall either way. Defined in usb_pump.c. See
    // firmware/sdk-patches/README.md (patch 06).
    uint16_t written = tu_fifo_write_n(&audio->ep_out_ff, audio->lin_buf_out, (uint16_t) xferred_bytes);
    if (written < (uint16_t) xferred_bytes) {
      extern volatile uint32_t pl_usb_fifo_shortfall_bytes;
      pl_usb_fifo_shortfall_bytes += (uint32_t)((uint16_t) xferred_bytes - written);
    }
    if (written == 0) {
      return false;
    }"""

if MARK6 in src6:
    print("ok: 06-tinyusb-audio-device-c-fifo-shortfall already applied")
elif STOCK6 in src6:
    f6.write_text(src6.replace(STOCK6, PATCHED6, 1))
    print(f"APPLIED: 06-tinyusb-audio-device-c-fifo-shortfall -> {f6}")
else:
    sys.exit("FAIL: audio_device.c's audiod_xfer_isr tu_fifo_write_n call matches neither stock nor patched form.")

# --- 07: ISO-IN (mic) re-arm in TRUE ISR context -------------------------
# (bead pico-link-1q4u.11). Patch 04 moved only the ISO-OUT re-arm into
# audiod_xfer_isr; the mic's ISO IN endpoint was still re-armed from
# audiod_tx_done_cb in tud_task() context, i.e. on this firmware from
# pl_usb_pump_worker_irq at a phase set by our own 1 ms timer. Measured
# consequence: runs of SOFs with EP 0x86's USB_BUF_CTRL_AVAIL clear, matching
# the host's AppleUSBIORequest transaction errors (0xe00002ed) 1:1, which
# AppleUSBAudio answers by resetting the input engine.
#
# This adds an ep_in branch to audiod_xfer_isr, replicating exactly the
# branch of audiod_tx_done_cb this project's config actually compiles
# (!CFG_TUD_AUDIO_ENABLE_ENCODING, !CFG_TUD_AUDIO_EP_IN_FLOW_CONTROL,
# USE_LINEAR_BUFFER_TX == 1 on RP2040/RP2350) and nothing else; any other
# configuration is #if'd out and defers to the unchanged task-context path.
# Gated by PL_USB_MIC_XFER_ISR (firmware/src/tusb_config.h, default 1;
# cmake -B build -DPL_USB_MIC_XFER_ISR=OFF for the A/B control).
#
# The IN branch lives inside audiod_xfer_isr, which patch 04d placed inside
# audio_device.c's `#if CFG_TUD_AUDIO_ENABLE_EP_OUT` block -- harmless here
# (this project always has an ISO-OUT speaker) but it DOES mean the IN half is
# only compiled when EP_OUT is also enabled. Deliberate: keeping one function
# matches upstream #3150's shape and avoids a second dispatch site.
f7 = sdk / "lib/tinyusb/src/class/audio/audio_device.c"
src7 = f7.read_text()
STOCK7 = """bool audiod_xfer_isr(uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes) {
  (void) result;
#if PL_USB_ISO_XFER_ISR"""
MARK7 = "pl_usb_mic_isr_loads"
PATCHED7 = """bool audiod_xfer_isr(uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes) {
  (void) result;

// pico-link (bead pico-link-1q4u.11), patch 07: the ISO-IN half. Re-arms the
// mic's isochronous IN endpoint HERE, in true USB ISR context, microseconds
// after the completion -- instead of from audiod_tx_done_cb in tud_task(),
// which on this firmware runs from a 1 ms timer-pended IRQ whose phase
// against the bus is arbitrary, leaving the endpoint unarmed at the host's
// next IN token often enough to cost a host engine reset per few seconds.
// Replicates ONLY the branch of audiod_tx_done_cb this project compiles.
#if defined(PL_USB_MIC_XFER_ISR) && PL_USB_MIC_XFER_ISR && CFG_TUD_AUDIO_ENABLE_EP_IN && !CFG_TUD_AUDIO_ENABLE_ENCODING && !CFG_TUD_AUDIO_EP_IN_FLOW_CONTROL && USE_LINEAR_BUFFER_TX
  if ((ep_addr & TUSB_DIR_IN_MASK) != 0) {
    for (uint8_t func_id = 0; func_id < CFG_TUD_AUDIO; func_id++) {
      audiod_function_t *audio = &_audiod_fct[func_id];
      // ep_in is cleared to 0 on alt 0 (audiod_set_interface), so a stale
      // completion arriving after teardown matches nothing and falls through
      // to the unchanged task-context path.
      if (audio->ep_in == 0 || audio->ep_in != ep_addr) {
        continue;
      }

      uint8_t idxItf = 0;
      uint8_t const *dummy3;
      uint8_t idx_audio_fct = audiod_get_audio_fct_idx(audio);
      if (!audiod_get_AS_interface_index(audio->ep_in_as_intf_num, audio, &idxItf, &dummy3)) {
        return false;
      }
      // UAC2: nothing is to be sent on alt 0.
      if (audio->alt_setting[idxItf] == 0) {
        return false;
      }

      // Counts loads taken on THIS path, so "the re-arm really moved into the
      // ISR" is measurable rather than assumed. Defined in usb_mic.c.
      { extern volatile uint32_t pl_usb_mic_isr_loads; pl_usb_mic_isr_loads++; }

      // Weak callback: the app loads the next frame into ep_in_ff here.
      if (!tud_audio_tx_done_pre_load_cb(rhport, idx_audio_fct, audio->ep_in, audio->alt_setting[idxItf])) {
        return false;
      }

      uint16_t n_bytes_tx = tu_min16(tu_fifo_count(&audio->ep_in_ff), audio->ep_in_sz);
      tu_fifo_read_n(&audio->ep_in_ff, audio->lin_buf_in, n_bytes_tx);
      if (!usbd_edpt_xfer(rhport, audio->ep_in, audio->lin_buf_in, n_bytes_tx)) {
        // Returning false hands the completion to the unchanged
        // audiod_xfer_cb() path, which calls the pre-load callback again and
        // therefore costs ONE frame of app data -- but it is the only way to
        // get the endpoint armed again at all. Returning true here would
        // leave it permanently unarmed, i.e. a dead stream. Counted.
        { extern volatile uint32_t pl_usb_mic_arm_fail; pl_usb_mic_arm_fail++; }
        return false;
      }

      (void) tud_audio_tx_done_post_load_cb(rhport, n_bytes_tx, idx_audio_fct, audio->ep_in, audio->alt_setting[idxItf]);
      return true;
    }
  }
#endif

#if PL_USB_ISO_XFER_ISR"""

if MARK7 in src7:
    print("ok: 07-tinyusb-audio-device-c-iso-in-isr already applied")
elif STOCK7 in src7:
    f7.write_text(src7.replace(STOCK7, PATCHED7, 1))
    print(f"APPLIED: 07-tinyusb-audio-device-c-iso-in-isr -> {f7}")
else:
    sys.exit("FAIL: audio_device.c's audiod_xfer_isr prologue matches neither stock nor patched form (07).")

# --- 08: EP0 OUT data stage as ONE multi-packet transfer (bead pico-link-yw8j.3) ---
# Stock usbd_control.c arms EP0 OUT one 64 B packet at a time and re-arms from
# tud_task() after each, so EP0 is unarmed (host NAKs) for a worker round trip
# per packet. The RP2040/RP2350 DCD already continues a multi-packet transfer
# inside the USB ISR (hw_endpoint_xfer_continue re-arms the next packet), and
# completes ONCE with the total length. This adds an opt-in entry,
# tud_control_xfer_out_direct(), that hands the whole OUT data stage to the DCD
# straight into the caller's buffer. Everything else on EP0 is stock.
# Gated by PL_USB_EP0_OUT_DIRECT (default OFF): knob off -> the file compiles to
# the stock code token for token. A direct completion is by construction the end
# of the data stage (the DCD only completes at remaining==0 or a short packet /
# ZLP), so it is NOT subject to the stock "xferred < 64" test.
f8 = sdk / "lib/tinyusb/src/device/usbd_control.c"
src8 = f8.read_text()
MARK8 = "pl_ep0_direct_arms"
if MARK8 in src8:
    print("ok: 08-tinyusb-usbd-control-ep0-out-direct already applied")
else:
    def rep8(s, stock, patched, count=1):
        if s.count(stock) != count:
            sys.exit(f"FAIL: usbd_control.c stock text for patch 08 not found {count}x: {stock[:60]!r}")
        return s.replace(stock, patched)
    a = src8
    a = rep8(a, "  usbd_control_xfer_cb_t complete_cb;\n} usbd_control_xfer_t;\n",
"""  usbd_control_xfer_cb_t complete_cb;
#if defined(PL_USB_EP0_OUT_DIRECT) && PL_USB_EP0_OUT_DIRECT
  bool direct; // pico-link patch 08: OUT data stage armed as one multi-packet DCD transfer
#endif
} usbd_control_xfer_t;

#if defined(PL_USB_EP0_OUT_DIRECT) && PL_USB_EP0_OUT_DIRECT
// pico-link (bead pico-link-yw8j.3), patch 08. Counters, read via the accessor
// below. arms = direct transfers started, done = direct completions seen,
// fallbacks = requests that asked for direct but took the stock path.
volatile uint32_t pl_ep0_direct_arms, pl_ep0_direct_done, pl_ep0_direct_fallbacks;
void pl_ep0_direct_counts(uint32_t* arms, uint32_t* done, uint32_t* fallbacks) {
  *arms = pl_ep0_direct_arms;
  *done = pl_ep0_direct_done;
  *fallbacks = pl_ep0_direct_fallbacks;
}
// Data stage is complete if this was a direct transfer (see header comment of
// tud_control_xfer_out_direct) ...
#define PL_EP0_DIRECT_DONE _ctrl_xfer.direct ||
#else
#define PL_EP0_DIRECT_DONE
#endif
""")
    # clear the flag on every stock request setup
    a = rep8(a, "  _ctrl_xfer.total_xferred = 0U;\n  _ctrl_xfer.data_len = tu_min16(len, request->wLength);\n",
"""  _ctrl_xfer.total_xferred = 0U;
#if defined(PL_USB_EP0_OUT_DIRECT) && PL_USB_EP0_OUT_DIRECT
  _ctrl_xfer.direct = false;
#endif
  _ctrl_xfer.data_len = tu_min16(len, request->wLength);
""")
    a = rep8(a, "  _ctrl_xfer.buffer = NULL;\n  _ctrl_xfer.total_xferred = 0;\n  _ctrl_xfer.data_len = 0;\n",
"""  _ctrl_xfer.buffer = NULL;
  _ctrl_xfer.total_xferred = 0;
#if defined(PL_USB_EP0_OUT_DIRECT) && PL_USB_EP0_OUT_DIRECT
  _ctrl_xfer.direct = false;
#endif
  _ctrl_xfer.data_len = 0;
""", count=2)
    a = rep8(a, "//--------------------------------------------------------------------+\n// USBD API\n//--------------------------------------------------------------------+\n",
"""#if defined(PL_USB_EP0_OUT_DIRECT) && PL_USB_EP0_OUT_DIRECT
// pico-link (bead pico-link-yw8j.3), patch 08. Like tud_control_xfer() for a
// control-OUT data stage, but the whole stage (wLength bytes) is handed to the
// DCD as ONE transfer written straight into `buffer`, so the RP2040/RP2350 DCD
// re-arms each following 64 B packet inside the USB ISR instead of after a
// tud_task() round trip. `buffer` must stay valid and unread until the control
// complete callback runs (CONTROL_STAGE_DATA/ACK); it is written from IRQ.
// Falls back to the stock path unless this is an OUT request with wLength > 0
// and len >= wLength. A SETUP or bus reset mid stage aborts the DCD transfer
// (reset_ep0) and the next request overwrites this state; the partly written
// buffer is never reported as complete.
bool tud_control_xfer_out_direct(uint8_t rhport, const tusb_control_request_t* request, void* buffer, uint16_t len) {
  if (request->bmRequestType_bit.direction != TUSB_DIR_OUT || request->wLength == 0U || buffer == NULL ||
      len < request->wLength) {
    pl_ep0_direct_fallbacks++;
    return tud_control_xfer(rhport, request, buffer, len);
  }

  _ctrl_xfer.request = (*request);
  _ctrl_xfer.buffer = (uint8_t*) buffer;
  _ctrl_xfer.total_xferred = 0U;
  _ctrl_xfer.data_len = request->wLength;
  _ctrl_xfer.direct = true;
  pl_ep0_direct_arms++;
  TU_ASSERT(usbd_edpt_xfer(rhport, EDPT_CTRL_OUT, (uint8_t*) buffer, _ctrl_xfer.data_len));
  return true;
}
#endif

//--------------------------------------------------------------------+
// USBD API
//--------------------------------------------------------------------+
""")
    a = rep8(a, "    TU_VERIFY(_ctrl_xfer.buffer);\n    memcpy(_ctrl_xfer.buffer, _ctrl_epbuf.buf, xferred_bytes);\n",
"""    TU_VERIFY(_ctrl_xfer.buffer);
#if defined(PL_USB_EP0_OUT_DIRECT) && PL_USB_EP0_OUT_DIRECT
    // patch 08: the DCD already wrote the bytes into the caller's buffer.
    if (_ctrl_xfer.direct) {
      pl_ep0_direct_done++;
    } else
#endif
    memcpy(_ctrl_xfer.buffer, _ctrl_epbuf.buf, xferred_bytes);
""")
    a = rep8(a, "  if ((_ctrl_xfer.request.wLength == _ctrl_xfer.total_xferred) ||\n      (xferred_bytes < CFG_TUD_ENDPOINT0_SIZE)) {",
"  if (PL_EP0_DIRECT_DONE (_ctrl_xfer.request.wLength == _ctrl_xfer.total_xferred) ||\n      (xferred_bytes < CFG_TUD_ENDPOINT0_SIZE)) {")
    f8.write_text(a)
    print(f"APPLIED: 08-tinyusb-usbd-control-ep0-out-direct -> {f8}")

# --- 09: EP0 has no endpoint control register (NULL deref) ---------------
f9 = sdk / "lib/tinyusb/src/portable/raspberrypi/rp2040/rp2040_usb.c"
src9 = f9.read_text()
MARK9 = "patch 09"
STOCK9 = """  // sync buffer 1 if double buffered
  if ((*ep->endpoint_control) & EP_CTRL_DOUBLE_BUFFERED_BITS) {"""
PATCHED9 = """#if defined(PL_USB_EP0_OUT_DIRECT) && PL_USB_EP0_OUT_DIRECT
  // pico-link (bead pico-link-yw8j.5), patch 09. ENDPOINT 0 HAS NO ENDPOINT
  // CONTROL REGISTER: dcd_rp2040.c's hw_endpoint_init() leaves
  // ep->endpoint_control NULL for endpoint 0 because the EP0 buffer offsets
  // are fixed in dpram. The stock test below therefore dereferences NULL,
  // which on RP2350 reads the bootrom at 0x00000000. MEASURED on the custom
  // board (bead pico-link-yw8j.5): that word is 0xF0000000, so
  // EP_CTRL_DOUBLE_BUFFERED_BITS (bit 30) reads back SET. So the double-buffer
  // branch is taken for EP0, sync_ep_buffer(ep, 1) reads the unused high half
  // of the EP0 buffer control register, sees 0 bytes, treats that as a short
  // packet and sets ep->remaining_len = 0.
  //
  // For stock EP0 traffic that is invisible: usbd_control.c arms one packet
  // per data-stage transaction, so remaining_len is already 0 and the bogus
  // buffer-1 sync copies 0 bytes. But it ends a MULTI-PACKET EP0 OUT transfer
  // (patch 08) after its FIRST 64 B packet. The stack then arms the
  // status-stage ZLP while the host is still sending data, and the control
  // transfer deadlocks until the host times out. See
  // firmware/sdk-patches/README.md (patch 09).
  //
  // sync buffer 1 if double buffered
  if (ep->endpoint_control != NULL && ((*ep->endpoint_control) & EP_CTRL_DOUBLE_BUFFERED_BITS)) {
#else
  // sync buffer 1 if double buffered
  if ((*ep->endpoint_control) & EP_CTRL_DOUBLE_BUFFERED_BITS) {
#endif"""
if MARK9 in src9:
    print("ok: 09-tinyusb-rp2040-ep0-no-endpoint-control already applied")
elif STOCK9 in src9:
    f9.write_text(src9.replace(STOCK9, PATCHED9, 1))
    print(f"APPLIED: 09-tinyusb-rp2040-ep0-no-endpoint-control -> {f9}")
else:
    sys.exit("FAIL: patch 09 anchor not found in rp2040_usb.c (neither stock nor patched).")

# --- 10: HFP AG run-loop re-entrancy guard (bead pico-link-f8f8) -------------
# hfp_ag_run_for_context() sends a response (hfp_ag_send_ok -> rfcomm_send)
# and only afterwards clears hfp_connection->command / advances ->state.
# On this stack the send re-enters hfp_ag_run_for_context() synchronously
# (measured: state stays at W4_NOTIFY_ON_CODECS for the whole burst), so ONE
# AT+BAC was answered with FIVE "OK"s. A headset that treats each OK as the
# reply to its next command (Sony WH-1000XM4) consumed the extras as replies
# to CIND=?/CIND?/CMER/..., raced ahead, and the AG state machine never saw
# those commands -- the SLC never came up and no voice was offered. The
# nested call is skipped; the outer call has just sent, so it re-requests
# RFCOMM can-send-now itself and the next step runs from the event loop.
f10 = sdk / "lib/btstack/src/classic/hfp_ag.c"
if not f10.exists():
    sys.exit(f"FAIL: not found: {f10}\nIs PICO_SDK_PATH correct? (got {sdk})")
src10 = f10.read_text()
STOCK10 = "static void hfp_ag_run_for_context(hfp_connection_t *hfp_connection){\n\n\tbtstack_assert(hfp_connection != NULL);"
MARK10 = "pl_hfp_ag_run_active"
PATCHED10 = """// pico-link (bead pico-link-f8f8): re-entrancy guard, see
// firmware/sdk-patches/README.md (patch 10).
static void hfp_ag_run_for_context_impl(hfp_connection_t *hfp_connection);
static const hfp_connection_t * pl_hfp_ag_run_active;
static void hfp_ag_run_for_context(hfp_connection_t *hfp_connection){
    if (pl_hfp_ag_run_active == hfp_connection) return;
    pl_hfp_ag_run_active = hfp_connection;
    hfp_ag_run_for_context_impl(hfp_connection);
    pl_hfp_ag_run_active = NULL;
}

static void hfp_ag_run_for_context_impl(hfp_connection_t *hfp_connection){

\tbtstack_assert(hfp_connection != NULL);"""
if MARK10 in src10:
    print("ok: 10-btstack-hfp-ag-run-reentrancy already applied")
elif STOCK10 in src10:
    f10.write_text(src10.replace(STOCK10, PATCHED10, 1))
    print(f"APPLIED: 10-btstack-hfp-ag-run-reentrancy -> {f10}")
else:
    sys.exit("FAIL: patch 10 anchor not found in hfp_ag.c (neither stock nor patched).")

# --- 12: HCI connection collision (bead pico-link-g40i.5) --------------------
# Backport of upstream BTstack be7469f189, f1a2ef6a50 and 76a5b563c3. When we
# page a headset while it pages us, both use one hci_connection_t; stock code
# frees it on the Connection Exists completion of our page, and the incoming
# link then completes into nothing.
# The two globals are weak so that a build without firmware/src/bt.c's
# definitions (an older branch against this shared SDK) still links.
f12 = sdk / "lib/btstack/src/hci.c"
if not f12.exists():
    sys.exit(f"FAIL: not found: {f12}\nIs PICO_SDK_PATH correct? (got {sdk})")
src12 = f12.read_text()
MARK12 = "pl_hci_collision_ignored"

STOCK12A = "static void event_handler(uint8_t *packet, uint16_t size){\n"
PATCHED12A = """// pico-link (bead pico-link-g40i.5): see firmware/sdk-patches/README.md
// (patch 12). Overridden by firmware/src/bt.c.
__attribute__((weak)) volatile uint32_t pl_hci_collision_ignored;
__attribute__((weak)) volatile bool pl_hci_collision_patch_enabled = true;

""" + STOCK12A

STOCK12B = """                    // expected states
                    case ACCEPTED_CONNECTION_REQUEST:
                    case SENT_CREATE_CONNECTION:
                        break;
                    // unexpected state -> ignore
                    default:
                        // don't forward event to app
                        return;
                }
                if (!packet[2]){
                    conn->state = OPEN;
                    conn->con_handle = little_endian_read_16(packet, 3);
"""
PATCHED12B = """                    // expected states
                    case SENT_CREATE_CONNECTION:
                        break;
                    // pico-link patch 12: Page Timeout or Connection Exists
                    // after an incoming connection request is a connection
                    // collision => ignore event.
                    case RECEIVED_CONNECTION_REQUEST:
                    case ACCEPTED_CONNECTION_REQUEST:
                        switch (packet[2]) {
                            case ERROR_CODE_PAGE_TIMEOUT:
                            case ERROR_CODE_ACL_CONNECTION_ALREADY_EXISTS:
                                if (pl_hci_collision_patch_enabled) {
                                    pl_hci_collision_ignored++;
                                    return;
                                }
                                break;
                            default:
                                break;
                        }
                        break;
                    // unexpected state -> ignore
                    default:
                        // don't forward event to app
                        return;
                }
                if (!packet[2]){
                    conn->state = OPEN;
                    conn->con_handle = little_endian_read_16(packet, 3);
"""

STOCK12C = """                    connection->state = ACCEPTED_CONNECTION_REQUEST;
                    hci_send_cmd(&hci_accept_connection_request, connection->address, hci_stack->master_slave_policy);
"""
PATCHED12C = """                    connection->state = ACCEPTED_CONNECTION_REQUEST;
                    // pico-link patch 12: a collided struct still says master
                    connection->role = HCI_ROLE_SLAVE;
                    hci_send_cmd(&hci_accept_connection_request, connection->address, hci_stack->master_slave_policy);
"""

if MARK12 in src12:
    print("ok: 12-btstack-hci-connection-collision already applied")
else:
    for stock, patched in ((STOCK12A, PATCHED12A), (STOCK12B, PATCHED12B), (STOCK12C, PATCHED12C)):
        if src12.count(stock) != 1:
            sys.exit("FAIL: patch 12 anchor not found once in hci.c (neither stock nor patched).")
        src12 = src12.replace(stock, patched, 1)
    f12.write_text(src12)
    print(f"APPLIED: 12-btstack-hci-connection-collision -> {f12}")
# --- 11: audio_device.c accepts a UAC1 function (bead pico-link-tn0q) --------
# TinyUSB 0.18.0's audio class driver is UAC2-only: audiod_open() rejects any
# AC interface whose bInterfaceProtocol is not 0x20, and three lookups read the
# class-specific AC header's wTotalLength at the UAC2 offset (6). UAC1 has no
# bCategory byte, so its wTotalLength sits at offset 5. For a UAC2 descriptor
# (bcdADC 0x0200) the patched code reads exactly what stock does, so this is
# applied unconditionally. Upstream UAC1 support is TinyUSB 0.20.0 (PR #3270);
# upgrading replaces this patch.
f11 = sdk / "lib/tinyusb/src/class/audio/audio_device.c"
src11 = f11.read_text()
MARK11 = "pl_ac_total_len"
STOCK11_PROTO = """  // Verify version is correct - this check can be omitted
  TU_VERIFY(itf_desc->bInterfaceProtocol == AUDIO_INT_PROTOCOL_CODE_V2);"""
PATCHED11_PROTO = """  // Verify version is correct - this check can be omitted
  // pico-link (bead pico-link-tn0q), patch 11: also accept UAC1 (protocol 0).
  TU_VERIFY(itf_desc->bInterfaceProtocol == AUDIO_INT_PROTOCOL_CODE_V2 ||
            itf_desc->bInterfaceProtocol == 0x00);"""
STOCK11_DECL = "static bool audiod_get_interface(uint8_t rhport, tusb_control_request_t const *p_request);\n"
PATCHED11_DECL = """// pico-link (bead pico-link-tn0q), patch 11: wTotalLength of a class-specific
// AC header. UAC2 (bcdADC >= 0x0200) has bCategory before it (offset 6), UAC1
// does not (offset 5).
static inline uint16_t pl_ac_total_len(uint8_t const *cs_ac) {
  return tu_unaligned_read16(cs_ac + (tu_unaligned_read16(cs_ac + 3) < 0x0200 ? 5 : 6));
}

""" + STOCK11_DECL
STOCK11_LEN = "((audio_desc_cs_ac_interface_t const *) p_desc)->wTotalLength"
if MARK11 in src11:
    print("ok: 11-tinyusb-audio-uac1-header already applied")
elif (src11.count(STOCK11_PROTO) == 1 and src11.count(STOCK11_DECL) == 1
      and src11.count(STOCK11_LEN) == 3):
    src11 = src11.replace(STOCK11_PROTO, PATCHED11_PROTO, 1)
    src11 = src11.replace(STOCK11_DECL, PATCHED11_DECL, 1)
    src11 = src11.replace(STOCK11_LEN, "pl_ac_total_len(p_desc)")
    f11.write_text(src11)
    print(f"APPLIED: 11-tinyusb-audio-uac1-header -> {f11}")
else:
    sys.exit("FAIL: audio_device.c matches neither the stock nor the patched form (11).")
PY
