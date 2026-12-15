# AAC and Samsung Scalable Codec: ship or not (bead pico-link-veeo)

Date: 2026-12-15. Desk research plus a read of our own earlier work. No code, no
board. **Not legal advice.** Tags: [V] verified (source seen this session or in
our repo), [U] unverified (forum post, inference, or reported by another party).
Origin: GitHub issue 5, comment point 3 (reporter tests a Sony WH-1000XM4 and
Galaxy Buds 3 Pro, asks for AAC or SSC).

## Answer

| Codec | Verdict | Smallest first step | Effort / risk |
|---|---|---|---|
| AAC-LC | **Defer** (do only if a headphone owner needs it) | Move the encoder hot path into SRAM or shrink the UI heap enough to bench it again; or bench vo-aacenc (66 KB) | High effort (3-6 beads), high risk: memory + core1 budget + patent question for sale |
| Samsung SSC | **No (not now)** | None. Revisit only if someone proves the encoder output plays on real Buds | Very high risk: untested against any real headphone, 864-sample CELT-like codec on a 150 MHz M33 |

Who benefits: AAC helps AirPods/Beats and any phone-class headset with no
aptX/LDAC (AAC is their only good codec) [U for AirPods, from our 2026-12-08
design]. It adds almost nothing for the XM3/XM4, which already get LDAC/aptX HD.
SSC helps only Galaxy Buds, and Buds also take AAC and SBC [U].

## 1. AAC: what we measured

Source: `.research/findings/2026-12-08-aac-licensing.md` "Board bench" [V],
bead pico-link-2tc2.12, firmware `firmware/src/aac_bench.c` [V],
`PL_DIAG_AAC_BENCH` (default OFF, "never for release", `firmware/CMakeLists.txt:303`) [V].

- Setup: Pimoroni, 150 MHz, **core1**, fdk-aac-free 2.0.3 (Fedora LC-only tree),
  AAC-LC 48 kHz stereo to LATM, 400 frames per case, real DSP chain (10 bands +
  crossfeed) included, block = 21.33 ms, encoder code executing from XIP flash.
- CPU, encode avg/max ms, core0 idle: 256k afterburner on 19.8/24.5; 320k on
  20.0/25.9; afterburner off 11.7/14.2 (256k), 11.4/13.5 (320k). DSP adds 3.9 ms.
- Core0 "loaded" (walks 64 KB of flash continuously, worst case): 89.7/116 ms
  (on) and 44/54 ms (off). That is 200 %+ of a block with afterburner and still
  over a block with it off once DSP is added. The result is flash-contention
  bound, not compute bound.
- Best case (afterburner off, core0 idle) is 73 % mean, 85 % worst of a block.
  No headroom for the real core0 load.
- Memory: heap 121.7 KB at `aacEncOpen`; free heap below core0's stack
  reservation was 95 KB at boot and 72 KB with a headset connected, so it does
  not fit. Stack 7.8 KB during encode (core1 stack is 4 KB live). Flash +275 KB
  encoder. No errors, no core1 hang in 3200 frames (USBPods reports a core1 hang;
  we did not reproduce it).
- Radio load / audio quality: **not measured.** AAC at 256-320 kbps is a
  ~0.33 Mbps link [V in more-codecs design table], well under LDAC 990. No
  listening test was done.
- Why it was benched off: encoder + UI heap do not fit in SRAM, and the encoder
  in flash is 4x slower under core0 flash traffic. The 2026-12-08 verdict: "do
  not ship on this memory layout."

Memory context [V, `firmware/src/board.h:201`, `CLAUDE.md`]: `PL_BOARD_UI_HEAP_BYTES`
= LCD W*H*2 + 81,408 B (235,008 B on the 320x240 board); SRAM is effectively full.
A 122 KB AAC heap competes with the UI heap and with the proposed 96 kHz ring work.
PSRAM (8 MB) is uncached at ~25 MB/s [V, CLAUDE.md], so it cannot hold the encoder's
hot working set either.

## 2. AAC: what shipping would need

1. **Memory.** ~122 KB heap + 7.8 KB stack in SRAM. Options: (a) shrink the UI heap
   (only on a board without the big framebuffer; the 320x240 custom board is the
   tight one), (b) put the encoder's hot code and tables in SRAM (~275 KB, does
   not fit), (c) pick vo-aacenc (66 KB flash, Apache-2.0, weaker quality [U],
   heap not measured). None is a quick change. Realistic route: AAC only on a
   build/board with spare SRAM, or only when the UI heap is reduced while AAC is
   active (large design change; Ada).
