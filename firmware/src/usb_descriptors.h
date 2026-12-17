// Pico Link firmware -- M3: TinyUSB composite descriptor (CDC console + UAC2
// speaker, adaptive, no feedback EP + pico-sdk's driverless-reset vendor
// interface).
//
// PROVENANCE: this file combines pieces derived from THREE MIT/BSD-3-Clause
// pico-sdk / TinyUSB sources (all already vendored in this tree, see
// $PICO_SDK_PATH/lib/tinyusb -- nothing GPL, nothing from USBPods):
//
//   1. The UAC2_ENTITY_*, TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESC_LEN and
//      TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESCRIPTOR() macros are derived
//      from lib/tinyusb/examples/device/uac2_speaker_fb/src/usb_descriptors.h
//      (MIT, Copyright 2023 HiFiPhile), originally the ASYNC-mode,
//      explicit-feedback-endpoint speaker -- the one place this bead flagged
//      as having a high floor for getting subtly wrong, so it was copied
//      rather than reinvented. Trimmed to speaker-only, single fixed PCM
//      format (no mic path, no multi-format switching -- M3's scope
//      boundary is enumeration and a clean stream, not format negotiation).
//      Bead pico-link-ycm2.7.2 (design comment on pico-link-ycm2.7) then
//      dropped the feedback endpoint entirely and switched the ISO OUT
//      endpoint attribute ASYNCHRONOUS -> ADAPTIVE: no feedback endpoint
//      means no feedback-format byte-count disagreement between hosts
//      (sec 1/4 of that design).
//   2. TUD_RPI_RESET_DESC_LEN and TUD_RPI_RESET_DESCRIPTOR() are derived
//      from pico-sdk's own
//      src/rp2_common/pico_stdio_usb/stdio_usb_descriptors.c (MIT,
//      Copyright 2020 Raspberry Pi (Trading) Ltd / Damien P. George). That
//      file's own descriptor generation is compiled OUT once this project
//      links `tinyusb_device` (LIB_TINYUSB_DEVICE=1, see CMakeLists.txt) --
//      the interface bytes are reproduced here so `picotool reboot -f -u`
//      keeps working against a descriptor WE now own. The vendor class
//      driver itself (reset_interface.c, registered via
//      usbd_app_driver_get_cb) is untouched pico-sdk code, still linked in
//      by pico_enable_stdio_usb -- only its descriptor bytes are
//      reproduced here.
//   3. CDC's own descriptor comes from TinyUSB's own TUD_CDC_DESCRIPTOR()
//      macro (tusb.h) -- no local reproduction needed, it is a stable
//      public macro.
//
// Endpoint map (see usb_descriptors.c for the numeric assignment): EP1 OUT
// carries audio data. Bead pico-link-ycm2.7.2 removed the feedback IN
// endpoint that used to share EP1's number (0x81 stays unused, not
// renumbered onto anything else). EP2 IN is CDC's notification endpoint;
// EP3 is CDC's data OUT/IN pair. The vendor reset interface has no
// endpoints (control-transfer only). EP4 IN is HID, EP5 IN the audio status
// interrupt, EP6 IN the microphone's isochronous data (PL_USB_MIC only).

#ifndef PICO_LINK_USB_DESCRIPTORS_H
#define PICO_LINK_USB_DESCRIPTORS_H

#include "uac1_status_logic.h"

// 1 = enumerate the USB microphone (second UAC2 function). Set per board by
// CMakeLists.txt.
#ifndef PL_USB_MIC
#define PL_USB_MIC 0
#endif

// The AC status interrupt IN endpoint, both classes.
#define PL_EPNUM_AUDIO_INT 0x85

// Unit numbers are arbitrarily selected, matching the upstream example.
#define UAC2_ENTITY_CLOCK           0x04
#define UAC2_ENTITY_INPUT_TERMINAL  0x01
#define UAC2_ENTITY_FEATURE_UNIT    0x02
#define UAC2_ENTITY_OUTPUT_TERMINAL 0x03

