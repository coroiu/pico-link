// Pico Link firmware -- M3: TinyUSB composite descriptor callbacks.
//
// PROVENANCE: structure (device descriptor, config descriptor assembly,
// string descriptor callback) follows the pattern common to ALL of
// pico-sdk's vendored TinyUSB device examples (MIT) -- most directly
// lib/tinyusb/examples/device/cdc_uac2/src/usb_descriptors.c (MIT,
// Copyright 2020 Jerzy Kasenberg / 2022 Angel Molina) for the CDC+audio
// composite shape, with the speaker's own descriptor macro swapped for the
// adaptive, no-feedback-EP one from uac2_speaker_fb, trimmed per bead
// pico-link-ycm2.7.2 (see usb_descriptors.h's provenance note). The reset
// interface's serial-number-from-flash-ID trick is pico-sdk's own
// (stdio_usb_descriptors.c). No USBPods code.
//
// This file is the ONE thing this project's USB device topology is: audio
// control + audio streaming (speaker, adaptive, no feedback EP) + CDC
// (console) + vendor reset + HID + Config + Now Playing. See usb_descriptors.h for interface/string
// index layout.

#include <string.h>

#include "tusb.h"

#include "pico/binary_info.h"
#include "pico/stdio_usb/reset_interface.h"
#include "pico/unique_id.h"

#include "esp_updater.h"
#include "esp_updater_logic.h"
#include "uac_req_logic.h"
#include "usb_class.h"
#include "usb_descriptors.h"
#include "usb_presence.h"

//--------------------------------------------------------------------+
// Endpoint numbers
//--------------------------------------------------------------------+
// EP1 OUT carries audio data. Bead pico-link-ycm2.7.2: the feedback IN
// endpoint that used to share EP1's number (0x81) is gone -- no feedback EP
// at all, see usb_descriptors.h's macro doc comment. 0x81 stays unused
// rather than being renumbered onto something else, per the design's
// "do NOT renumber other EPs" instruction. EP2 IN is CDC's notification
// endpoint. EP3 is CDC's data OUT/IN pair.
#define EPNUM_AUDIO_OUT (0x01)
#define EPNUM_CDC_NOTIF (0x82)
#define EPNUM_CDC_OUT   (0x03)
#define EPNUM_CDC_IN    (0x83)
// HID consumer-control (media keys), interrupt IN only -- see bead
// pico-link-47z.1 / .planning/design/2026-09-02-media-keys.md.
#define EPNUM_HID_IN    (0x84)
// UAC2 feature-unit status interrupt endpoint (AC interface, not HID) --
// bead pico-link-2ue (VT4a). EP5 IN: the next free address after HID's EP4.
#define EPNUM_AUDIO_INT PL_EPNUM_AUDIO_INT
// Microphone isochronous IN -- bead pico-link-1q4u.5.
#define EPNUM_MIC_IN    (0x86)
_Static_assert(EPNUM_AUDIO_OUT == PL_UAC_SPEAKER_EP && EPNUM_MIC_IN == PL_UAC_MIC_EP,
    "uac_req_logic.h routes the UAC1 sample rate by these endpoint addresses");

//--------------------------------------------------------------------+
// Device Descriptor
//--------------------------------------------------------------------+
// VID kept as pico-sdk's own "Raspberry Pi" allocation (0x2E8A, same as the
// CDC-only M1b/M2 firmware) since RP2350 is Raspberry Pi silicon; PID
// changed from the CDC-only defaults (0x0009/0x000A) to 0x000C to mark this
// as the M3 composite topology -- see tools/usb-console/cdc_reader.py's
// DEFAULT_PID, updated to match.
#ifndef USBD_VID
#define USBD_VID (0x2E8A)
#endif
#ifndef USBD_PID
#define USBD_PID (0x000C)
#endif

// One body, two bcdDevice values: the UAC2 and UAC1 device descriptors differ
// in nothing else (bead pico-link-53wk).
#define PL_DEVICE_DESCRIPTOR(_bcd_device) { \
    .bLength = sizeof(tusb_desc_device_t), \
    .bDescriptorType = TUSB_DESC_DEVICE, \
    /* 0x0210: a host only asks GET_DESCRIPTOR(BOS) for bcdUSB >= 0x0201, and
     * BOS is how Windows discovers the MS OS 2.0 set (bead pico-link-ycm2.3). */ \
    .bcdUSB = 0x0210, \
    .bDeviceClass = TUSB_CLASS_MISC, \
    .bDeviceSubClass = MISC_SUBCLASS_COMMON, \
    .bDeviceProtocol = MISC_PROTOCOL_IAD, \
    .bMaxPacketSize0 = CFG_TUD_ENDPOINT0_SIZE, \
    .idVendor = USBD_VID, \
    .idProduct = USBD_PID, \
    .bcdDevice = (_bcd_device), \
    .iManufacturer = STRID_MANUFACTURER, \
    .iProduct = STRID_PRODUCT, \
    .iSerialNumber = STRID_SERIAL, \
    .bNumConfigurations = 1, \
}

// Version history of the base bcdDevice (kept from when there was one
// descriptor).
// Bumped 0x0100 -> 0x0101 for the HID interface addition (bead
// pico-link-47z.1), then 0x0101 -> 0x0102 for the Pico Link Config
// vendor interface (bead pico-link-ryw.12.5, design comment on
// pico-link-ryw.12: "bump bcdDevice ... so hosts drop cached
// descriptors"), then 0x0102 -> 0x0103 for the BOS/MS OS 2.0 addition
// (bead pico-link-ycm2.3, same reasoning: a cached pre-BOS devnode must
// not be reused), then 0x0103 -> 0x0104 for the Pico Link Now Playing
// interface 7 and its third MS OS 2.0 function subset (bead
// pico-link-24wp.19: Windows only re-reads MS OS 2.0 on a new bcdDevice,
// else WinUSB never binds iface 7 on a PC that saw the old descriptor),
// then 0x0104 -> 0x0105 for the adaptive/no-feedback-EP descriptor shape
// (bead pico-link-ycm2.7.2), then 0x0106 for builds that add the
// microphone function (bead pico-link-1q4u.5). PID deliberately NOT bumped -- see
// .planning/design/2026-09-02-media-keys.md section 2.5.
// UAC1 sets bit 7 (0x0185/0x0186): Windows keys its cached descriptors and
// driver choice on VID+PID+bcdDevice (design sec 7).
#if PL_USB_MIC
#define PL_BCD_DEVICE_UAC2 0x0106
#else
#define PL_BCD_DEVICE_UAC2 0x0105
#endif
#define PL_BCD_DEVICE_UAC1 (PL_BCD_DEVICE_UAC2 | 0x0080)