2. **CPU.** Needs core0 flash contention solved (hot code in SRAM) or an idle-core0
   guarantee; the quiesce bound assumes one encode call under 2 ms and must be
   reworked for ~12-20 ms calls [V, bench note]. USBPods runs FDK on core 0 at
   250 MHz because it hangs on core 1 [V in our 2026-12-08 finding].
3. **Negotiation.** Low risk. BTstack has native MPEG-2/4 AAC helpers
   (`a2dp_source_set_config_mpeg_aac`, `avdtp_choose_*`) and `a2dp.c:3922-3924`
   already handles `A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_MPEG_AAC_CAPABILITY`
   under the diag flag [V]. A codec row would be a new `codec_aac.c` in
   `PL_CODECS` (`firmware/src/codec_table.c`: LDAC, aptX HD, aptX, SBC; SBC
   permanently last) between aptX and SBC, plus `PL_CODEC_ROWS_MAX` 4->5 [V].
4. **Headphones.** The XM3 advertises AAC with 320000 bit/s max, VBR supported
   [V, bench log]. Sony lists SBC, AAC, aptX, aptX HD, LDAC for it [U, Sony help
   guide TP0001703175 cited in our design]. Galaxy Buds 3 Pro are reported to use
   AAC/SBC when the source lacks SSC [U, Samsung community forum posts via
   search], so AAC would be the Buds' best non-Samsung codec. Note AAC is
   lossy at lower quality than the XM3's LDAC, so for the XM3 it is never the
   preferred codec.
