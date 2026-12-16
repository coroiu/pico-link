// Pico Link firmware -- M3: TinyUSB device stack configuration.
//
// This project now owns TinyUSB's descriptors and config directly (see
// CMakeLists.txt: linking `tinyusb_device` sets LIB_TINYUSB_DEVICE=1, which
// compiles OUT pico_stdio_usb's own default tusb_config.h and descriptor
// generation -- pico_stdio_usb's stdio_usb.c and reset_interface.c stay
// linked in for the console I/O glue and the reset vendor-interface driver,
// but we drive tud_init()/tud_task() ourselves from main.c now).
//
// PROVENANCE: the shape of this file (which knobs exist, in what order)
// follows lib/tinyusb/examples/device/uac2_speaker_fb/src/tusb_config.h
// (MIT, Copyright 2020 Ha Thach / Jerzy Kasenberg) for the audio class
// knobs, with CDC added back in (CFG_TUD_CDC=1) since that example is
// audio-only. No USBPods code.

#ifndef PICO_LINK_TUSB_CONFIG_H
#define PICO_LINK_TUSB_CONFIG_H

// Bead pico-link-l60: this file REPLACES pico_stdio_usb's own
// pico_stdio_usb/include/tusb_config.h, which is the ONLY place
// PICO_STDIO_USB_* defaults (PICO_STDIO_USB_RESET_INTERFACE_SUPPORT_*,
// PICO_STDIO_USB_RESET_RESET_TO_FLASH_DELAY_MS, etc.) come from -- that
// header's own #include "pico/stdio_usb.h" is what a stock build relies on,
// and losing it here is what silently compiled the BOOTSEL/FLASH reset
// branches out of the build (see usb_reset.c/.h and
// .planning/decisions -- .planning/design/2026-08-29-picotool-reset-composite.md
// for the full mechanism). pico/stdio_usb.h defines only PICO_STDIO_USB_*
// macros and prototypes -- no CFG_TUD_* -- so it cannot fight this file's
// own class config below, and every default in it is #ifndef-guarded, so
// this project's own -D overrides (CMakeLists.txt) still win.
#include "pico/stdio_usb.h"

#include "usb_class.h"
#include "usb_descriptors.h"