// Bead pico-link-f1rf.4/.16.3: "96 kHz offered" sets bit 6 on either class (UAC2+96 is
// 0x0146 with the mic, as the v0.19/v0.20 Hi-res class was; UAC1+96 is 0x01C6).
// Windows caches descriptors and the driver choice per VID+PID+bcdDevice, so a
// host that saw the 48 kHz set must not reuse it for the 388 B endpoint.
#define PL_BCD_DEVICE_HIRES (PL_BCD_DEVICE_UAC2 | 0x0040)
#define PL_BCD_DEVICE_UAC1_HIRES (PL_BCD_DEVICE_UAC1 | 0x0040)

static const tusb_desc_device_t usbd_desc_device_uac2 = PL_DEVICE_DESCRIPTOR(PL_BCD_DEVICE_UAC2);
#if PL_HIRES_USB
static const tusb_desc_device_t usbd_desc_device_hires = PL_DEVICE_DESCRIPTOR(PL_BCD_DEVICE_HIRES);
static const tusb_desc_device_t usbd_desc_device_uac1_hires = PL_DEVICE_DESCRIPTOR(PL_BCD_DEVICE_UAC1_HIRES);
#endif
static const tusb_desc_device_t usbd_desc_device_uac1 = PL_DEVICE_DESCRIPTOR(PL_BCD_DEVICE_UAC1);

// ESP32 updater mode (bead pico-link-zj1c.14): same VID/PID/serial so the
// browser's existing permission still names this device, but a different
// bcdDevice (Windows caches descriptors per VID/PID/bcdDevice) and ONE vendor
// interface: no CDC, audio or HID, so macOS attaches no kext and there is no
// tty. The web tells the modes apart by the interface list.
static const tusb_desc_device_t usbd_desc_device_updater = {
    .bLength = sizeof(tusb_desc_device_t),
    .bDescriptorType = TUSB_DESC_DEVICE,
    .bcdUSB = 0x0210,
    .bDeviceClass = TUSB_CLASS_UNSPECIFIED,
    .bDeviceSubClass = 0,
    .bDeviceProtocol = 0,
    .bMaxPacketSize0 = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor = USBD_VID,
    .idProduct = USBD_PID,
    .bcdDevice = 0x0200,
    .iManufacturer = STRID_MANUFACTURER,
    .iProduct = STRID_PRODUCT,
    .iSerialNumber = STRID_SERIAL,
    .bNumConfigurations = 1,
};

//--------------------------------------------------------------------+
// Hidden personality -- bead pico-link-dag6.1
//--------------------------------------------------------------------+
// Design: .planning/design/2026-12-16-usb-audio-hide-when-disconnected.md.
// Presented to the host while no headphones are connected (policy lands in
// dag6.3; this bead is the mechanism). Same VID/PID/serial so the browser's
// permission keeps naming this device; its OWN bcdDevice (Windows caches
// descriptors and the MS OS 2.0 set per VID+PID+bcdDevice) and its own MS OS
// 2.0 set (a WINUSB subset on 0/1 must never reach the presented config,
// where iface 0 is the audio function).
//
// Interfaces 0 and 1 are empty vendor placeholders so 2..7 keep their numbers
// (iface 4 is frozen, the web hardcodes 6); the mic's 8/9 are last and are
// simply dropped. It is independent of the USB audio class (UAC2 Standard,
// UAC1 Compatible, a future Hi-res): the hidden config carries no audio at all.
#define PL_USB_HIDDEN_BCD_DEVICE 0x0300

static const tusb_desc_device_t usbd_desc_device_hidden = {
    .bLength = sizeof(tusb_desc_device_t),
    .bDescriptorType = TUSB_DESC_DEVICE,
    .bcdUSB = 0x0210,
    .bDeviceClass = TUSB_CLASS_MISC,
    .bDeviceSubClass = MISC_SUBCLASS_COMMON,
    .bDeviceProtocol = MISC_PROTOCOL_IAD,
    .bMaxPacketSize0 = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor = USBD_VID,
    .idProduct = USBD_PID,
    .bcdDevice = PL_USB_HIDDEN_BCD_DEVICE,
    .iManufacturer = STRID_MANUFACTURER,
    .iProduct = STRID_PRODUCT,
    .iSerialNumber = STRID_SERIAL,
    .bNumConfigurations = 1,
};

const uint8_t *tud_descriptor_device_cb(void) {
    if (pl_esp_updater_active()) {
        return (const uint8_t *)&usbd_desc_device_updater;
    }
    if (pl_usb_presence_hidden()) {
        return (const uint8_t *)&usbd_desc_device_hidden;
    }
#if PL_HIRES_USB
    if (pl_usb_hires_offered()) {
        return (const uint8_t *)(pl_usb_uac_mode() == PL_UAC1 ? &usbd_desc_device_uac1_hires : &usbd_desc_device_hires);
    }
#endif
    return (const uint8_t *)(pl_usb_uac_mode() == PL_UAC1 ? &usbd_desc_device_uac1 : &usbd_desc_device_uac2);
}

//--------------------------------------------------------------------+
// Configuration Descriptor
//--------------------------------------------------------------------+
#define USBD_MAX_POWER_MA (250)

#if PL_USB_MIC
_Static_assert(PL_UAC1_MIC_DESC_LEN == 110, "UAC1 microphone function");
_Static_assert(CFG_TUD_AUDIO_FUNC_2_EP_IN_SZ_MAX == 34, "16 kHz mono 16-bit: (16 + 1) samples per 1 ms frame");
#define PL_USB_MIC_DESC_LEN_UAC2 TUD_AUDIO_MIC_ONE_CH_DESC_LEN
#define PL_USB_MIC_DESC_LEN_UAC1 PL_UAC1_MIC_DESC_LEN
#else
#define PL_USB_MIC_DESC_LEN_UAC2 0
#define PL_USB_MIC_DESC_LEN_UAC1 0
#endif

_Static_assert(PL_UAC1_SPEAKER_DESC_LEN == 121, "UAC1 speaker function");
_Static_assert(PL_UAC1_SPEAKER_DESC_LEN_96 == 124, "UAC1 speaker function, 96 kHz offered");

// The two configurations are the same bytes except for the audio functions:
// interface numbers, endpoint addresses and every non-audio interface are
// shared (bead pico-link-53wk, design sec 3 D3). Totals use the named
// constants, NOT CFG_TUD_AUDIO_FUNC_*_DESC_LEN (those are runtime values).
#define PL_USBD_DESC_LEN_COMMON (TUD_CONFIG_DESC_LEN \
    + TUD_CDC_DESC_LEN \
    + TUD_RPI_RESET_DESC_LEN \
    + TUD_HID_DESC_LEN \
    + TUD_PL_CONFIG_DESC_LEN \
    + TUD_PL_NP_DESC_LEN)
#define USBD_DESC_LEN_UAC2 (PL_USBD_DESC_LEN_COMMON \
    + TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESC_LEN + PL_USB_MIC_DESC_LEN_UAC2)