// ITF_NUM_RESET MUST STAY AT INDEX 4 -- FROZEN. The hand-run press-free
// BOOTSEL snippet (memory note "bootsel-over-cdc-command"; also
// picotool's `-f` path) does `claim_interface(d, 4)` then
// `ctrl_transfer(0x21, 0x01, wIndex=4, ...)` with the literal 4 baked in,
// not looked up by class code. If RESET's index ever moves, that transfer
// silently retargets whatever interface now sits at 4 -- on HID that is
// class request 0x01 = SET_REPORT, which TinyUSB will accept or stall with
// NO error saying "wrong interface". The board just stops rebooting on
// command, with no diagnostic, on exactly the recovery path you need when
// something else is already broken. See
// .planning/design/2026-09-02-media-keys.md section 2.4. Any new interface
// (HID included) MUST be appended AFTER ITF_NUM_RESET, never inserted
// before it.
// ITF_NUM_CONFIG (bead pico-link-ryw.12.5, design comment on
// pico-link-ryw.12): "Pico Link Config", a zero-endpoint vendor interface
// for host->device preset import (see usb_config_itf.h). Appended AFTER
// HID, same "append after RESET, never insert before it" rule that
// governed HID's own placement -- ITF_NUM_RESET's frozen index is what
// matters, not what comes after it.
enum {
    ITF_NUM_AUDIO_CONTROL = 0,
    ITF_NUM_AUDIO_STREAMING,
    ITF_NUM_CDC,
    ITF_NUM_CDC_DATA,
    ITF_NUM_RESET,   // FROZEN at 4 -- see comment above.
    ITF_NUM_HID,     // Consumer-control (media keys). Appended after RESET.
    ITF_NUM_CONFIG,  // Pico Link Config (preset import). Appended after HID.
    ITF_NUM_NOWPLAYING, // Pico Link Now Playing (iface 7, bead pico-link-24wp.19). Appended after CONFIG.
#if PL_USB_MIC
    // Bead pico-link-1q4u.5: the mic is a SECOND audio function with its own
    // IAD, appended here so interfaces 0-7 keep their numbers.
    ITF_NUM_MIC_CONTROL,   // 8
    ITF_NUM_MIC_STREAMING, // 9
#endif
    ITF_NUM_TOTAL
};

enum {
    STRID_LANGID = 0,
    STRID_MANUFACTURER,
    STRID_PRODUCT,
    STRID_SERIAL,
    STRID_AUDIO,
    STRID_CDC,
    STRID_RESET,
    STRID_HID,
    STRID_CONFIG,
    STRID_NOWPLAYING,
    STRID_MIC,
    STRID_COUNT
};

// --- (1) Derived from uac2_speaker_fb/src/usb_descriptors.h (MIT) ---
// Speaker-only (no mic path), ADAPTIVE isochronous OUT with NO feedback
// endpoint -- bead pico-link-ycm2.7.2 (design comment on pico-link-ycm2.7,
// sec 1/3/4). The original async+explicit-feedback shape (the MIT
// uac2_speaker_fb example this is still derived from) forced a 3-byte vs
// 4-byte feedback-format disagreement between macOS and Windows with no
// correct answer for both (pico-link-icb/ycm2.4/ycm2.5); dropping the
// feedback endpoint removes the disagreement structurally -- one descriptor
// set for every host. Rate matching moved to drain_servo.c servoing the
// A2DP credit clock (pico-link-ycm2.7.1), not a USB-side feedback loop.
// Bead pico-link-2ue (VT4a): + TUD_AUDIO_DESC_STD_AC_INT_EP_LEN for the AC
// interrupt IN endpoint (see CFG_TUD_AUDIO_ENABLE_INTERRUPT_EP in
// tusb_config.h). 7 bytes, TinyUSB's own fixed-size macro
// (usbd.h:418-420) -- no local reproduction needed, unlike the two
// PROVENANCE items at the top of this file.
#define TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESC_LEN (TUD_AUDIO_DESC_IAD_LEN\
    + TUD_AUDIO_DESC_STD_AC_LEN\
    + TUD_AUDIO_DESC_CS_AC_LEN\
    + TUD_AUDIO_DESC_CLK_SRC_LEN\
    + TUD_AUDIO_DESC_INPUT_TERM_LEN\
    + TUD_AUDIO_DESC_OUTPUT_TERM_LEN\
    + TUD_AUDIO_DESC_FEATURE_UNIT_TWO_CHANNEL_LEN\
    + TUD_AUDIO_DESC_STD_AC_INT_EP_LEN\
    + TUD_AUDIO_DESC_STD_AS_INT_LEN\
    + TUD_AUDIO_DESC_STD_AS_INT_LEN\
    + TUD_AUDIO_DESC_CS_AS_INT_LEN\
    + TUD_AUDIO_DESC_TYPE_I_FORMAT_LEN\
    + TUD_AUDIO_DESC_STD_AS_ISO_EP_LEN\
    + TUD_AUDIO_DESC_CS_AS_ISO_EP_LEN)