5. **License / patents** [V from 2026-12-08 finding]: FDK copyright licence is
   fine for our free source release. Patent clause 3 grants nothing ("use only
   for purposes authorized by appropriate patent licenses"). Fedora legal calls
   its LC-only fork "no longer encumbered by AAC patents" (bugzilla 1501522,
   comment 112); Via LA still sells AAC licences and has no non-commercial
   exemption: $15,000 one-time ($1,000 small entity) + $0.98/unit for the first
   500k, for end-user encoder products. Free distribution is not a patent
   defence; selling hardware is the trigger. Before commercial sale: lawyer FTO
   or written Via LA answer. Fedora's AAC-LC position is the basis, not a
   clearance. (Not re-fetched this session; relies on the earlier finding.)
6. **Memory of quality**: no listening test exists. Needs one against LDAC/aptX.

Smallest first step if Andreas wants it: a one-bead SRAM experiment, either
build the bench with the FDK hot objects in `.time_critical` RAM sections and
UI heap reduced, or bench vo-aacenc with the same harness. Stop rule: if
core0-loaded encode is not under ~60 % of a block with DSP, stop.

## 3. Samsung Scalable Codec / Seamless Codec

What is public:

- **Identity.** Samsung A2DP vendor codec, vendor `0x0075`, codec `0x0103` [V:
  2018 PulseAudio list thread dumped from a Galaxy S7 edge,
  https://lists.freedesktop.org/archives/pulseaudio-discuss/2018-August/030422.html;
  same IDs in the encoder/decoder READMEs below]. Samsung describes "Scalable
  codec" as proprietary with bitrate 88-512 kbps adaptive, for interference
  resilience [V search snippet of
  https://www.samsung.com/in/support/mobile-devices/what-is-scalable-codec/].
  The "UHQ" variant is 24-bit/96 kHz and works only with a Galaxy phone + Galaxy
  Buds [U, SoundGuys snippet, https://www.soundguys.com/samsung-aptx-lossless-160833/].
- **No public spec** from Samsung that we found [U: absence of evidence]. Everything
  below is community reverse engineering.
- **Decoder** (the repo cited in issue 5): https://github.com/WillyBilly06/samsung-ssc-decoder
  [V]. "Open-source decoder for Samsung Scalable Codec / Samsung Seamless Codec",
  BSD-3-Clause (parts from Opus 1.1, BSD-3). Includes ESP32 A2DP-sink speaker
  firmware ("BDK SPEAKER", pairs with a Galaxy phone). Says SSC is built on
  Opus 1.1 CELT with 864-sample frames, a 96 kHz mode, own allocation tables and
  frame header, bitrates up to 886 kbps; a standard Opus decoder cannot play it.
  FAQ: format "worked out by studying Samsung's encoder"; no Samsung source or
  binaries included. It is a **sink** implementation (phone -> speaker), not
  useful to us directly.
- **Encoder:** https://github.com/WillyBilly06/samsung-ssc-encoder [V]. Plain
  C99 + libm, int16/24-bit/float input, 864-sample stereo frames, "a
  reimplementation for interoperability", repo carries a "reverse-engineering"
  topic. Licence shown as **BSD-3-Clause** with Opus attribution (our 2026-12-08
  design said GitHub shows "other"; either it changed or that was a display
  quirk; the LICENSE file governs only the repo author's code and does not
  address Samsung patents or trademarks, and it disclaims affiliation with
  Samsung). Speed: ~170x real time at 44.1 kHz/192 kbps and ~125x at
  96 kHz/584 kbps on a **desktop x86 core**; no embedded figures. A2DP mode
  flags are listed (`0x20/0x10(+0x08)` SSC, `0x04` HiFi, `0x02` UHQ v2, `0x80`
  legacy UHQ). **FAQ: "Playback on real Galaxy Buds has not been tested yet";
  "a phone is the only SSC source today"** [V, quotes from the README fetch].
  Bitstream "0 mismatches" claims are against its own decoder, self-reported.
- **CPU feasibility, our estimate [U].** 125-170x real time on a desktop core
  (~3-4 GHz) implies roughly 1-2 % of a desktop core; scaled to an M33 at 150 MHz
  without SIMD and with float CELT/PVQ/MDCT it could be 25-60x slower per cycle,
  i.e. plausibly 30-100 % of a core. Not measurable without a bench; the opposite
  conclusion (it fits) is not excluded.
- **Third-party source dongles:** none found [U]. A search found no PipeWire,
  BlueZ or other open source stack with an SSC encoder; our earlier design's
  mention of a PipeWire `libscalablecodec` dependency has no public upstream we
  could find, and this session's search did not confirm it at all.
- **Negotiation.** It is an ordinary vendor-specific A2DP codec (vendor ID +
  codec ID in the capability blob), so BTstack can register it as vendor codec
  like LDAC (Sony 0x012D) and aptX (Qualcomm). The risk is not the signaling. It
  is that Galaxy Buds may check for a Samsung host or extra proprietary
  handshake (the encoder README lists multiple mode flags and "UHQ" legacy
  variants) [U]. Nobody has shown a non-Samsung source working.
- **Legal.** Reverse-engineered implementation of a proprietary codec; Samsung
  trademark disclaimers; patents unknown (Samsung holds 46 US patents in the Via
  LA AAC pool list [V, our 2026-12-08 finding], unrelated to SSC, and SSC's own
  patent status is [U]). A BSD licence from the reverse engineer does not grant
  Samsung's patents. Commercial sale carries unquantified risk.

Verdict: **No.** Reasons, in order: (1) the encoder has never been shown to play
on real Buds and has no embedded CPU numbers; (2) SSC would give a Buds 3 Pro
nothing AAC cannot give us at the headset's non-Samsung ceiling, except the
UHQ/96 kHz mode (which also depends on the 96 kHz USB/ring work); (3) unquantified
patent/trademark exposure on a codec that Samsung has not published; (4) memory
and core budget are already exhausted by LDAC + UI. If Andreas wants to keep the
door open: ask the issue reporter (who owns Buds 3 Pro and offered to test) to
run the encoder on a PC against his Buds via a Samsung-capable Linux source; if
it plays, reopen.

## 4. Recommendation

- **AAC: defer.** Only worth building if (a) Andreas wants AirPods/Buds support
  and (b) the memory work is accepted. A free-source release is probably fine
  under Fedora's LC-only position; any hardware sale needs a lawyer's opinion or
  a Via LA answer first. Smallest step: the SRAM/vo-aacenc bench above.
  Effort 3-6 beads (SRAM layout, codec row, quiesce rework, picker UI, listening
  test, license note); risk high.
- **SSC: no.** Reply to issue 5 (Andreas decides whether to post) with: AAC deferred
  for memory/CPU, SSC has no public spec, an untested reverse-engineered
  encoder, and no known third-party source implementation.
- **The reporter's real fix** for his Buds 3 Pro is probably the mic/HFP issue, not
  the codec; LDAC/aptX HD do not apply to Buds.

## Sources

- Our own: `.research/findings/2026-12-08-aac-licensing.md`,
  `.planning/design/2026-12-08-more-codecs.md`, `firmware/src/aac_bench.c`,
  `firmware/src/codec_table.c`, `firmware/src/a2dp.c:3922`, `firmware/src/board.h:201`.
- https://github.com/WillyBilly06/samsung-ssc-decoder
- https://github.com/WillyBilly06/samsung-ssc-encoder
- https://lists.freedesktop.org/archives/pulseaudio-discuss/2018-August/030422.html
- https://www.samsung.com/in/support/mobile-devices/what-is-scalable-codec/
- https://www.soundguys.com/samsung-aptx-lossless-160833/
- https://bugzilla.redhat.com/show_bug.cgi?id=1501522
- https://www.via-la.com/licensing-programs/aac/