#define USBD_DESC_LEN_UAC1 (PL_USBD_DESC_LEN_COMMON \
    + PL_UAC1_SPEAKER_DESC_LEN + PL_USB_MIC_DESC_LEN_UAC1)
#define USBD_DESC_LEN_UAC1_96 (USBD_DESC_LEN_UAC1 + 3)

// HID consumer-control report descriptor -- single 16-bit usage field, no
// report ID (TinyUSB's stock consumer-control template). Covers play/pause
// (0x00CD), scan next (0x00B5) and scan previous (0x00B6), which is what
// T2/T3 (bead pico-link-47z.2/.3) will send. T1 sends nothing; this bead is
// descriptors/enumeration only.
static const uint8_t desc_hid_report[] = {
    TUD_HID_REPORT_DESC_CONSUMER()
};

// The non-audio interfaces, shared by both configurations. Block comments
// only: this is a macro body.
#define PL_USBD_CFG_COMMON \
    /* CDC: interface number, string index, EP notif addr & size, EP data out/in addr & size. */ \
    TUD_CDC_DESCRIPTOR(ITF_NUM_CDC, STRID_CDC, EPNUM_CDC_NOTIF, 8, EPNUM_CDC_OUT, EPNUM_CDC_IN, 64), \
    /* Driverless-reset vendor interface -- keeps `picotool reboot -f -u` \
     * working (see reset_interface.c, still linked via pico_enable_stdio_usb). \
     * FROZEN at ITF_NUM_RESET == 4. Nothing may be inserted between this \
     * entry and the HID entry below -- see usb_descriptors.h's comment on \
     * ITF_NUM_RESET for why. TUD_RPI_RESET_DESCRIPTOR's own expansion \
     * already ends in a trailing comma, so no comma is added here. */ \
    TUD_RPI_RESET_DESCRIPTOR(ITF_NUM_RESET, STRID_RESET) \
    /* HID consumer-control (media keys) -- after RESET, before CONFIG. \
     * Interface number, string index, protocol, report descriptor len, EP In addr, size, polling interval (ms). \
     * TUD_HID_DESCRIPTOR's own expansion ends in a trailing comma too. */ \
    TUD_HID_DESCRIPTOR(ITF_NUM_HID, STRID_HID, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report), EPNUM_HID_IN, 8, 10), \
    /* Pico Link Config -- bead pico-link-ryw.12.5: zero-endpoint vendor \
     * interface for host->device preset import (control transfers only, \
     * see usb_config_itf.h). Interfaces are append-only. */ \
    TUD_PL_CONFIG_DESCRIPTOR(ITF_NUM_CONFIG, STRID_CONFIG) \
    TUD_PL_NP_DESCRIPTOR(ITF_NUM_NOWPLAYING, STRID_NOWPLAYING)

// Sized by the initializer list, not by USBD_DESC_LEN_* directly: this way a
// mismatch between the macro arithmetic and what the TUD_*_DESCRIPTOR macros
// actually expand to is a compile-time array-size mismatch (via the
// _Static_assert below) instead of a silent implicit-zero-fill truncation
// that would only surface as a host-side enumeration failure.
//
// Endpoint max packet per class: the 48 kHz classes keep 196 (49 frames x 4 B,
// byte for byte what shipped); Hi-res is 388 (97 x 4, one frame over nominal,
// design 2026-12-15-ldac-96khz sec 2). NOT derived from the tusb_config
// MAX_SAMPLE_RATE, which sizes TinyUSB's buffers for the largest class built.
#define PL_UAC_EP_OUT_SZ_48K TUD_AUDIO_EP_SIZE(48000, CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX)
#define PL_UAC_EP_OUT_SZ_96K TUD_AUDIO_EP_SIZE(96000, CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX)
_Static_assert(PL_UAC_EP_OUT_SZ_48K == 196 && PL_UAC_EP_OUT_SZ_96K == 388, "endpoint packet sizes (design sec 2)");
_Static_assert(CFG_TUD_AUDIO_FUNC_1_EP_OUT_SZ_MAX >= PL_UAC_EP_OUT_SZ_48K, "TinyUSB endpoint buffer smaller than the 48 kHz packet");
#if PL_HIRES_USB
_Static_assert(CFG_TUD_AUDIO_FUNC_1_EP_OUT_SZ_MAX >= PL_UAC_EP_OUT_SZ_96K, "TinyUSB endpoint buffer smaller than the Hi-res packet");
#endif

// UAC2 (the main-branch descriptor, byte for byte; firmware/tests/golden/).
static const uint8_t usbd_desc_cfg_uac2[] = {
    // Config number, interface count, string index, total length, attribute, power in mA
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL, STRID_LANGID, USBD_DESC_LEN_UAC2, 0x00, USBD_MAX_POWER_MA),

    // Interface number, string index, bytes/sample, bits/sample, EP out, EP out size, AC interrupt EP
    // 16-bit stereo @ up to 48kHz: TUD_AUDIO_EP_SIZE rounds up for rate
    // variance so the endpoint can carry a burst without dropping frames.
    //
    // Bead pico-link-ycm2.7.2: no feedback endpoint, no feedback-format
    // byte-count question -- see usb_descriptors.h's macro doc comment for
    // why (the 3-byte/4-byte macOS-vs-Windows disagreement this used to
    // document disappears structurally once there is no feedback EP).
    TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESCRIPTOR(ITF_NUM_AUDIO_CONTROL, STRID_AUDIO,
        CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_RESOLUTION_RX,
        EPNUM_AUDIO_OUT, PL_UAC_EP_OUT_SZ_48K, EPNUM_AUDIO_INT),

    PL_USBD_CFG_COMMON

#if PL_USB_MIC
    // Microphone: its own IAD, 16 kHz mono 16-bit, async ISO IN.
    // Interface number, string index, bytes/sample, bits/sample, EP in, EP in size.
    TUD_AUDIO_MIC_ONE_CH_DESCRIPTOR(ITF_NUM_MIC_CONTROL, STRID_MIC, 2, 16, EPNUM_MIC_IN, CFG_TUD_AUDIO_FUNC_2_EP_IN_SZ_MAX),
#endif
};

_Static_assert(sizeof(usbd_desc_cfg_uac2) == USBD_DESC_LEN_UAC2,
    "usbd_desc_cfg_uac2's actual byte count does not match USBD_DESC_LEN_UAC2's macro arithmetic");