// Bead pico-link-2ue (VT4a): _epint added. _nEPs on the AC interface goes
// 0x00 -> 0x01 (audiod_open() requires exactly this: bNumEndpoints==1 iff
// CFG_TUD_AUDIO_ENABLE_INTERRUPT_EP, audio_device.c:1017-1019/1649), and
// the interrupt EP descriptor is appended right after the last AC unit
// descriptor (Feature Unit), before the AS interfaces -- same position
// TinyUSB's own uac2_headset example uses (the only upstream example that
// enables this EP).
//
// Bead pico-link-ycm2.7.2: alt 1 bNumEndpoints 2 -> 1 (no feedback EP);
// _epfb/_epfbsize params dropped.
#define TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESCRIPTOR(_itfnum, _stridx, _nBytesPerSample, _nBitsUsedPerSample, _epout, _epoutsize, _epint) \
    /* Standard Interface Association Descriptor (IAD) */\
    TUD_AUDIO_DESC_IAD(/*_firstitf*/ _itfnum, /*_nitfs*/ 0x02, /*_stridx*/ 0x00),\
    /* Standard AC Interface Descriptor(4.7.1) */\
    TUD_AUDIO_DESC_STD_AC(/*_itfnum*/ _itfnum, /*_nEPs*/ 0x01, /*_stridx*/ _stridx),\
    /* Class-Specific AC Interface Header Descriptor(4.7.2) */\
    TUD_AUDIO_DESC_CS_AC(/*_bcdADC*/ 0x0200, /*_category*/ AUDIO_FUNC_DESKTOP_SPEAKER, /*_totallen*/ TUD_AUDIO_DESC_CLK_SRC_LEN+TUD_AUDIO_DESC_INPUT_TERM_LEN+TUD_AUDIO_DESC_OUTPUT_TERM_LEN+TUD_AUDIO_DESC_FEATURE_UNIT_TWO_CHANNEL_LEN, /*_ctrl*/ AUDIO_CS_AS_INTERFACE_CTRL_LATENCY_POS),\
    /* Clock Source Descriptor(4.7.2.1) */\
    TUD_AUDIO_DESC_CLK_SRC(/*_clkid*/ UAC2_ENTITY_CLOCK, /*_attr*/ AUDIO_CLOCK_SOURCE_ATT_INT_PRO_CLK, /*_ctrl*/ (AUDIO_CTRL_RW << AUDIO_CLOCK_SOURCE_CTRL_CLK_FRQ_POS), /*_assocTerm*/ UAC2_ENTITY_INPUT_TERMINAL,  /*_stridx*/ 0x00),\
    /* Input Terminal Descriptor(4.7.2.4) */\
    TUD_AUDIO_DESC_INPUT_TERM(/*_termid*/ UAC2_ENTITY_INPUT_TERMINAL, /*_termtype*/ AUDIO_TERM_TYPE_USB_STREAMING, /*_assocTerm*/ 0x00, /*_clkid*/ UAC2_ENTITY_CLOCK, /*_nchannelslogical*/ 0x02, /*_channelcfg*/ AUDIO_CHANNEL_CONFIG_NON_PREDEFINED, /*_idxchannelnames*/ 0x00, /*_ctrl*/ 0 * (AUDIO_CTRL_R << AUDIO_IN_TERM_CTRL_CONNECTOR_POS), /*_stridx*/ 0x00),\
    /* Output Terminal Descriptor(4.7.2.5) */\
    TUD_AUDIO_DESC_OUTPUT_TERM(/*_termid*/ UAC2_ENTITY_OUTPUT_TERMINAL, /*_termtype*/ AUDIO_TERM_TYPE_OUT_DESKTOP_SPEAKER, /*_assocTerm*/ UAC2_ENTITY_INPUT_TERMINAL, /*_srcid*/ UAC2_ENTITY_FEATURE_UNIT, /*_clkid*/ UAC2_ENTITY_CLOCK, /*_ctrl*/ 0x0000, /*_stridx*/ 0x00),\
    /* Feature Unit Descriptor(4.7.2.8) */\
    TUD_AUDIO_DESC_FEATURE_UNIT_TWO_CHANNEL(/*_unitid*/ UAC2_ENTITY_FEATURE_UNIT, /*_srcid*/ UAC2_ENTITY_INPUT_TERMINAL, /*_ctrlch0master*/ AUDIO_CTRL_RW << AUDIO_FEATURE_UNIT_CTRL_MUTE_POS | AUDIO_CTRL_RW << AUDIO_FEATURE_UNIT_CTRL_VOLUME_POS, /*_ctrlch1*/ AUDIO_CTRL_RW << AUDIO_FEATURE_UNIT_CTRL_MUTE_POS | AUDIO_CTRL_RW << AUDIO_FEATURE_UNIT_CTRL_VOLUME_POS, /*_ctrlch2*/ AUDIO_CTRL_RW << AUDIO_FEATURE_UNIT_CTRL_MUTE_POS | AUDIO_CTRL_RW << AUDIO_FEATURE_UNIT_CTRL_VOLUME_POS,/*_stridx*/ 0x00),\
    /* Standard AC Interrupt Endpoint Descriptor(4.8.2.1) -- bead pico-link-2ue (VT4a) */\
    TUD_AUDIO_DESC_STD_AC_INT_EP(/*_ep*/ _epint, /*_interval*/ 0x01),\
    /* Standard AS Interface Descriptor(4.9.1) */\
    /* Interface 1, Alternate 0 - default alternate setting with 0 bandwidth */\
    TUD_AUDIO_DESC_STD_AS_INT(/*_itfnum*/ (uint8_t)((_itfnum) + 1), /*_altset*/ 0x00, /*_nEPs*/ 0x00, /*_stridx*/ 0x00),\
    /* Standard AS Interface Descriptor(4.9.1) */\
    /* Interface 1, Alternate 1 - alternate interface for data streaming */\
    /* Bead pico-link-ycm2.7.2: _nEPs 0x02 -> 0x01, no feedback EP. */\
    TUD_AUDIO_DESC_STD_AS_INT(/*_itfnum*/ (uint8_t)((_itfnum) + 1), /*_altset*/ 0x01, /*_nEPs*/ 0x01, /*_stridx*/ 0x00),\
    /* Class-Specific AS Interface Descriptor(4.9.2) */\
    TUD_AUDIO_DESC_CS_AS_INT(/*_termid*/ UAC2_ENTITY_INPUT_TERMINAL, /*_ctrl*/ AUDIO_CTRL_NONE, /*_formattype*/ AUDIO_FORMAT_TYPE_I, /*_formats*/ AUDIO_DATA_FORMAT_TYPE_I_PCM, /*_nchannelsphysical*/ 0x02, /*_channelcfg*/ AUDIO_CHANNEL_CONFIG_NON_PREDEFINED, /*_stridx*/ 0x00),\
    /* Type I Format Type Descriptor(2.3.1.6 - Audio Formats) */\
    TUD_AUDIO_DESC_TYPE_I_FORMAT(_nBytesPerSample, _nBitsUsedPerSample),\
    /* Standard AS Isochronous Audio Data Endpoint Descriptor(4.10.1.1) */\
    /* Bead pico-link-ycm2.7.2: ASYNCHRONOUS -> ADAPTIVE (design sec 1). */\
    TUD_AUDIO_DESC_STD_AS_ISO_EP(/*_ep*/ _epout, /*_attr*/ (uint8_t) ((uint8_t)TUSB_XFER_ISOCHRONOUS | (uint8_t)TUSB_ISO_EP_ATT_ADAPTIVE | (uint8_t)TUSB_ISO_EP_ATT_DATA), /*_maxEPsize*/ _epoutsize, /*_interval*/ 0x01),\
    /* Class-Specific AS Isochronous Audio Data Endpoint Descriptor(4.10.1.2) */\
    TUD_AUDIO_DESC_CS_AS_ISO_EP(/*_attr*/ AUDIO_CS_AS_ISO_DATA_EP_ATT_NON_MAX_PACKETS_OK, /*_ctrl*/ AUDIO_CTRL_NONE, /*_lockdelayunit*/ AUDIO_CS_AS_ISO_DATA_EP_LOCK_DELAY_UNIT_MILLISEC, /*_lockdelay*/ 0x0001)