#ifdef __cplusplus
extern "C" {
#endif

//--------------------------------------------------------------------+
// Board / rhport
//--------------------------------------------------------------------+
#ifndef BOARD_TUD_RHPORT
#define BOARD_TUD_RHPORT 0
#endif
#ifndef BOARD_TUD_MAX_SPEED
#define BOARD_TUD_MAX_SPEED OPT_MODE_DEFAULT_SPEED
#endif

//--------------------------------------------------------------------+
// Common
//--------------------------------------------------------------------+
#ifndef CFG_TUSB_MCU
#error CFG_TUSB_MCU must be defined (should come from linking tinyusb_device -- see CMakeLists.txt)
#endif

#ifndef CFG_TUSB_OS
#define CFG_TUSB_OS OPT_OS_NONE
#endif

#ifndef CFG_TUSB_DEBUG
#define CFG_TUSB_DEBUG 0
#endif

#define CFG_TUD_ENABLED 1
#define CFG_TUD_MAX_SPEED BOARD_TUD_MAX_SPEED

#ifndef CFG_TUSB_MEM_SECTION
#define CFG_TUSB_MEM_SECTION
#endif
#ifndef CFG_TUSB_MEM_ALIGN
#define CFG_TUSB_MEM_ALIGN __attribute__((aligned(4)))
#endif

#ifndef CFG_TUD_ENDPOINT0_SIZE
#define CFG_TUD_ENDPOINT0_SIZE 64
#endif

//--------------------------------------------------------------------+
// Class enables
//--------------------------------------------------------------------+
#define CFG_TUD_CDC    1
#define CFG_TUD_MSC    0
// HID consumer-control (media keys) -- descriptors/enumeration only as of
// bead pico-link-47z.1 (T1); it sends no reports yet. See
// .planning/design/2026-09-02-media-keys.md.
#define CFG_TUD_HID    1
#define CFG_TUD_MIDI   0
// Speaker, plus the microphone function where PL_USB_MIC (usb_descriptors.h).
#define CFG_TUD_AUDIO  (PL_USB_MIC ? 2 : 1)
// Vendor class is NOT used for the reset interface -- that is a hand-rolled
// usbd_class_driver_t (pico-sdk's reset_interface.c), registered via
// usbd_app_driver_get_cb, independent of CFG_TUD_VENDOR.
#define CFG_TUD_VENDOR 0

// CDC FIFO sizes -- 256B gives the console some slack under audio-streaming
// load without costing meaningful RAM (RP2350B has 520KB SRAM).
#define CFG_TUD_CDC_RX_BUFSIZE 256
#define CFG_TUD_CDC_TX_BUFSIZE 256

//--------------------------------------------------------------------+
// HID class (consumer control / media keys)
//--------------------------------------------------------------------+
// One 16-bit usage field, no report ID -- 2 bytes is enough, but TinyUSB's
// examples use 16 as a conventional minimum; costs nothing meaningful on
// RP2350B's 520KB SRAM.
#define CFG_TUD_HID_EP_BUFSIZE 16

//--------------------------------------------------------------------+
// Audio class (speaker, stereo, 16-bit, adaptive, no feedback EP)
//--------------------------------------------------------------------+
// Bead pico-link-53wk: the class (UAC2 or UAC1) is chosen at boot, so the
// function length is a runtime value. TinyUSB reads it in exactly one place,
// audio_device.c's audiod_open() (a runtime assignment, not an array size).
#define CFG_TUD_AUDIO_FUNC_1_DESC_LEN (pl_usb_uac_speaker_desc_len())

// M3 scope boundary: a single fixed format/rate is enough to prove
// enumeration and a clean, measurably-correct stream. Multi-rate switching
// and clock-domain matching against Bluetooth/LDAC are M4+ concerns.
// Bead pico-link-f1rf.4: with PL_HIRES_USB the endpoint buffer and the software
// FIFO are sized for the Hi-res class's 96 kHz (388 B packet, 1552 B FIFO; +960 B
// of .bss against 196 / 784). Without it this is exactly the old 48 kHz sizing.
// The configuration descriptors do NOT read this: the UAC2/UAC1 sets keep their
// 196 B endpoint (usb_descriptors.c PL_UAC_EP_OUT_SZ_48K), only the Hi-res set
// advertises 388. The DPRAM an endpoint takes follows the descriptor it opened.
#if PL_HIRES_USB
#define CFG_TUD_AUDIO_FUNC_1_MAX_SAMPLE_RATE 96000
#else
#define CFG_TUD_AUDIO_FUNC_1_MAX_SAMPLE_RATE 48000
#endif
#define CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX 2
#define CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX 2
#define CFG_TUD_AUDIO_FUNC_1_RESOLUTION_RX 16

// Bead pico-link-ycm2.7.2 (design comment on pico-link-ycm2.7, sec 1/3/4):
// no feedback endpoint at all -- the 3-byte-vs-4-byte feedback-format fight
// between macOS and Windows (pico-link-icb/ycm2.4) disappears structurally
// because there is nothing to disagree on. Rate matching moved to
// drain_servo.c servoing the A2DP credit clock (step 1, pico-link-ycm2.7.1).
#define CFG_TUD_AUDIO_ENABLE_EP_OUT 1
#define CFG_TUD_AUDIO_FUNC_1_EP_OUT_SZ_MAX \
    TUD_AUDIO_EP_SIZE(CFG_TUD_AUDIO_FUNC_1_MAX_SAMPLE_RATE, CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX)
// Full-speed only device (RP2350's USB controller has no high-speed PHY) --
// 4x the max packet size gives ~4ms of slack between audio_task() drains.
#define CFG_TUD_AUDIO_FUNC_1_EP_OUT_SW_BUF_SZ (4 * CFG_TUD_AUDIO_FUNC_1_EP_OUT_SZ_MAX)

#define CFG_TUD_AUDIO_ENABLE_FEEDBACK_EP 0

// Bead pico-link-2ue (VT4a): the UAC2 feature-unit status interrupt
// endpoint, OFF at the top of this bead and measured here. Adds the AC
// interrupt IN endpoint (audiod_open() asserts this is 1 whenever the AC
// interface descriptor declares bNumEndpoints==1 -- audio_device.c:1649)
// and the tud_audio_int_n_write() API used to send a feature-unit
// value-changed status packet. See usb_descriptors.h/.c for the descriptor
// side and usb_audio.c's pl_usb_audio_send_fu_status_interrupt() for the
// console-triggered send this bead uses to measure whether macOS reacts.
// UAC1 has no such endpoint (macOS and Windows ignore UAC1 status interrupts,
// TinyUSB PR 3270), but the knob stays 1 in both classes: a UAC1 AC interface
// with bNumEndpoints=0 is legal under it (audio_device.c asserts only when the
// descriptor declares one), and pl_usb_audio_send_fu_status_interrupt() is a
// no-op in UAC1 mode.
#define CFG_TUD_AUDIO_ENABLE_INTERRUPT_EP 1

// Number of Standard AS Interface Descriptors (one alt-streaming interface
// here: alt 0 = idle/zero-bandwidth, alt 1 = streaming).
#define CFG_TUD_AUDIO_FUNC_1_N_AS_INT 1

#define CFG_TUD_AUDIO_FUNC_1_CTRL_BUF_SZ 64

//--------------------------------------------------------------------+
// Audio function 2: microphone, 16 kHz mono 16-bit -- bead pico-link-1q4u.5
//--------------------------------------------------------------------+
#if PL_USB_MIC
#define CFG_TUD_AUDIO_ENABLE_EP_IN 1
// usb_mic_ring.c picks the 15/16/17-sample frame size itself and must send
// zeros (not empty packets) when unfed, so TinyUSB's flow control is off.
#define CFG_TUD_AUDIO_EP_IN_FLOW_CONTROL 0
#define CFG_TUD_AUDIO_FUNC_1_EP_IN_SZ_MAX 0
#define CFG_TUD_AUDIO_FUNC_2_DESC_LEN (pl_usb_uac_mic_desc_len())
#define CFG_TUD_AUDIO_FUNC_2_N_AS_INT 1
#define CFG_TUD_AUDIO_FUNC_2_CTRL_BUF_SZ 64
#define CFG_TUD_AUDIO_FUNC_2_EP_IN_SZ_MAX TUD_AUDIO_EP_SIZE(16000, 2, 1)
#define CFG_TUD_AUDIO_FUNC_2_EP_IN_SW_BUF_SZ (4 * CFG_TUD_AUDIO_FUNC_2_EP_IN_SZ_MAX)
#define CFG_TUD_AUDIO_FUNC_2_EP_OUT_SZ_MAX 0
#endif

// Bead pico-link-2ap.6: EXPERIMENTAL, default OFF. When 1, sdk-patches/
// 04-tinyusb-audio-iso-out-isr.patch wires audiod's ISO-OUT re-arm
// (usbd_edpt_xfer on audio->ep_out) into TRUE USB ISR context via a new
// xfer_isr class-driver hook, instead of task context via tud_task()'s
// queued DCD_EVENT_XFER_COMPLETE (the stock 0.18.0 path, unchanged when
// this is 0). Backports the mechanism of upstream TinyUSB PR #3150 ("Move
// ISO transfers into xfer_isr", landed in 0.19.0) without the surrounding
// 0.18->0.19 refactor. Motivation: our re-arm's phase within the USB frame
// is currently set by pl_usb_pump_worker_irq's free-running 1ms timer, not
// the bus -- a candidate mechanism for the pico-link-2ap halving. See
// firmware/sdk-patches/README.md and bead pico-link-2ap.6.
//
// DEFAULT ON as of bead pico-link-2ap.6 (2026-09-01): this is the fix for the
// pico-link-2ap halving, verified on hardware over ~960s of continuous
// streaming across two independent soaks (786 clean one-second intervals,
// minimum packets-per-SOF 0.9706 and 0.9990, nothing below 0.95, against a
// pre-fix control that sat at 0.4989-0.5018). Set to 0 to fall back to the
// stock 0.18.0 task-context re-arm, which reintroduces the halving.
#ifndef PL_USB_ISO_XFER_ISR
#define PL_USB_ISO_XFER_ISR 1
#endif

// Bead pico-link-1q4u.11: the same move for the MIC's ISO IN endpoint
// (sdk-patches/07). MEASURED cause of the intermittent capture breakage: the
// IN re-arm ran only from tud_task(), i.e. from pl_usb_pump_worker_irq at a
// phase set by our own 1 ms timer, so the endpoint was periodically still
// unarmed when the host's next IN token arrived -- the host then logs a
// transaction error (0xe00002ed, kIOReturnNotResponding) and AppleUSBAudio's
// processRead tears the engine down. Per-trial transaction errors matched
// per-trial runs of SOFs with EP 0x86 unarmed exactly in 17/20 trials and off
// by one in 3/20; zero unarmed SOFs in all 23 clean trials. With this on the
// re-arm happens microseconds after the completion, inside USBCTRL_IRQ.
//
// Gated SEPARATELY from PL_USB_ISO_XFER_ISR so the IN half can be turned off
// on its own for an A/B control build without also reverting the (proven,
// unrelated) ISO-OUT fix. See firmware/sdk-patches/README.md (patch 07) and
// .planning/design/2026-12-07-mic-iso-in-isr-arm.md.
#ifndef PL_USB_MIC_XFER_ISR
#define PL_USB_MIC_XFER_ISR 1
#endif

// Bead pico-link-yw8j.3 (E2): hand an EP0 control-OUT data stage to the DCD as
// ONE multi-packet transfer so the USB ISR re-arms each 64 B packet, instead of
// a tud_task() round trip per packet (sdk-patches/08). Opt-in per transfer:
// only usb_np_itf.c uses it, for ART_CHUNK only; all other EP0 traffic is
// stock. 0 compiles usbd_control.c to the stock source. DEFAULT OFF until the
// hardware proof (yw8j.4).
#ifndef PL_USB_EP0_OUT_DIRECT
#define PL_USB_EP0_OUT_DIRECT 0
#endif

#ifdef __cplusplus
}
#endif

#endif // PICO_LINK_TUSB_CONFIG_H