#if PL_HIRES_USB
// Hi-res (bead pico-link-f1rf.4): the UAC2 set with the 96 kHz endpoint. Same
// length and shape as usbd_desc_cfg_uac2; the one differing byte pair is the
// speaker endpoint's wMaxPacketSize (the single offered rate is the clock
// entity's RANGE answer, usb_audio.c). Mic, CDC, HID, vendor: unchanged. The
// hidden personality (usbd_desc_cfg_hidden) carries no audio and so serves
// every class, Hi-res included.
static const uint8_t usbd_desc_cfg_hires[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL, STRID_LANGID, USBD_DESC_LEN_UAC2, 0x00, USBD_MAX_POWER_MA),

    TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESCRIPTOR(ITF_NUM_AUDIO_CONTROL, STRID_AUDIO,
        CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_RESOLUTION_RX,
        EPNUM_AUDIO_OUT, PL_UAC_EP_OUT_SZ_96K, EPNUM_AUDIO_INT),

    PL_USBD_CFG_COMMON

#if PL_USB_MIC
    TUD_AUDIO_MIC_ONE_CH_DESCRIPTOR(ITF_NUM_MIC_CONTROL, STRID_MIC, 2, 16, EPNUM_MIC_IN, CFG_TUD_AUDIO_FUNC_2_EP_IN_SZ_MAX),
#endif
};

_Static_assert(sizeof(usbd_desc_cfg_hires) == USBD_DESC_LEN_UAC2, "Hi-res descriptor length");

// UAC1 with 96 kHz offered (bead pico-link-f1rf.16.3): the UAC1 set with two discrete
// rates in the Type I format, the CS ISO endpoint's sampling-frequency control bit and
// the 388 B speaker endpoint. The mic stays 16 kHz.
static const uint8_t usbd_desc_cfg_uac1_hires[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL, STRID_LANGID, USBD_DESC_LEN_UAC1_96, 0x00, USBD_MAX_POWER_MA),

    PL_UAC1_SPEAKER_DESCRIPTOR_96(ITF_NUM_AUDIO_CONTROL, STRID_AUDIO,
        CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_RESOLUTION_RX,
        EPNUM_AUDIO_OUT, PL_UAC_EP_OUT_SZ_96K, EPNUM_AUDIO_INT),

    PL_USBD_CFG_COMMON

#if PL_USB_MIC
    PL_UAC1_MIC_DESCRIPTOR(ITF_NUM_MIC_CONTROL, STRID_MIC, EPNUM_MIC_IN, CFG_TUD_AUDIO_FUNC_2_EP_IN_SZ_MAX),
#endif
};

_Static_assert(sizeof(usbd_desc_cfg_uac1_hires) == USBD_DESC_LEN_UAC1_96, "UAC1 96 kHz descriptor length");
#endif

// UAC1: same interfaces and endpoints, UAC1 audio functions (with the AC
// status interrupt endpoint, bead pico-link-53wk.9).
static const uint8_t usbd_desc_cfg_uac1[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL, STRID_LANGID, USBD_DESC_LEN_UAC1, 0x00, USBD_MAX_POWER_MA),

    PL_UAC1_SPEAKER_DESCRIPTOR(ITF_NUM_AUDIO_CONTROL, STRID_AUDIO,
        CFG_TUD_AUDIO_FUNC_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_RESOLUTION_RX,
        EPNUM_AUDIO_OUT, PL_UAC_EP_OUT_SZ_48K, EPNUM_AUDIO_INT),

    PL_USBD_CFG_COMMON

#if PL_USB_MIC
    PL_UAC1_MIC_DESCRIPTOR(ITF_NUM_MIC_CONTROL, STRID_MIC, EPNUM_MIC_IN, CFG_TUD_AUDIO_FUNC_2_EP_IN_SZ_MAX),
#endif
};

_Static_assert(sizeof(usbd_desc_cfg_uac1) == USBD_DESC_LEN_UAC1,
    "usbd_desc_cfg_uac1's actual byte count does not match USBD_DESC_LEN_UAC1's macro arithmetic");

// Updater mode's one-interface configuration (see usbd_desc_device_updater).
#define PL_UPD_DESC_LEN (TUD_CONFIG_DESC_LEN + 9)
static const uint8_t usbd_desc_cfg_updater[] = {
    TUD_CONFIG_DESCRIPTOR(1, 1, STRID_LANGID, PL_UPD_DESC_LEN, 0x00, 100),
    9, TUSB_DESC_INTERFACE, PL_ESP_UPD_ITF, 0, 0, TUSB_CLASS_VENDOR_SPECIFIC,
    PL_ESP_UPD_INTERFACE_SUBCLASS, PL_ESP_UPD_INTERFACE_PROTOCOL, 0,
};
_Static_assert(sizeof(usbd_desc_cfg_updater) == PL_UPD_DESC_LEN, "updater configuration length");

#define PL_HIDDEN_NUM_ITF (ITF_NUM_NOWPLAYING + 1) // 0..7: mic ifaces (8/9) dropped
#define PL_HIDDEN_DESC_LEN (PL_USBD_DESC_LEN_COMMON + 2 * TUD_PL_PLACEHOLDER_DESC_LEN)

// Same non-audio interfaces as both presented configurations (PL_USBD_CFG_COMMON),
// with the audio function replaced by two placeholders and the mic dropped. The
// result is class-independent: identical under UAC2 Standard and UAC1 Compatible.
static const uint8_t usbd_desc_cfg_hidden[] = {
    TUD_CONFIG_DESCRIPTOR(1, PL_HIDDEN_NUM_ITF, STRID_LANGID, PL_HIDDEN_DESC_LEN, 0x00, USBD_MAX_POWER_MA),
    TUD_PL_PLACEHOLDER_DESCRIPTOR(PL_HIDDEN_PLACEHOLDER_ITF_0)
    TUD_PL_PLACEHOLDER_DESCRIPTOR(PL_HIDDEN_PLACEHOLDER_ITF_1)
    PL_USBD_CFG_COMMON
};
_Static_assert(sizeof(usbd_desc_cfg_hidden) == PL_HIDDEN_DESC_LEN, "hidden configuration length");
_Static_assert(ITF_NUM_AUDIO_STREAMING == 1 && ITF_NUM_CDC == 2 && PL_HIDDEN_PLACEHOLDER_ITF_0 == 0 && PL_HIDDEN_PLACEHOLDER_ITF_1 == 1,
    "the placeholders must occupy exactly the audio interfaces' numbers");

const uint8_t *tud_descriptor_configuration_cb(uint8_t index) {
    (void)index;
    if (pl_esp_updater_active()) {
        return usbd_desc_cfg_updater;
    }
    if (pl_usb_presence_hidden()) {
        return usbd_desc_cfg_hidden;
    }
#if PL_HIRES_USB
    if (pl_usb_hires_offered()) {
        return pl_usb_uac_mode() == PL_UAC1 ? usbd_desc_cfg_uac1_hires : usbd_desc_cfg_hires;
    }
#endif
    return pl_usb_uac_mode() == PL_UAC1 ? usbd_desc_cfg_uac1 : usbd_desc_cfg_uac2;
}