// --- (1b) UAC1 speaker, emitted when usb_class.h says PL_UAC1 -- bead pico-link-tn0q ---
// Written from the USB Audio 1.0 spec, with the shape of the MIT
// TUD_AUDIO10_* macros of TinyUSB 0.20.0 (src/device/usbd.h, Copyright
// Ha Thach) -- derived, not copied. Entity IDs are the UAC2 build's (no clock
// entity in UAC1). Same adaptive ISO OUT, no feedback endpoint. Master-only
// mute/volume (volume.c uses channel 0 only). AC status interrupt endpoint:
// bead pico-link-53wk.9 (macOS/Windows may ignore it; to be measured).
//
// The IAD is our own because TUD_AUDIO_DESC_IAD hardcodes bFunctionProtocol
// 0x20 and Windows picks the class driver from it.
#define PL_UAC1_SPEAKER_AC_TOTAL_LEN (9 + 12 + 13 + 9) // header, IT, FU, OT
// + 9: the optional AC status interrupt endpoint (bead pico-link-53wk.9),
// which sits after the AC units and outside the header's wTotalLength.
#define PL_UAC1_SPEAKER_DESC_LEN (8 + 9 + PL_UAC1_SPEAKER_AC_TOTAL_LEN + 9 + 9 + 9 + 7 + 11 + 9 + 7)