//--------------------------------------------------------------------+
// BOS Descriptor + MS OS 2.0 descriptor set -- bead pico-link-ycm2.3
//--------------------------------------------------------------------+
// DESIGN (comment on pico-link-ycm2, section 1, "Windows WebUSB (step 3)"):
// Windows never asks for MS OS 2.0 without a BOS descriptor advertising the
// MS OS 2.0 platform capability; without it iface 4 (reset) and iface 6
// (Pico Link Config, the web companion's target) enumerate driverless on
// Windows and the web companion cannot claim iface 6 via WebUSB. No WebUSB
// platform capability is exposed -- Chrome does not need it to open a
// device (landing-page URL only, no longer surfaced by Chrome), and adding
// one would need a GET_URL vendor-code handler for zero function.
//
// PROVENANCE: byte-for-byte shape follows TinyUSB's own
// examples/device/webusb_serial/src/usb_descriptors.c (MIT, Copyright 2019
// Ha Thach) -- one configuration subset, but TWO function subsets instead
// of its one (we have two control-only vendor interfaces that want WinUSB,
// iface 4 and iface 6, not one), each with its own WINUSB compatible ID and
// its own fresh DeviceInterfaceGUIDs registry property (type REG_MULTI_SZ,
// double-NUL terminated).
//
// This vendor code (0x01) is used ONLY for the MS OS 2.0 descriptor-set
// request below -- it lives in the VENDOR bmRequestType namespace, which
// usb_reset.c and usb_config_itf.c both deliberately avoid (they dispatch
// on type==CLASS so a genuine VENDOR request never reaches them; see their
// own provenance notes), so there is no collision.
#define PL_MS_VENDOR_CODE 0x01

#define PL_MS_OS_20_COMPATID_LEN      0x0014 // header(4) + "WINUSB"(8) + sub-compatible(8)
#define PL_MS_OS_20_REGPROP_LEN       0x0084 // header(8) + name "DeviceInterfaceGUIDs\0"(42) + datalen(2) + data(80)
#define PL_MS_OS_20_FUNC_SUBSET_LEN   (0x0008 + PL_MS_OS_20_COMPATID_LEN + PL_MS_OS_20_REGPROP_LEN) // 160
#define PL_MS_OS_20_CONFIG_SUBSET_LEN (0x0008 + 3 * PL_MS_OS_20_FUNC_SUBSET_LEN) // 488
#define PL_MS_OS_20_DESC_LEN          (0x000A + PL_MS_OS_20_CONFIG_SUBSET_LEN)   // 498

// DeviceInterfaceGUIDs property data (UTF-16LE "{GUID}", double-NUL
// terminated) per WinUSB-bearing interface. Each interface publishes its OWN
// GUID; the presented set and the hidden set (bead pico-link-dag6.1) share the
// same GUID for the same interface.
#define PL_GUID_CONFIG \
    '{', 0x00, '8', 0x00, '1', 0x00, 'B', 0x00, '8', 0x00, '0', 0x00, '1', 0x00, 'B', 0x00, 'B', 0x00, '-', 0x00, \
    '2', 0x00, 'E', 0x00, 'B', 0x00, '2', 0x00, '-', 0x00, '4', 0x00, '6', 0x00, 'D', 0x00, '9', 0x00, '-', 0x00, \
    'A', 0x00, '5', 0x00, 'A', 0x00, 'D', 0x00, '-', 0x00, 'F', 0x00, 'E', 0x00, '8', 0x00, '5', 0x00, '4', 0x00, \
    '3', 0x00, '4', 0x00, '9', 0x00, '6', 0x00, '9', 0x00, '1', 0x00, 'B', 0x00, '}', 0x00, 0x00, 0x00, 0x00, 0x00
#define PL_GUID_RESET \
    '{', 0x00, '3', 0x00, 'A', 0x00, '8', 0x00, 'D', 0x00, '1', 0x00, 'E', 0x00, '9', 0x00, '3', 0x00, '-', 0x00, \
    '1', 0x00, 'D', 0x00, 'A', 0x00, '5', 0x00, '-', 0x00, '4', 0x00, 'E', 0x00, 'A', 0x00, 'B', 0x00, '-', 0x00, \
    '8', 0x00, '8', 0x00, 'D', 0x00, '4', 0x00, '-', 0x00, '9', 0x00, '5', 0x00, '1', 0x00, '7', 0x00, '1', 0x00, \
    '9', 0x00, '1', 0x00, 'C', 0x00, 'E', 0x00, '6', 0x00, 'D', 0x00, '4', 0x00, '}', 0x00, 0x00, 0x00, 0x00, 0x00
#define PL_GUID_NP \
    '{', 0x00, '5', 0x00, 'C', 0x00, '2', 0x00, 'F', 0x00, '7', 0x00, 'A', 0x00, '4', 0x00, 'E', 0x00, '-', 0x00, \
    '9', 0x00, 'B', 0x00, '3', 0x00, '1', 0x00, '-', 0x00, '4', 0x00, 'D', 0x00, '8', 0x00, 'A', 0x00, '-', 0x00, \
    'B', 0x00, '6', 0x00, '0', 0x00, 'E', 0x00, '-', 0x00, '2', 0x00, 'A', 0x00, '7', 0x00, 'F', 0x00, '1', 0x00, \
    'C', 0x00, '8', 0x00, '3', 0x00, 'D', 0x00, '4', 0x00, 'E', 0x00, '9', 0x00, '}', 0x00, 0x00, 0x00, 0x00, 0x00
#define PL_GUID_PLACEHOLDER0 \
    '{', 0x00, 'A', 0x00, '4', 0x00, 'E', 0x00, '6', 0x00, 'B', 0x00, '1', 0x00, 'C', 0x00, '8', 0x00, '-', \
    0x00, '5', 0x00, 'D', 0x00, '2', 0x00, '7', 0x00, '-', 0x00, '4', 0x00, 'B', 0x00, '9', 0x00, '0', 0x00, \
    '-', 0x00, '8', 0x00, 'F', 0x00, '1', 0x00, '3', 0x00, '-', 0x00, '7', 0x00, 'C', 0x00, '2', 0x00, '9', \
    0x00, 'E', 0x00, '0', 0x00, 'D', 0x00, '6', 0x00, 'A', 0x00, '3', 0x00, '5', 0x00, '8', 0x00, '}', 0x00, \
    0x00, 0x00, 0x00, 0x00
#define PL_GUID_PLACEHOLDER1 \
    '{', 0x00, 'E', 0x00, '1', 0x00, '9', 0x00, 'D', 0x00, '3', 0x00, 'F', 0x00, '7', 0x00, '2', 0x00, '-', \
    0x00, '6', 0x00, 'B', 0x00, '8', 0x00, '4', 0x00, '-', 0x00, '4', 0x00, 'C', 0x00, '5', 0x00, 'A', 0x00, \
    '-', 0x00, 'A', 0x00, '0', 0x00, 'D', 0x00, '7', 0x00, '-', 0x00, '3', 0x00, 'B', 0x00, '5', 0x00, '8', \
    0x00, 'C', 0x00, '2', 0x00, 'F', 0x00, '9', 0x00, '1', 0x00, 'E', 0x00, '6', 0x00, '4', 0x00, '}', 0x00, \
    0x00, 0x00, 0x00, 0x00

// Sized by the initializer list (same discipline as the configuration arrays above):
// a mismatch between this macro arithmetic and the literal byte sequence
// below is a compile-time array-size mismatch via the _Static_assert, not
// a silent truncation that only shows up as Windows rejecting the set.
static const uint8_t desc_ms_os_20[] = {
    // Set header: length, type, dwWindowsVersion, total length of the set
    U16_TO_U8S_LE(0x000A), U16_TO_U8S_LE(MS_OS_20_SET_HEADER_DESCRIPTOR),
    U32_TO_U8S_LE(0x06030000), U16_TO_U8S_LE(PL_MS_OS_20_DESC_LEN),

    // Configuration subset header: length, type, configuration INDEX
    // (despite the field's name -- we have one configuration, index 0),
    // reserved, subset length (everything after this header)
    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_CONFIGURATION),
    0x00, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_CONFIG_SUBSET_LEN),

    // --- Function subset: ITF_NUM_CONFIG (iface 6, "Pico Link Config" --
    // the web companion's WebUSB/WinUSB target) ---
    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_FUNCTION),
    ITF_NUM_CONFIG, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_FUNC_SUBSET_LEN),
    // Compatible ID descriptor: length, type, compatible ID, sub-compatible ID
    U16_TO_U8S_LE(PL_MS_OS_20_COMPATID_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_COMPATBLE_ID),
    'W', 'I', 'N', 'U', 'S', 'B', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    // Registry property descriptor: length, type, wPropertyDataType
    // (0x0007 == REG_MULTI_SZ), wPropertyNameLength + PropertyName
    // "DeviceInterfaceGUIDs\0" (UTF-16LE)
    U16_TO_U8S_LE(PL_MS_OS_20_REGPROP_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_REG_PROPERTY),
    U16_TO_U8S_LE(0x0007), U16_TO_U8S_LE(0x002A),
    'D', 0x00, 'e', 0x00, 'v', 0x00, 'i', 0x00, 'c', 0x00, 'e', 0x00, 'I', 0x00, 'n', 0x00, 't', 0x00, 'e', 0x00,
    'r', 0x00, 'f', 0x00, 'a', 0x00, 'c', 0x00, 'e', 0x00, 'G', 0x00, 'U', 0x00, 'I', 0x00, 'D', 0x00, 's', 0x00, 0x00, 0x00,
    // wPropertyDataLength + PropertyData: "{GUID}" (UTF-16LE), double-NUL
    // terminated (REG_MULTI_SZ). Freshly generated for this interface --
    // see this file's module header.
    U16_TO_U8S_LE(0x0050),
    PL_GUID_CONFIG,

    // --- Function subset: ITF_NUM_RESET (iface 4, driverless-reset --
    // recommended target for picotool/pyusb tools on Windows per the
    // design) ---
    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_FUNCTION),
    ITF_NUM_RESET, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_FUNC_SUBSET_LEN),
    U16_TO_U8S_LE(PL_MS_OS_20_COMPATID_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_COMPATBLE_ID),
    'W', 'I', 'N', 'U', 'S', 'B', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    U16_TO_U8S_LE(PL_MS_OS_20_REGPROP_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_REG_PROPERTY),
    U16_TO_U8S_LE(0x0007), U16_TO_U8S_LE(0x002A),
    'D', 0x00, 'e', 0x00, 'v', 0x00, 'i', 0x00, 'c', 0x00, 'e', 0x00, 'I', 0x00, 'n', 0x00, 't', 0x00, 'e', 0x00,
    'r', 0x00, 'f', 0x00, 'a', 0x00, 'c', 0x00, 'e', 0x00, 'G', 0x00, 'U', 0x00, 'I', 0x00, 'D', 0x00, 's', 0x00, 0x00, 0x00,
    U16_TO_U8S_LE(0x0050),
    // A DIFFERENT GUID from iface 6's above -- each WinUSB-bearing
    // interface must publish its own DeviceInterfaceGUIDs value.
    PL_GUID_RESET,

    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_FUNCTION),
    ITF_NUM_NOWPLAYING, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_FUNC_SUBSET_LEN),
    U16_TO_U8S_LE(PL_MS_OS_20_COMPATID_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_COMPATBLE_ID),
    'W', 'I', 'N', 'U', 'S', 'B', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    U16_TO_U8S_LE(PL_MS_OS_20_REGPROP_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_REG_PROPERTY),
    U16_TO_U8S_LE(0x0007), U16_TO_U8S_LE(0x002A),
    'D', 0x00, 'e', 0x00, 'v', 0x00, 'i', 0x00, 'c', 0x00, 'e', 0x00, 'I', 0x00, 'n', 0x00, 't', 0x00, 'e', 0x00,
    'r', 0x00, 'f', 0x00, 'a', 0x00, 'c', 0x00, 'e', 0x00, 'G', 0x00, 'U', 0x00, 'I', 0x00, 'D', 0x00, 's', 0x00, 0x00, 0x00,
    U16_TO_U8S_LE(0x0050),
    PL_GUID_NP,
};

_Static_assert(sizeof(desc_ms_os_20) == PL_MS_OS_20_DESC_LEN,
    "desc_ms_os_20's actual byte count does not match PL_MS_OS_20_DESC_LEN's macro arithmetic");

// USB 2.0 Extension Device Capability (bLength, bDescriptorType,
// bDevCapabilityType, bmAttributes[4]) -- explicit no-LPM (bmAttributes=0),
// expected whenever bcdUSB >= 0x0201 (there is no TUD_BOS_* template for
// this one, unlike WebUSB/MS-OS-2.0, so it is hand-written per the USB 2.0
// spec sec. 9.6.2.1 / Link Power Management ECN).
#define PL_BOS_USB2_EXT_LEN 7

#define USBD_BOS_TOTAL_LEN (TUD_BOS_DESC_LEN + PL_BOS_USB2_EXT_LEN + TUD_BOS_MICROSOFT_OS_DESC_LEN)

static const uint8_t desc_bos[] = {
    // Total length, number of device capabilities
    TUD_BOS_DESCRIPTOR(USBD_BOS_TOTAL_LEN, 2),

    // USB 2.0 Extension Capability -- bmAttributes = 0 (no LPM)
    PL_BOS_USB2_EXT_LEN, TUSB_DESC_DEVICE_CAPABILITY, DEVICE_CAPABILITY_USB20_EXTENSION, 0x00, 0x00, 0x00, 0x00,

    // Microsoft OS 2.0 Platform Capability: descriptor-set total length, vendor code
    TUD_BOS_MS_OS_20_DESCRIPTOR(PL_MS_OS_20_DESC_LEN, PL_MS_VENDOR_CODE),
};