// Bead pico-link-f1rf.16.3 (H2): with the 96 kHz setting on the Type I format lists two
// discrete rates (48000 first, then 96000: bLength 11 -> 14) and the CS ISO endpoint
// declares the sampling-frequency control (bmAttributes bit 0), so the host can SET
// the rate on the endpoint. Both are spliced into the one macro below as argument
// lists (function-like, so the commas they expand to are not an argument boundary),
// keeping the 48 kHz bytes literally unchanged.
#define PL_UAC1_FMT_48K_ONLY(_nB, _nBits) 11, TUSB_DESC_CS_INTERFACE, 0x02, 0x01, 2, _nB, _nBits, 1, 0x80, 0xBB, 0x00
#define PL_UAC1_FMT_48K_96K(_nB, _nBits) 14, TUSB_DESC_CS_INTERFACE, 0x02, 0x01, 2, _nB, _nBits, 2, 0x80, 0xBB, 0x00, 0x00, 0x77, 0x01
#define PL_UAC1_CSEP_NO_FREQ_CTRL 7, TUSB_DESC_CS_ENDPOINT, 0x01, 0x00, 0x01, U16_TO_U8S_LE(0x0001)
#define PL_UAC1_CSEP_FREQ_CTRL 7, TUSB_DESC_CS_ENDPOINT, 0x01, 0x01, 0x01, U16_TO_U8S_LE(0x0001)
#define PL_UAC1_SPEAKER_DESC_LEN_96 (PL_UAC1_SPEAKER_DESC_LEN + 3)

#define PL_UAC1_SPEAKER_DESCRIPTOR(_itfnum, _stridx, _nBytesPerSample, _nBitsUsedPerSample, _epout, _epoutsize, _epint) \
    PL_UAC1_SPEAKER_DESCRIPTOR_X(_itfnum, _stridx, _nBytesPerSample, _nBitsUsedPerSample, _epout, _epoutsize, _epint, \
        PL_UAC1_FMT_48K_ONLY(_nBytesPerSample, _nBitsUsedPerSample), PL_UAC1_CSEP_NO_FREQ_CTRL)