_Static_assert(sizeof(desc_bos) == USBD_BOS_TOTAL_LEN,
    "desc_bos's actual byte count does not match USBD_BOS_TOTAL_LEN's macro arithmetic");

// Updater mode: the same BOS shape, whose MS OS 2.0 set binds WinUSB to the one
// interface (its own fresh GUID).
#define PL_MS_OS_20_UPD_CONFIG_SUBSET_LEN (0x0008 + PL_MS_OS_20_FUNC_SUBSET_LEN)
#define PL_MS_OS_20_UPD_DESC_LEN          (0x000A + PL_MS_OS_20_UPD_CONFIG_SUBSET_LEN)

static const uint8_t desc_ms_os_20_updater[] = {
    U16_TO_U8S_LE(0x000A), U16_TO_U8S_LE(MS_OS_20_SET_HEADER_DESCRIPTOR),
    U32_TO_U8S_LE(0x06030000), U16_TO_U8S_LE(PL_MS_OS_20_UPD_DESC_LEN),
    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_CONFIGURATION),
    0x00, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_UPD_CONFIG_SUBSET_LEN),

    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_FUNCTION),
    PL_ESP_UPD_ITF, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_FUNC_SUBSET_LEN),
    U16_TO_U8S_LE(PL_MS_OS_20_COMPATID_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_COMPATBLE_ID),
    'W', 'I', 'N', 'U', 'S', 'B', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    U16_TO_U8S_LE(PL_MS_OS_20_REGPROP_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_REG_PROPERTY),
    U16_TO_U8S_LE(0x0007), U16_TO_U8S_LE(0x002A),
    'D', 0x00, 'e', 0x00, 'v', 0x00, 'i', 0x00, 'c', 0x00, 'e', 0x00, 'I', 0x00, 'n', 0x00, 't', 0x00, 'e', 0x00,
    'r', 0x00, 'f', 0x00, 'a', 0x00, 'c', 0x00, 'e', 0x00, 'G', 0x00, 'U', 0x00, 'I', 0x00, 'D', 0x00, 's', 0x00, 0x00, 0x00,
    U16_TO_U8S_LE(0x0050),
    // {7D1E5B02-4C3A-4F8E-9A61-C0B2D8E3F5A7}: distinct from every GUID above.
    '{', 0x00, '7', 0x00, 'D', 0x00, '1', 0x00, 'E', 0x00, '5', 0x00, 'B', 0x00, '0', 0x00, '2', 0x00, '-', 0x00,
    '4', 0x00, 'C', 0x00, '3', 0x00, 'A', 0x00, '-', 0x00, '4', 0x00, 'F', 0x00, '8', 0x00, 'E', 0x00, '-', 0x00,
    '9', 0x00, 'A', 0x00, '6', 0x00, '1', 0x00, '-', 0x00, 'C', 0x00, '0', 0x00, 'B', 0x00, '2', 0x00, 'D', 0x00,
    '8', 0x00, 'E', 0x00, '3', 0x00, 'F', 0x00, '5', 0x00, 'A', 0x00, '7', 0x00, '}', 0x00, 0x00, 0x00, 0x00, 0x00,
};
_Static_assert(sizeof(desc_ms_os_20_updater) == PL_MS_OS_20_UPD_DESC_LEN,
    "desc_ms_os_20_updater's actual byte count does not match its macro arithmetic");

#define PL_BOS_UPD_TOTAL_LEN (TUD_BOS_DESC_LEN + PL_BOS_USB2_EXT_LEN + TUD_BOS_MICROSOFT_OS_DESC_LEN)
static const uint8_t desc_bos_updater[] = {
    TUD_BOS_DESCRIPTOR(PL_BOS_UPD_TOTAL_LEN, 2),
    PL_BOS_USB2_EXT_LEN, TUSB_DESC_DEVICE_CAPABILITY, DEVICE_CAPABILITY_USB20_EXTENSION, 0x00, 0x00, 0x00, 0x00,
    TUD_BOS_MS_OS_20_DESCRIPTOR(PL_MS_OS_20_UPD_DESC_LEN, PL_MS_VENDOR_CODE),
};
_Static_assert(sizeof(desc_bos_updater) == PL_BOS_UPD_TOTAL_LEN, "updater BOS length");

// One function subset (WINUSB + its own GUID) for interface _itf.
#define PL_MS_FUNC_SUBSET(_itf, _guid) \
    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_FUNCTION), \
    _itf, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_FUNC_SUBSET_LEN), \
    U16_TO_U8S_LE(PL_MS_OS_20_COMPATID_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_COMPATBLE_ID), \
    'W', 'I', 'N', 'U', 'S', 'B', 0x00, 0x00, \
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, \
    U16_TO_U8S_LE(PL_MS_OS_20_REGPROP_LEN), U16_TO_U8S_LE(MS_OS_20_FEATURE_REG_PROPERTY), \
    U16_TO_U8S_LE(0x0007), U16_TO_U8S_LE(0x002A), \
    'D', 0x00, 'e', 0x00, 'v', 0x00, 'i', 0x00, 'c', 0x00, 'e', 0x00, 'I', 0x00, 'n', 0x00, 't', 0x00, 'e', 0x00, \
    'r', 0x00, 'f', 0x00, 'a', 0x00, 'c', 0x00, 'e', 0x00, 'G', 0x00, 'U', 0x00, 'I', 0x00, 'D', 0x00, 's', 0x00, 0x00, 0x00, \
    U16_TO_U8S_LE(0x0050), \
    _guid

#define PL_MS_OS_20_HIDDEN_CONFIG_SUBSET_LEN (0x0008 + 5 * PL_MS_OS_20_FUNC_SUBSET_LEN)
#define PL_MS_OS_20_HIDDEN_DESC_LEN          (0x000A + PL_MS_OS_20_HIDDEN_CONFIG_SUBSET_LEN)

static const uint8_t desc_ms_os_20_hidden[] = {
    U16_TO_U8S_LE(0x000A), U16_TO_U8S_LE(MS_OS_20_SET_HEADER_DESCRIPTOR),
    U32_TO_U8S_LE(0x06030000), U16_TO_U8S_LE(PL_MS_OS_20_HIDDEN_DESC_LEN),
    U16_TO_U8S_LE(0x0008), U16_TO_U8S_LE(MS_OS_20_SUBSET_HEADER_CONFIGURATION),
    0x00, 0x00, U16_TO_U8S_LE(PL_MS_OS_20_HIDDEN_CONFIG_SUBSET_LEN),
    // Placeholders bind WinUSB silently instead of showing "Other devices".
    PL_MS_FUNC_SUBSET(PL_HIDDEN_PLACEHOLDER_ITF_0, PL_GUID_PLACEHOLDER0),
    PL_MS_FUNC_SUBSET(PL_HIDDEN_PLACEHOLDER_ITF_1, PL_GUID_PLACEHOLDER1),
    PL_MS_FUNC_SUBSET(ITF_NUM_RESET, PL_GUID_RESET),
    PL_MS_FUNC_SUBSET(ITF_NUM_CONFIG, PL_GUID_CONFIG),
    PL_MS_FUNC_SUBSET(ITF_NUM_NOWPLAYING, PL_GUID_NP),
};
_Static_assert(sizeof(desc_ms_os_20_hidden) == PL_MS_OS_20_HIDDEN_DESC_LEN,
    "desc_ms_os_20_hidden's actual byte count does not match its macro arithmetic");