#define PL_UAC1_SPEAKER_DESCRIPTOR_96(_itfnum, _stridx, _nBytesPerSample, _nBitsUsedPerSample, _epout, _epoutsize, _epint) \
    PL_UAC1_SPEAKER_DESCRIPTOR_X(_itfnum, _stridx, _nBytesPerSample, _nBitsUsedPerSample, _epout, _epoutsize, _epint, \
        PL_UAC1_FMT_48K_96K(_nBytesPerSample, _nBitsUsedPerSample), PL_UAC1_CSEP_FREQ_CTRL)

#define PL_UAC1_SPEAKER_DESCRIPTOR_X(_itfnum, _stridx, _nBytesPerSample, _nBitsUsedPerSample, _epout, _epoutsize, _epint, _fmt, _csep) \
    /* IAD: class 1, subclass 1, protocol 0 */\
    8, TUSB_DESC_INTERFACE_ASSOCIATION, _itfnum, 2, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_CONTROL, 0x00, 0x00,\
    /* Standard AC interface, one endpoint (the status interrupt) */\
    9, TUSB_DESC_INTERFACE, _itfnum, 0, 1, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_CONTROL, 0x00, _stridx,\
    /* AC header: bcdADC 1.00, wTotalLength, one streaming interface */\
    9, TUSB_DESC_CS_INTERFACE, 0x01, U16_TO_U8S_LE(0x0100), U16_TO_U8S_LE(PL_UAC1_SPEAKER_AC_TOTAL_LEN), 1, (uint8_t)((_itfnum) + 1),\
    /* Input terminal: USB streaming, L+R */\
    12, TUSB_DESC_CS_INTERFACE, 0x02, UAC2_ENTITY_INPUT_TERMINAL, U16_TO_U8S_LE(0x0101), 0, 2, U16_TO_U8S_LE(0x0003), 0, 0,\
    /* Feature unit: bControlSize 2, mute+volume on master, none on ch1/ch2 */\
    13, TUSB_DESC_CS_INTERFACE, 0x06, UAC2_ENTITY_FEATURE_UNIT, UAC2_ENTITY_INPUT_TERMINAL, 2, U16_TO_U8S_LE(0x0003), U16_TO_U8S_LE(0x0000), U16_TO_U8S_LE(0x0000), 0,\
    /* Output terminal: desktop speaker, fed by the feature unit */\
    9, TUSB_DESC_CS_INTERFACE, 0x03, UAC2_ENTITY_OUTPUT_TERMINAL, U16_TO_U8S_LE(0x0304), 0, UAC2_ENTITY_FEATURE_UNIT, 0,\
    /* Status interrupt IN (UAC1 4.4.2): 2-byte status word, 1 ms, bRefresh 0, bSynchAddress 0 */\
    9, TUSB_DESC_ENDPOINT, _epint, TUSB_XFER_INTERRUPT, U16_TO_U8S_LE(PL_UAC1_STATUS_LEN), 1, 0, 0,\
    /* AS alt 0: zero bandwidth */\
    9, TUSB_DESC_INTERFACE, (uint8_t)((_itfnum) + 1), 0, 0, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_STREAMING, 0x00, 0x00,\
    /* AS alt 1: streaming */\
    9, TUSB_DESC_INTERFACE, (uint8_t)((_itfnum) + 1), 1, 1, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_STREAMING, 0x00, 0x00,\
    /* AS general: terminal link, delay 1 frame, PCM */\
    7, TUSB_DESC_CS_INTERFACE, 0x01, UAC2_ENTITY_INPUT_TERMINAL, 1, U16_TO_U8S_LE(0x0001),\
    /* Type I format: 2 channels, discrete rates 48000 [then 96000] */\
    _fmt,\
    /* ISO OUT, adaptive, 9 bytes (bRefresh 0, bSynchAddress 0) */\
    9, TUSB_DESC_ENDPOINT, _epout, (uint8_t)((uint8_t)TUSB_XFER_ISOCHRONOUS | (uint8_t)TUSB_ISO_EP_ATT_ADAPTIVE), U16_TO_U8S_LE(_epoutsize), 1, 0, 0,\
    /* CS ISO data endpoint: [sampling-frequency control,] no pitch control, lock delay 1 ms */\
    _csep

// --- (1c) UAC1 microphone, UAC1 class && PL_USB_MIC -- bead pico-link-a74u ---
// Same provenance and IAD reasoning as (1b); shape of TinyUSB 0.20.0's
// TUD_AUDIO10_MIC_ONE_CH_DESCRIPTOR. One discrete rate, 16000 Hz mono, async
// ISO IN. Master-only mute/volume. The input terminal has no associated
// terminal (that link is for bidirectional pairs). Entity IDs are the UAC2
// mic's (.planning/design/2026-12-14-uac1-mic.md section 2).
#define PL_UAC1_MIC_AC_TOTAL_LEN (9 + 12 + 11 + 9) // header, IT, FU, OT
#define PL_UAC1_MIC_DESC_LEN (8 + 9 + PL_UAC1_MIC_AC_TOTAL_LEN + 9 + 9 + 7 + 11 + 9 + 7)

#define PL_UAC1_MIC_DESCRIPTOR(_itfnum, _stridx, _epin, _epsize) \
    /* IAD: class 1, subclass 1, protocol 0 */\
    8, TUSB_DESC_INTERFACE_ASSOCIATION, _itfnum, 2, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_CONTROL, 0x00, 0x00,\
    /* Standard AC interface, no endpoints */\
    9, TUSB_DESC_INTERFACE, _itfnum, 0, 0, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_CONTROL, 0x00, _stridx,\
    /* AC header: bcdADC 1.00, wTotalLength, one streaming interface */\
    9, TUSB_DESC_CS_INTERFACE, 0x01, U16_TO_U8S_LE(0x0100), U16_TO_U8S_LE(PL_UAC1_MIC_AC_TOTAL_LEN), 1, (uint8_t)((_itfnum) + 1),\
    /* Input terminal: generic microphone, mono */\
    12, TUSB_DESC_CS_INTERFACE, 0x02, UAC2_ENTITY_INPUT_TERMINAL, U16_TO_U8S_LE(0x0201), 0, 1, U16_TO_U8S_LE(0x0000), 0, 0,\
    /* Feature unit: bControlSize 2, mute+volume on master, none on ch1 */\
    11, TUSB_DESC_CS_INTERFACE, 0x06, UAC2_ENTITY_FEATURE_UNIT, UAC2_ENTITY_INPUT_TERMINAL, 2, U16_TO_U8S_LE(0x0003), U16_TO_U8S_LE(0x0000), 0,\
    /* Output terminal: USB streaming, fed by the feature unit */\
    9, TUSB_DESC_CS_INTERFACE, 0x03, UAC2_ENTITY_OUTPUT_TERMINAL, U16_TO_U8S_LE(0x0101), 0, UAC2_ENTITY_FEATURE_UNIT, 0,\
    /* AS alt 0: zero bandwidth */\
    9, TUSB_DESC_INTERFACE, (uint8_t)((_itfnum) + 1), 0, 0, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_STREAMING, 0x00, 0x00,\
    /* AS alt 1: streaming */\
    9, TUSB_DESC_INTERFACE, (uint8_t)((_itfnum) + 1), 1, 1, TUSB_CLASS_AUDIO, AUDIO_SUBCLASS_STREAMING, 0x00, 0x00,\
    /* AS general: from the output terminal, delay 1 frame, PCM */\
    7, TUSB_DESC_CS_INTERFACE, 0x01, UAC2_ENTITY_OUTPUT_TERMINAL, 1, U16_TO_U8S_LE(0x0001),\
    /* Type I format: 1 channel, 16 bit, one discrete rate, 16000 */\
    11, TUSB_DESC_CS_INTERFACE, 0x02, 0x01, 1, 2, 16, 1, 0x80, 0x3E, 0x00,\
    /* ISO IN, asynchronous, 9 bytes (bRefresh 0, bSynchAddress 0) */\
    9, TUSB_DESC_ENDPOINT, _epin, (uint8_t)((uint8_t)TUSB_XFER_ISOCHRONOUS | (uint8_t)TUSB_ISO_EP_ATT_ASYNCHRONOUS), U16_TO_U8S_LE(_epsize), 1, 0, 0,\
    /* CS ISO data endpoint: no freq/pitch control, lock delay 1 ms */\
    7, TUSB_DESC_CS_ENDPOINT, 0x01, 0x00, 0x01, U16_TO_U8S_LE(0x0001)