#define PL_BOS_HIDDEN_TOTAL_LEN (TUD_BOS_DESC_LEN + PL_BOS_USB2_EXT_LEN + TUD_BOS_MICROSOFT_OS_DESC_LEN)
static const uint8_t desc_bos_hidden[] = {
    TUD_BOS_DESCRIPTOR(PL_BOS_HIDDEN_TOTAL_LEN, 2),
    PL_BOS_USB2_EXT_LEN, TUSB_DESC_DEVICE_CAPABILITY, DEVICE_CAPABILITY_USB20_EXTENSION, 0x00, 0x00, 0x00, 0x00,
    TUD_BOS_MS_OS_20_DESCRIPTOR(PL_MS_OS_20_HIDDEN_DESC_LEN, PL_MS_VENDOR_CODE),
};
_Static_assert(sizeof(desc_bos_hidden) == PL_BOS_HIDDEN_TOTAL_LEN, "hidden BOS length");

const uint8_t *tud_descriptor_bos_cb(void) {
    if (pl_esp_updater_active()) {
        return desc_bos_updater;
    }
    return pl_usb_presence_hidden() ? desc_bos_hidden : desc_bos;
}

// Strong tud_vendor_control_xfer_cb -- CFG_TUD_VENDOR stays 0 (tusb_config.h);
// this is reached via usbd.c's process_control_request, which routes EVERY
// bmRequestType.type==VENDOR control request here regardless of CFG_TUD_VENDOR
// (that macro only gates the bulk vendor class driver, not this callback).
// The only VENDOR request this device understands is the MS OS 2.0
// descriptor-set read (bRequest == PL_MS_VENDOR_CODE, wIndex == 7, the fixed
// index the MS OS 2.0 spec reserves for this request); everything else
// stalls. usb_reset.c (iface 4) and usb_config_itf.c (iface 6) both dispatch
// on bmRequestType.type == CLASS, never VENDOR, so there is no collision
// with their existing requests.
bool tud_vendor_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const *request) {
    if (stage != CONTROL_STAGE_SETUP) {
        return true;
    }

    if (request->bmRequestType_bit.type != TUSB_REQ_TYPE_VENDOR) {
        return false;
    }

    if (request->bRequest == PL_MS_VENDOR_CODE && request->wIndex == 0x0007) {
        if (pl_esp_updater_active()) {
            return tud_control_xfer(rhport, request, (void *)(uintptr_t)desc_ms_os_20_updater, PL_MS_OS_20_UPD_DESC_LEN);
        }
        if (pl_usb_presence_hidden()) {
            return tud_control_xfer(rhport, request, (void *)(uintptr_t)desc_ms_os_20_hidden, PL_MS_OS_20_HIDDEN_DESC_LEN);
        }
        return tud_control_xfer(rhport, request, (void *)(uintptr_t)desc_ms_os_20, PL_MS_OS_20_DESC_LEN);
    }

    return false;
}

//--------------------------------------------------------------------+
// String Descriptors
//--------------------------------------------------------------------+
static char usbd_serial_str[PICO_UNIQUE_BOARD_ID_SIZE_BYTES * 2 + 1];

static const char *const usbd_desc_str[STRID_COUNT] = {
    [STRID_MANUFACTURER] = "Pico Link",
    [STRID_PRODUCT] = "Pico Link Audio Dongle",
    [STRID_SERIAL] = usbd_serial_str,
    [STRID_AUDIO] = "Pico Link Speaker",
    [STRID_CDC] = "Pico Link Console",
    [STRID_RESET] = "Reset",
    [STRID_HID] = "Pico Link Media Keys",
    [STRID_CONFIG] = "Pico Link Config",
    [STRID_NOWPLAYING] = "Pico Link Now Playing",
    [STRID_MIC] = "Pico Link Mic",
};

const uint16_t *tud_descriptor_string_cb(uint8_t index, uint16_t langid) {
    (void)langid;

#define USBD_DESC_STR_MAX (32)
    static uint16_t desc_str[USBD_DESC_STR_MAX];

    if (!usbd_serial_str[0]) {
        pico_get_unique_board_id_string(usbd_serial_str, sizeof(usbd_serial_str));
    }

    uint8_t len;
    if (index == STRID_LANGID) {
        desc_str[1] = 0x0409; // English
        len = 1;
    } else {
        if (index >= STRID_COUNT || usbd_desc_str[index] == NULL) {
            return NULL;
        }
        const char *str = usbd_desc_str[index];
        if (index == STRID_PRODUCT && pl_esp_updater_active()) {
            str = "Pico Link ESP Updater";
        }
        for (len = 0; len < USBD_DESC_STR_MAX - 1 && str[len]; ++len) {
            desc_str[1 + len] = (uint16_t)str[len];
        }
    }

    desc_str[0] = (uint16_t)((TUSB_DESC_STRING << 8) | (2 * len + 2));
    return desc_str;
}

//--------------------------------------------------------------------+
// HID class callbacks
//--------------------------------------------------------------------+
// T1 (bead pico-link-47z.1) only: descriptors and enumeration. No reports
// are ever sent from this bead -- that is T2/T3 (media_keys.c and the
// AVRCP passthrough handler).

uint8_t const *tud_hid_descriptor_report_cb(uint8_t instance) {
    (void)instance;
    return desc_hid_report;
}

// Host GET_REPORT (e.g. polling current key state): we are output-only, so
// report nothing.
uint16_t tud_hid_get_report_cb(uint8_t instance, uint8_t report_id, hid_report_type_t report_type,
                                uint8_t *buffer, uint16_t reqlen) {
    (void)instance;
    (void)report_id;
    (void)report_type;
    (void)buffer;
    (void)reqlen;
    return 0;
}

// Host SET_REPORT (e.g. output/feature reports): consumer control has none
// we accept; no-op.
void tud_hid_set_report_cb(uint8_t instance, uint8_t report_id, hid_report_type_t report_type,
                            uint8_t const *buffer, uint16_t bufsize) {
    (void)instance;
    (void)report_id;
    (void)report_type;
    (void)buffer;
    (void)bufsize;
}