// --- (2) Derived from pico_stdio_usb/stdio_usb_descriptors.c (MIT) ---
// Just the interface descriptor bytes for the driverless-reset vendor
// interface -- the class DRIVER (reset_interface.c) is untouched pico-sdk
// code and stays linked in via pico_enable_stdio_usb.
#define TUD_RPI_RESET_DESC_LEN 9
#define TUD_RPI_RESET_DESCRIPTOR(_itfnum, _stridx) \
    9, TUSB_DESC_INTERFACE, _itfnum, 0, 0, TUSB_CLASS_VENDOR_SPECIFIC, RESET_INTERFACE_SUBCLASS, RESET_INTERFACE_PROTOCOL, _stridx,

// --- (3) Pico Link Config -- bead pico-link-ryw.12.5 ---
// Same shape as TUD_RPI_RESET_DESCRIPTOR above (one plain interface
// descriptor, zero endpoints, control-transfer only) but its own
// subclass/protocol pair so it can never be mistaken for the reset
// interface by a host that dispatches on those fields instead of the
// interface number. See usb_config_itf.h for the class driver and wire
// protocol this descriptor announces.
#define PL_CONFIG_INTERFACE_SUBCLASS 0x01
#define PL_CONFIG_INTERFACE_PROTOCOL 0x01

#define TUD_PL_CONFIG_DESC_LEN 9
#define TUD_PL_CONFIG_DESCRIPTOR(_itfnum, _stridx) \
    9, TUSB_DESC_INTERFACE, _itfnum, 0, 0, TUSB_CLASS_VENDOR_SPECIFIC, PL_CONFIG_INTERFACE_SUBCLASS, PL_CONFIG_INTERFACE_PROTOCOL, _stridx,

// --- (4) Pico Link Now Playing -- bead pico-link-24wp.19 ---
// Same shape as (3): one plain interface descriptor, zero endpoints, control
// transfers only (usb_np_itf.h). Subclass 0x02 so usb_config_itf.c's open()
// (which matches subclass 0x01) can never claim it and vice versa.
#define PL_NP_INTERFACE_SUBCLASS 0x02
#define PL_NP_INTERFACE_PROTOCOL 0x01

#define TUD_PL_NP_DESC_LEN 9
#define TUD_PL_NP_DESCRIPTOR(_itfnum, _stridx) \
    9, TUSB_DESC_INTERFACE, _itfnum, 0, 0, TUSB_CLASS_VENDOR_SPECIFIC, PL_NP_INTERFACE_SUBCLASS, PL_NP_INTERFACE_PROTOCOL, _stridx,

// --- (5) Hidden-personality placeholders -- bead pico-link-dag6.1 ---
// Two empty vendor interfaces standing in for the audio control/streaming
// interfaces (numbers 0 and 1) while the sound card is hidden. Same plain
// 9-byte, zero-endpoint shape as (3)/(4), with its own subclass (0x04) so no
// other driver's open() can claim it.
#define PL_PLACEHOLDER_INTERFACE_SUBCLASS 0x04
#define PL_PLACEHOLDER_INTERFACE_PROTOCOL 0x01
#define PL_HIDDEN_PLACEHOLDER_ITF_0 0
#define PL_HIDDEN_PLACEHOLDER_ITF_1 1

#define TUD_PL_PLACEHOLDER_DESC_LEN 9
#define TUD_PL_PLACEHOLDER_DESCRIPTOR(_itfnum) \
    9, TUSB_DESC_INTERFACE, _itfnum, 0, 0, TUSB_CLASS_VENDOR_SPECIFIC, PL_PLACEHOLDER_INTERFACE_SUBCLASS, PL_PLACEHOLDER_INTERFACE_PROTOCOL, 0,

#endif // PICO_LINK_USB_DESCRIPTORS_H
