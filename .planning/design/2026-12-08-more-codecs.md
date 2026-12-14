# More codecs: inventory, licences, and the aptX / aptX HD integration

Bead `pico-link-2tc2.1` (epic `pico-link-2tc2`). Date 2026-12-08. Status: Proposed.

User request: "start adding more codecs. Everything you can find. Starting with AptX".

Code references are against `main` at `34127b4`. Licence statements come from licence
files and source headers that were fetched and read on 2026-12-08. Section 1.3 lists
the sources. None of this is legal advice. The repo is PolyForm Noncommercial
(`LICENSE.md`), so redistribution clauses matter but commercial-licensing clauses
mostly do not.

---

## 0. Summary

| Codec | Verdict | One-line reason |
|---|---|---|
| **aptX** | **Add now** | AOSP ships an Apache-2.0 C encoder (`system/embdrv/encoder_for_aptx`), 7.5 KB code / 4.6 KB state, 384 kbps. The XM3 supports it. |
| **aptX HD** | **Add now** | Same AOSP source tree (`encoder_for_aptxhd`), Apache-2.0, 10.9 KB / 4.8 KB, 576 kbps. The XM3 supports it. Cannot run on 921600-baud ESP32 builds. |
| AAC | **User decision** | The XM3 supports it, and AAC is the only good codec AirPods have. The only practical encoder, FDK-AAC, has no patent licence ("NO PATENT LICENSE", FDK NOTICE sec. 3). CPU cost on the M33 is unmeasured. |
| aptX Low Latency | **User decision** | Uses the aptX classic encoder, but the open AOSP stack does not ship it. Only gaming headsets support it, the XM3 does not, so it cannot be tested. |
| FastStream | **User decision** | SBC inside a CSR vendor wrapper, so no licence problem. Only old CSR headsets support it, and we have none to test with. |
| LHDC v5 | **User decision (recommend: not now)** | An Apache-2.0 Rust encoder exists (AOSP Android 17 copy, packaged as `liblhdcv5`). It uses `std`, floating point and an FFT, and needs a `no_std` port. The XM3 does not support it. Savitech certification probably applies to the name. |
| Opus (Google A2DP, vendor 0xE0) | **User decision (recommend: not now)** | libopus is BSD. Almost no headphones support it, and CELT at 48 kHz would be a heavy load on the M33. |
| MPEG-1/2 Audio (MP3) | Possible but pointless | Patents have expired and LGPL encoders exist, but practically no headphones accept it. |
| aptX Adaptive / Lossless | **Cannot add** | There is no source encoder. AOSP only has offload hooks. |
| Samsung Scalable / Seamless (SSC) | **Cannot add** | The only encoder is a reverse-engineered one under a non-standard licence. Only Galaxy Buds support it. |
| LC3plus (HR, A2DP vendor 0x08A9) | **Cannot add (practically)** | The reference code is licensed only through the ETSI IPR policy, "No patent licence is granted". No consumer A2DP headphones support it. |
| LC3 (LE Audio) | **Cannot add** | It is not an A2DP codec. It needs LE isochronous channels, which is a different stack and outside this epic. |
| MPEG-D USAC, ATRAC | Cannot add | No headphones and no encoder. |
| SBC, LDAC | Already shipped | `codec_sbc.c`, `codec_ldac.c`. |

**aptX plan: 9 bead-sized steps (section 3), covering aptX and then aptX HD.** No hard
blocker. Two soft ones:

1. The XM3 offers LDAC, and LDAC stays first in automatic order, so the XM3 never
   chooses aptX on its own. Hardware verification needs a forced-codec diagnostic
   (step 4). A user-facing codec picker is a separate, optional UX bead (step 9).
2. The hardware steps need the board, which another agent holds today. They must be
   sequenced after that agent is done.

---

## 1. Inventory

### 1.1 Facts per codec

**aptX (classic).**
- Vendor ID `0x0000004F` (APT Ltd; BTstack `bluetooth_company_id.h:92`), codec ID `0x0001`.
- Codec information is 7 bytes: vendor(4) LE, codec(2) LE, then one byte
  `sampleRate | channelMode`. 48 kHz is `0x10`, 44.1 kHz is `0x20`, stereo is `0x02`,
  mono is `0x01` (AOSP `a2dp_vendor_aptx_constants.h`; `A2DP_BuildInfoAptx` writes
  LOSC=9 = 2 + 7).
- Encoder: AOSP `packages/modules/Bluetooth/system/embdrv/encoder_for_aptx/`.
  - Every file carries "Copyright (C) 2022 The Android Open Source Project, Licensed
    under the Apache License, Version 2.0". `Android.bp` names `system_bt_license`
    (SPDX Apache-2.0). Checked: no file in either encoder directory lacks the Apache
    header.
  - API (`include/aptXbtenc.h`): `SizeofAptxbtenc`, `aptxbtenc_init(state, endian=0)`,
    `aptxbtenc_encodestereo(state, int32 pcmL[4], int32 pcmR[4], int16 out[2])`.
  - Each call takes 4 stereo frames and returns 4 bytes, so the ratio is 4:1 fixed
    and 48 kHz gives exactly 384 kbps.
- Measured on our toolchain (arm-none-eabi-gcc 15.2, `-mcpu=cortex-m33 -O2`):
  .text+.rodata 7514 B; `sizeof(aptxbtenc)` 4588 B.
- No allocation, fixed point, int64 multiply-accumulate (SMLAL on the M33).
- The alternatives are worse for us. ffmpeg/libopenaptx/libfreeaptx are LGPL-2.1+
  (`freeaptx.c` header), and static linking into a firmware image brings LGPL
  relink obligations. **Use AOSP.**

**aptX HD.**
- Vendor `0x000000D7` (Qualcomm Technologies), codec `0x0024`.
- Codec information is 11 bytes: the same 7 as aptX, then 4 reserved bytes
  (`acl_sprint_reserved0..3`, all 0). LOSC=13.
- Encoder: AOSP `system/embdrv/encoder_for_aptxhd/`, same Apache-2.0 headers.
  - `aptxhdbtenc_encodestereo(state, int32 pcmL[4], int32 pcmR[4], int32 out[2])`
    takes **24-bit** input (AOSP sign-extends packed 24-bit) and returns two 24-bit
    codewords.
  - Each call takes 4 stereo frames and returns 6 bytes: 576 kbps at 48 kHz.
- Measured: 10930 B code, `sizeof(aptxhdbtenc)` 4840 B.
- No symbol overlap with the aptX encoder (checked with `nm`: 18 and 22 global
  symbols, 0 shared), so both link into one image.

**aptX LL.**
- Vendor `0x0000000A` (also seen as `0x000000D7`), codec `0x0002`. PipeWire
  `spa/plugins/bluez5/a2dp-codec-caps.h:170-172`.
- The aptX classic encoder in a low-latency framing. Not in the open AOSP tree.
  Gaming headsets only, and the XM3 has no LL.

**aptX Adaptive / Lossless.** Vendor `0x000000D7`, codec `0x00AD`. No source encoder
exists anywhere, so it cannot be added.

**AAC (MPEG-2/4 AAC-LC).**
- A standard codec: `AVDTP_CODEC_MPEG_2_4_AAC`. BTstack has native helpers for it
  (`a2dp_source_set_config_mpeg_aac`, `avdtp_choose_*`), so no vendor glue is needed.
- Encoder: FDK-AAC (`github.com/mstorsjo/fdk-aac`, NOTICE "Software License for The
  Fraunhofer FDK AAC Codec Library for Android"). Redistribution is allowed. Its
  conditions are:
  - keep the licence text;
  - give recipients of binaries the full source free of charge (we do that already);
  - rename a modified version to "Third-Party Modified Version of the Fraunhofer FDK
    AAC Codec Library for Android".
- **Section 3: "NO EXPRESS OR IMPLIED LICENSES TO ANY PATENT CLAIMS ... ARE
  GRANTED"**, with patent licences pointed at Via Licensing. A public repo that ships
  AAC-encoding binaries is therefore distributing an AAC encoder without a patent
  licence. That is a user decision.
- Devices: the XM3 (SBC, AAC, aptX, aptX HD, LDAC, per Sony help guide
  TP0001703175), and every Apple AirPods / Beats model, where AAC is the only codec
  better than SBC.
- Resources (estimate, unmeasured): an FDK-AAC encoder instance is on the order of
  100 KB RAM and a few hundred KB flash. Cycles on the M33 are unknown. It would run
  on core1 in place of LDAC (only one encoder is ever live), but it needs a bench
  before anyone commits.
- Alternative encoder: FAAC is LGPL (same relink caveat as libfreeaptx), and its
  quality is weaker.

**LHDC v5.**
- Vendor `0x0000053A` (Savitech), codec `0x4C35` (PipeWire caps `:197-198`).
- Encoder: the AOSP Android 17 tree (`system/audio/codecs/lhdcv5`, tag
  `android-17.0.0_r1`, per the `DBeidachazi/liblhdcv5` packaging README). Rust,
  Apache-2.0 headers ("Copyright (C) 2025, The Android Open Source Project"), with a
  C ABI in `lhdcv5BT.h`.
  - I read the headers in the packaged copy. I could not see the AOSP `main` path
    directly (gitiles history needs sign-in), so the provenance claim rests on the
    packager's README.
- Port cost: depends on `libc`, `log`, `tracing`, `tracing-subscriber`, `zerocopy`
  (`Cargo.toml`) and a float FFT (`kiss_fft.rs`). It needs a `no_std` port before it
  could link into firmware.
- Devices: some Xiaomi/Edifier/FiiO models. Not the XM3. The "LHDC" name and logo
  are tied to Savitech's licensing programme, similar to LDAC's certification note in
  our `NOTICE`.

**Opus.**
- Google A2DP vendor `0x000000E0`, codec `0x0001`. AOSP `a2dp_vendor_opus*.cc`;
  constants `A2DP_OPUS_VENDOR_ID`.
- PipeWire also has its own `0x05F1/0x1005` variant, which only PipeWire sinks accept.
- libopus is BSD-3 with royalty-free patent grants.
- Devices: almost none ship it. The XM3 does not.
- CPU: CELT at 48 kHz stereo needs float or heavy fixed point. It is the most
  expensive candidate after AAC.

**Samsung SSC.**
- Vendor `0x00000075`, codec `0x0103`.
- Encoder: only `WillyBilly06/samsung-ssc-encoder`, a reverse-engineered encoder whose
  GitHub licence is "other". PipeWire's `libscalablecodec` dependency has no public
  upstream that I could find.
- Cannot add.

**LC3plus HR.**
- Fraunhofer vendor `0x000008A9`, codec `0x0001`.
- Reference code (ETSI TS 103 634, mirror `arkq/LC3plus` `Readme.txt`): "Copyright
  licence is solely granted through ETSI Intellectual Property Rights Policy ... No
  patent licence is granted by implication, estoppel or otherwise."
- No consumer A2DP headphones support it. Cannot add in practice.

**LC3.** Not an A2DP codec. LE Audio needs LE ISO channels and a different profile
stack. Out of this epic.

**MPEG-1/2 Audio.** Standard codec `0x01`. Patents expired in 2017. Shine and LAME are
LGPL. Mandatory for no headphones and practically supported by none. Not worth a row.

**FastStream.**
- CSR vendor `0x0000000A`, codec `0x0001` (PipeWire caps `:238-239`).
- Fixed SBC parameters (48 kHz music) in a vendor wrapper, so our existing SBC
  encoder is enough.
- Only old CSR headsets support it, and we have no test device.

### 1.2 Bitrate fit over the two radios

Overhead per media packet is about 3% (H4 + ACL + L2CAP + RTP), as derived in
`.planning/design/2026-12-06-custom-board-bluetooth.md` sec. 7.

| Codec | Payload kbps | Needs | CYW43 | ESP32 @ 3 Mbaud | ESP32 @ 921600 |
|---|---|---|---|---|---|
| aptX | 384 | ~0.40 Mbps | ok (LDAC 990 already runs) | 13 % | 54 % (ok, like LDAC 330 at 46 %) |
| aptX HD | 576 | ~0.59 Mbps | ok | 20 % | **81 %, too high** |
| AAC (typ.) | 256-320 | ~0.33 Mbps | ok | 11 % | 45 % |

The air interface is not the limit for any of them: LDAC 990 already streams on both
boards.

### 1.3 Sources read

- AOSP `packages/modules/Bluetooth` `main`:
  - `system/embdrv/encoder_for_aptx/{Android.bp,README.md,include/aptXbtenc.h,src/*}`
  - `system/embdrv/encoder_for_aptxhd/{include,src}/*`
  - `system/stack/a2dp/a2dp_vendor_aptx{,_hd}{,_encoder}.cc`
  - `system/stack/include/a2dp_vendor_aptx{,_hd}_constants.h`
  - `a2dp_vendor_opus_constants.h`
- PipeWire `spa/plugins/bluez5/a2dp-codec-caps.h`, `spa/meson.build`, `meson_options.txt`.
- fdk-aac `NOTICE`. libfreeaptx `COPYING` and `freeaptx.c` header.
- `DBeidachazi/liblhdcv5` (`aosp/src/lib.rs`, `aosp/include/lhdcv5BT.h`,
  `aosp/Cargo.toml`, `aosp/Android.bp`).
- `arkq/LC3plus` `Readme.txt`.
- Sony help guide WH-1000XM3 "Supported codecs".
- BTstack 1.6.2 in pico-sdk 2.1.1: `avdtp.h`, `avdtp_source.c`, `a2dp.c`,
  `a2dp_source.c`, `bluetooth_company_id.h`.

### 1.4 Trademark and patent notes for aptX / aptX HD (public repo, binaries)

**Copyright.** Apache-2.0. Redistribution in source and binary form is fine under our
PolyForm-NC project licence. Vendor with `LICENSE` + `PROVENANCE.md`, exactly like
`firmware/vendor/libldac`.

**Patents.**
- aptX classic is a late-1980s ADPCM design. LGPL implementations of it have shipped
  in ffmpeg and in major Linux distributions since 2018.
- Apache-2.0 sec. 3 gives a patent licence from each contributor for its
  contribution.
- aptX HD (2016) is newer. I could not verify who contributed the AOSP code (the
  gitiles log needs sign-in), so I cannot say whether the contributor's patent grant
  covers Qualcomm. Residual risk is low, and Google ships both encoders in every
  Android build.

**Trademark.** "aptX" is a Qualcomm trademark. Rules:
- Show it as a plain text codec name, which is nominative use.
- Never use the logo.
- Add a `NOTICE` line: "aptX and aptX HD are trademarks of Qualcomm Technologies, Inc.;
  the encoders are AOSP's Apache-2.0 implementations".

These do not need a user decision. Flag them only if the project ever goes commercial,
where Qualcomm's aptX licensing programme would apply, just as Sony certification
already applies to LDAC (`NOTICE`).

---

## 2. aptX and aptX HD integration design

### 2.1 What the current code assumes, and where it breaks

Each item below is a real defect for a second vendor row. Nothing here is style.

1. **Only one vendor-capability slot.**
   - `s_ctx.discovered.other_*` (`a2dp.c:480-493`) holds the first matching
     `AVDTP_CODEC_NON_A2DP` SEP, and `other_offered` blocks every later one
     (`a2dp.c:3863-3877`).
   - The XM3 offers LDAC, aptX and aptX HD. With three vendor rows, only whichever
     SEP the headphone lists first gets recorded.
   - **Fix:** one discovered slot per table row:
     `struct { bool offered; uint8_t remote_seid; uint8_t info_len; uint8_t info[16]; } per_row[PL_CODEC_COUNT]`,
     matched by vendor and codec ID.

2. **Length guard drops aptX.**
   - `info_len < 8` (`a2dp.c:3856`, again at `:4050`) assumes LDAC's 8 bytes. aptX
     codec information is 7 bytes, so it is silently ignored.
   - **Fix:** guard at `< 6` (enough for the vendor identity), then let the row check
     its own length.

3. **LDAC-shaped negotiation in the generic arm.**
   - The CAPABILITIES_COMPLETE `NON_A2DP` arm (`a2dp.c:3928-3958`) tests LDAC bitmaps
     (`LDACBT_SAMPLING_FREQ_048000`, via `#include "ldacBT.h"` at `a2dp.c:96`) and
     always sends `pl_codec_ldac_negotiated_info`.
   - OTHER_CONFIGURATION (`a2dp.c:4033-4068`) decodes into
     `pl_codec_ldac_negotiated_t` unconditionally (its own comment at `:4056-4063`
     predicts this exact problem).
   - **Fix:** two new optional vtable entries on `pl_codec_t` (`codec_table.h:149-204`):
     ```c
     // NON_A2DP rows only. Given the remote's raw codec info (after the 2-byte
     // media/codec type), write the configuration to send into a STATIC buffer
     // the row owns (BTstack stores the pointer, a2dp.c:1051 in BTstack) and
     // return its length, or 0 if this row cannot accept the remote.
     uint8_t (*select_config)(const uint8_t *remote_info, uint8_t remote_len, const uint8_t **out_cfg);
     ```
     init() then receives the **raw** negotiated codec information from
     OTHER_CONFIGURATION. a2dp.c finds the row by `local_seid` (it already does at
     `:3313`), so a2dp.c needs no per-codec decode at all. `ldacBT.h` leaves a2dp.c.
     LDAC's own `select_config` and init absorb the 6/7 bitmap logic.

4. **The media header byte is written unconditionally.**
   - `slot->data[0] = (uint8_t)slot->frames;` (`a2dp.c:2151`).
   - aptX and aptX HD have **no** media payload header (AOSP `A2DP_APTX_OFFSET`,
     `A2DP_APTX_HD_OFFSET`). `header_bytes` (`codec_table.h:47`) would be 0, and this
     line would overwrite the first audio byte.
   - **Fix:** write it only when `s_ctx.frame.header_bytes == 1`.

5. **RTP is unconditional.**
   - `a2dp_source_stream_send_media_payload_rtp` (`a2dp.c:2152`).
   - aptX classic has **no RTP header** (AOSP comment "no RTP header for aptX
     classic", `A2DP_APTX_OFFSET = AVDT_MEDIA_OFFSET - AVDT_MEDIA_HDR_SIZE`).
     aptX HD has RTP.
   - **Fix:** new frame-info field `bool rtp_header`. When false, send with
     `a2dp_source_stream_send_media_packet` (BTstack `a2dp_source.h:185`,
     `avdtp_source.c:216`, plain `l2cap_send` of the payload).

6. **No per-codec packet ceiling.**
   - Packets fill to the negotiated MTU (`pl_a2dp_usable_payload`, `a2dp.c:1606`;
     `max_media_payload_size` capped at the 1030 B slot, `:4160`).
   - AOSP deliberately sizes aptX packets to fit **one 2-DH5 baseband packet**:
     672 B at 48 kHz (`aptx_update_framing_params`), and aptX HD 594-648 B. A
     ~880-1000 B packet would span two baseband packets and cost airtime.
   - **Fix:** new frame-info field `uint16_t max_payload_bytes` (0 = no cap).
     `pl_a2dp_usable_payload` takes `min(...)` with it. That function is the single
     shared computation, used by both the fill loop (`:1785`) and STREAM_ESTABLISHED
     (`:4197`), so a single edit covers both.

7. **Stream endpoints.**
   - `MAX_NR_AVDTP_STREAM_ENDPOINTS 2` (`btstack_config.h:89`), and
     `a2dp_source_create_stream_endpoint` fails for a third row (`a2dp.c:4742-4748`
     logs and skips it).
   - **Fix:** raise it to 4 (5 if AAC lands).

8. **"Degraded" means "not row 0".**
   - `s_ctx.codec != PL_CODECS[0]` (`a2dp.c:3547`, `:4335`) feeds
     `ConnectSucceeded.degraded`, which turns the hero amber.
   - With aptX in the table, an aptX-only headphone would always read amber even
     though it got the best codec it has.
   - **Fix:** degraded = the chosen row's index > the index of the first row the
     remote offered (meaning a better codec was offered but failed to configure).
     Record that index at CAPABILITIES_COMPLETE.

What already works and needs no change:
- The `set_config_other` path takes a pointer plus length (`a2dp.c:1038-1056` in
  BTstack). The `media_codec_info[8]` field (`avdtp.h:634`) is only used by
  `a2dp_source_reconfigure_stream_sampling_frequency` for standard codecs. So the
  11-byte aptX HD capability and configuration are fine.
- The "exactly 8 bytes" static-assert comment in `codec_ldac.c:43-47` overstates that
  limit. Leave it alone (no comment-only edits).

### 2.2 The aptX row (`codec_aptx.c/.h`)

**Identity.**
- `display_name "aptX"`
- `avdtp_codec_type AVDTP_CODEC_NON_A2DP`
- `vendor_id 0x0000004F`
- `vendor_codec_id 0x0001`
- `codec_id PL_CODEC_ID_APTX = 3`: allocated in `codec_table.h` next to `:142`,
  pinned forever.

**Capabilities** (7 bytes, static):
`{0x4F,0x00,0x00,0x00, 0x01,0x00, 0x10|0x02}`. 48 kHz stereo only, the same scope
rule as LDAC (`codec_ldac.c:23-34`): UAC2 is 48 kHz only.

**select_config.**
- Accept only if `remote_len >= 7`, the identity matches, `remote[6] & 0x10` and
  `remote[6] & 0x02`.
- Output the same 7 bytes from a static buffer.

**init.**
- Check the configuration (`len >= 7`, byte 6 == `0x12`).
- `aptxbtenc_init(&s_state, 0)` on a statically allocated
  `static uint8_t s_state[4588]` aligned to 8. Size it with a `_Static_assert` against
  a value the vendored header exposes, or call `SizeofAptxbtenc()` at init and fail if
  it is larger than the buffer.
- Output:
  - format {48000, 2, 16}
  - frame: `pcm_frames_per_encoded_frame = 112`, `encoded_frame_bytes = 112`,
    `header_bytes = 0`, `rtp_header = false`, `max_payload_bytes = 672`,
    `self_packetising_frames_per_packet = 0`, `nominal_bitrate_bps = 384000`,
    `worst_case_encode_us = 1600` (bench max 1352 µs loaded, plus margin; see 2.5a).
  - 112 frames is 28 encoder calls producing 112 B. 6 blocks make exactly AOSP's 672 B
    packet (14 ms), and a2dp.c's existing fixed-size path computes
    `frames_per_packet = 672/112 = 6` (`a2dp.c:4195-4199`) with no new logic.
  - It is also within `s_pcm_scratch[256*2]` (`a2dp.c:1032`) and gives about 429
    calls/s, close to SBC's 375.

**encode.**
- For each group of 4 frames, de-interleave into `uint32_t pcmL[4], pcmR[4]`.
  **Copy AOSP's feed exactly:** `pcmL[i] = (uint16_t)sample` (zero-extended,
  `aptx_encode_16bit`).
- Call `aptxbtenc_encodestereo`.
- Write `out[0..3] = L>>8, L, R>>8, R` (big-endian per channel, AOSP lines
  `data_out[*data_out_index + 0..3]`).
- Return `{ok, 112, frames_emitted=1, payload_complete=false}`.
- Contract (`codec_table.h:182-189`): no allocation, no logging.

`deinit`: no-op. `apply_pending_tuning`: NULL (fixed bitrate).

### 2.3 The aptX HD row (`codec_aptx_hd.c/.h`)

**Identity.**
- `"aptX HD"`: 7 chars, which fits telemetry `CODEC_WORD_CAP = 8`
  (`core/src/app/telemetry.rs:155`). `helvB24_tf` has lowercase glyphs
  (`core/src/render/theme.rs:199-201`).
- Vendor `0x000000D7`, codec `0x0024`.
- `PL_CODEC_ID_APTX_HD = 4`.

**Capabilities** (11 bytes): `{0xD7,0,0,0, 0x24,0x00, 0x12, 0,0,0,0}`.
`select_config` needs `remote_len >= 11` and outputs the same 11 bytes.

**init.**
- 4840 B static state.
- Frame: `pcm_frames_per_encoded_frame = 108` (27 calls, 162 B),
  `encoded_frame_bytes = 162`, `header_bytes = 0`, `rtp_header = true`,
  `max_payload_bytes = 648`, `nominal_bitrate_bps = 576000`.
- 4 blocks make exactly AOSP's 648 B HD packet (9 ms), and 648+12 RTP+4 L2CAP = 664
  fits 2-DH5 (679).

**encode.**
- Input `pcmL[i] = (int32_t)sample << 8` (16-bit placed in 24-bit; AOSP
  sign-extends 24-bit packed input).
- Output per channel: bytes 2,1,0 of the 32-bit LE codeword (big-endian 24-bit),
  L then R (AOSP `a2dp_vendor_aptx_hd_encoder.cc:371-376`).

**Board gate.**
- Register the row only when the link can carry it. Generalise `PL_BT_LDAC_MAX_KBPS`
  (`board.h:38-39`, `:112`) into a link cap, for example `PL_BT_LINK_MAX_KBPS`, keeping
  the old name as an alias.
- A fixed-rate row with `nominal_kbps > cap` (cap != 0) is left out of
  `PL_CODECS`, using a compile-time `#if` in `codec_table.c`. A runtime check is not
  needed because the cap is compile-time.
- Effect: on the 921600/330 build both aptX rows drop out (384 > 330 as well). That is
  acceptable, because 921600 is the legacy ESP32 image.

### 2.4 Preference order (`codec_table.c:16-19`)

`LDAC, aptX HD, aptX, SBC` (AAC would go between aptX and SBC if approved).
- LDAC stays first: it has ABR and its top rate is highest.
- aptX HD comes before aptX because its rate is strictly higher with the same latency
  class.
- SBC stays last, as required (`codec_table.h:206-208`).

The `.preference` fields are documentation only. Array order is what a2dp.c walks.

### 2.5 Encoder placement, ring and pacing

**Placement.** The rows are driven by the same `pl_a2dp_fill` on core1
(`PL_ENCODER_ON_CORE1` default ON, `firmware/CMakeLists.txt:535`). Nothing in the fill
loop is codec-specific: it reads `pcm_frames_per_encoded_frame`, calls `encode`, and
seals by capacity (`a2dp.c:1785-2010`).

**SRAM.** Put both libraries' `.text`/`.rodata` in SRAM with the same `objcopy
--rename-section .text=.time_critical...` step used for libldac
(`firmware/CMakeLists.txt:317-329`; root cause in `2026-09-23-core1-encoder-default.md`).
- About 18.4 KB of code plus 9.4 KB of state.
- Measured headroom on the current Pimoroni build: `__bss_end__` 0x20052E70 to
  `__HeapLimit` 0x20080000, which is about 184 KB.
- AOSP's sources trigger gcc `static used in non-static inline` warnings (seen when
  compiling here). Vendor unmodified and add `-Wno-...` for that target only.

**Pacing and RTP.**
- aptX classic has no RTP, so `rtp_next` (`a2dp.c:1670-1671`) is simply unused on the
  wire. It still advances, which is harmless.
- aptX HD RTP timestamps are in samples: `frames * pcm_frames_per_encoded_frame`. That
  is already correct.

**Tx queue.** `frames_per_packet` and the tx-queue-depth check work unchanged because
both rows are fixed-size.

**ABR.** Only LDAC has ABR (`a2dp.c:3051` gates on `PL_CODEC_ID_LDAC`). The aptX rows
leave `apply_pending_tuning` NULL.

### 2.5a Core1 budget after the step 3 bench (2026-12-08, bead pico-link-2tc2.4)

**Measured** (Pimoroni, 150 MHz, core1, encoder `.text`/`.rodata` in SRAM, -O3,
4000 never-repeating blocks, de-interleave + packing included):

| | block | idle avg / max | core0 loaded avg / p99 / max |
|---|---|---|---|
| aptX | 112 fr, 2333 µs | 1238 / 1247 µs | 1315 / 1338 / 1352 µs (58 %) |
| aptX HD | 108 fr, 2250 µs | 1232 / 1239 µs | 1324 / 1350 / 1362 µs (61 %) |

The original pass line ("worst < 25 % of block", step 3) failed by more than 2x.

**Where 25 % came from: nowhere load-bearing.** It was an expectation written into
step 3 ("aptX is light") with no budget derivation behind it. Nothing in the firmware
depends on it. The constraints that do exist are:

1. Quiesce handshake: `PL_A2DP_CORE1_FILL_BUDGET_US (2000) +
   PL_A2DP_WORST_CASE_ENCODE_US_MAX (2000) + PL_DSP_WORST_CASE_US (300) <
   PL_A2DP_QUIESCE_TIMEOUT_US (5000)` (`a2dp.c:2652`). Any encode call must stay
   under 2000 µs. aptX worst 1362 µs fits.
2. Real time: encode + DSP + fill overhead per block must stay below the block.
   Core1 runs only the encoder and the DSP stage (UI/display, USB and Bluetooth are
   core0; HFP/mSBC never coexists with A2DP streaming). DSP worst is 300 µs by
   declaration, about 135 µs for 10 bands + crossfeed by estimate
   (`2026-09-25-dsp-effects-stage.md:66`). Estimated live duty: 1350 + 150 ≈ 1500 µs
   of 2333, about 65 %; worst declared 1600 + 300 = 1900 µs, still under 2250.
3. Catch-up headroom: `PL_A2DP_CATCHUP_K = 2` is a cap, not a guarantee. aptX
   gives about 1.5x real-time capacity (LDAC 990 gives about 2.8x: ~945 of 2667 µs,
   35 %). A 100 ms stall retires in about 200 ms instead of 100 ms. With the
   freshness-first ring policy that is a few dropped frames, not a fault.

**Is the bench trustworthy?** Yes. Clock 150 MHz, Release `-O3`, archives contain only
`.time_critical.*` sections and no libgcc helper calls (`nm -u`: only the encoder's
own internal functions and `memset`, which is init-only). p99 and max sit within
10 µs of the mean, so the cost is data-independent and the synthetic input does not
hide a worst case. The core0-loaded delta (+6-10 %) is SRAM/bus contention, as
expected.

**Is it implausibly slow?** No. 1240 µs per block is about 6600 cycles per
`encodestereo` call, about 825 cycles per sample per channel. Per call and channel the
AOSP code does four 32-tap QMF convolutions, four subband predictors (24/12/6/12-tap
zero filters with sign-sign coefficient updates, 64-bit accumulation) and four
table-search quantisers with distortion penalties. A naive op count puts that at about
half the measured figure; 2x over a naive count is normal for branchy C on an M33. No
order-of-magnitude defect (flash tables, int64 helpers, debug build) exists to fix.

**Verdict: proceed as is.** No optimisation gates steps 4-7. One optional, one-flash
experiment if core1 headroom is ever needed: build the two aptX archives with `-O2`
and with `-O3 -funroll-loops` and re-run `PL_DIAG_APTX_BENCH`. Do not hand-optimise
vendored AOSP code; that loses the verbatim-vendoring property.

**New pass criteria (replace "< 25 %"):**
- Bench (done): loaded worst per block <= 1600 µs (`worst_case_encode_us`), and
  1600 + `PL_DSP_WORST_CASE_US` < block (1900 < 2250). Met.
- Live, step 6/7 hardware round, with the heaviest effects preset (10-band EQ +
  crossfeed) active: `enc_max_us` < 1600, `stop_core1_budget`/s about 0 in steady
  state, `ovr_frames` 0, `resync_drops` within the LDAC baseline, `pkt_sent`
  non-zero. Failing this, not the bench, is the do-not-ship trigger.
  **Superseded by 2.5b** (two of these criteria were miscalibrated).

### 2.5b Ruling after the step 6 live round (2026-12-08, bead pico-link-2tc2.7)

**Measured live** (Pimoroni, forced aptX, XM3 preset / DSPPROG 2, 190 s): enc mean
1343 / max 1636-1640 µs (also 1640 with no effects), DSP mean 423, win max 497, one
841 µs block at a program change (crossfade runs both programs).
`stop_core1_budget` about 1/s with effects, 0 without. ovr 0, resync_drops 0, und 0,
pkt_fail 0, quiesce_timeouts 0, tx_depth_max 1. LDAC 990 with the same preset:
258 budget hits in 120 s, also with ovr 0 and resync 0.

**Two 2.5a criteria were wrong, not the codec.**
- `stop_core1_budget` is a deferral counter, not a fault. On a hit, `pl_a2dp_fill`
  breaks out of its loop between units. `samples_owed` is kept and the next core1
  iteration carries on (`a2dp.c` stop_core1_budget site). Nothing is dropped. The
  check only trips after two units totalling 2000 µs or more with a third still
  owed, i.e. while catching up after a gap. aptX with DSP costs ~1766 µs per unit,
  so any catch-up of 3+ units trips it. It costs audio only if catch-up can never
  finish, and that shows up as `ovr_frames`/`resync_drops`, which were both 0. The
  same goes for LDAC's bursty hits. Not a pre-existing defect and not worth raising
  in priority.
- Under core1, `worst_case_encode_us` drives no runtime logic. The dwell budget
  that reads it is compiled out, and B_tick only sizes the queue (a larger value
  gives fewer slots). Its one real role is the hand-mirrored
  `PL_A2DP_WORST_CASE_ENCODE_US_MAX` (2000, LDAC). aptX at 1640 is under that.
  `enc_max_us < 1600` was a check of the declaration's honesty, and live
  contention adds ~290 µs over the bench. The declaration is the thing to fix.

**Real-time duty** is the constraint that matters: aptX mean (1343 + 423) / 2333 is
76 %, and worst (1640 + 497) = 2137 µs is still under the 2333 µs block. That is
about 1.3x catch-up headroom, enough with the freshness-first ring.

**Ruling: ship aptX with corrected declarations.**
- `codec_aptx.c` (and the step 7 HD row): `worst_case_encode_us` 1600 -> 1700.
  Step 7 must re-measure HD live against 1700.
- pico-link-7max (separate, not gating this bead): `PL_DSP_WORST_CASE_US` 300 ->
  1000. That covers the 841 µs crossfade block, which runs inside
  `pl_dsp_rt_process` and so counts toward the quiesce bound. Then 2000 + 2000 +
  1000 = 5000 fails the strict `<`, so also raise `PL_A2DP_QUIESCE_TIMEOUT_US`
  5000 -> 6000. That is a core0 spin bound on a rare stop/swap path, and the only
  cost is up to 1 ms longer before a wedged core1 is declared. Real worst-case
  today (two aptX units with a crossfade, ~4960 µs) is just under 5 ms, so this is
  margin, not a live bug.
- Optional, low priority: print the stop_core1_budget WARNING only when
  `ovr_frames` or `resync_drops` also rose in the same window. As it stands it
  costs console bandwidth for a benign event.

**Replacement live pass criteria (steps 6/7):** heaviest preset active;
(enc_mean + dsp_mean) / block < 85 %; enc_max + dsp win max < block;
`ovr_frames` 0; `resync_drops` within the LDAC baseline; `quiesce_timeouts` 0;
`pkt_sent` non-zero; enc_max below the row's declared `worst_case_encode_us`.
`stop_core1_budget` is reported, but it is not a criterion.

### 2.6 Volume and effects

DSP runs on PCM before encode, per block, independent of codec:
`pl_dsp_rt_process(s_pcm_scratch, pcm_frame_count)` (`a2dp.c:1947`). AVRCP absolute
volume is codec-independent. aptX HD's extra 8 bits are zero, because the source is
16-bit UAC2. No change.

### 2.7 UI, web and telemetry strings

- The codec word is an opaque string from `row->display_name`
  (`pl_a2dp_emit_codec_changed`, `a2dp.c:3355`), wire-capped at 8 B. "aptX" and
  "aptX HD" fit.
- Core checks for the literal "LDAC" only to gate LDAC-only features:
  - `fold.rs:484` clears `ldac_live_kbps`;
  - `telemetry.rs:537` decides adaptive / live kbps.
  - For aptX this correctly falls back to `nominal_bitrate_bps / 1000`, showing a
    steady 384 or 576.
- Device page `CODEC` row is read-only with the live word (`device_page.rs:141-152`).
- The web uses `codecWord` free-form (`web/src/home/HomeApp.tsx:71`). Nothing in web or
  core enumerates the set of codecs. No code change is needed, only fixtures and
  screenshots:
  - hero "aptX HD" at 240 and 320 width, zoomed, as required by CLAUDE.md
    render-verification discipline;
  - one web snapshot test with `codecWord: "aptX HD"`.

### 2.8 Persisted codec preference and backup compatibility

- The flash record has `codec_id` (`persist.c:103`, `:371`), but nothing reads it
  during negotiation (`a2dp.c:3331` `pinned_codec_id_unused`).
- The backup image does not carry it at all (`core/src/app/backup.rs:36` device layout
  is addr / name / mru / ldac_quality / preset).
- New IDs 3 and 4 are therefore additive:
  - no migration;
  - no backup format change;
  - old firmware reading a record with 3 or 4 gets NULL from
    `pl_codec_table_find_by_id`, which means Automatic (`codec_table.c:25-35`).
- `pl_persist_save_device_now(..., ldac_negotiated)` (`a2dp.c:4313`) stays
  LDAC-specific. That is correct: it feeds the LDAC-seen quality row.
- Update `firmware/tests/stub_codec_rows.c` and `test_codec_id_stability.c` with the
  two new pinned IDs.

### 2.9 Hardware verification with the XM3

The XM3 offers LDAC, so automatic order picks LDAC. Verification therefore needs:

1. **Step 1 probe (seconds).**
   - Log each OTHER_CAPABILITY vendor/codec ID plus its raw info bytes.
   - Expect three lines: `0x012D/0x00AA` (8 B), `0x004F/0x0001` (7 B),
     `0x00D7/0x0024` (11 B).
   - Andreas's Sony app setting "Priority on sound quality" may matter. If aptX lines
     are missing, toggle it.
   - This confirms the SEPs exist before any encoder work.
2. **Forced codec (step 4).**
   - Compile option `-DPL_DIAG_FORCE_CODEC_ID=<n>`: CAPABILITIES_COMPLETE tries that
     row first and then falls through the normal order.
   - Diagnostic builds only, the same pattern as `PL_DIAG_LDAC_BENCH`
     (`firmware/CMakeLists.txt:216`).
3. **Pass criteria per codec** (each "works / doesn't" check is a short hardware
   round, per Andreas's caps):
   - console `codec aptX 48000` / `aptX HD`;
   - panel hero reads the word, no amber;
   - clean audio by ear for 60 s of music;
   - `pl_a2dp_report`: `pkt_fail` 0, `resync_drops` within the LDAC baseline, core1
     `enc_max_us` below `worst_case_encode_us`.
   - A non-zero `pkt_sent` is required. Zero means the test did not run.
4. **Regression:** unforced build still negotiates LDAC on the XM3 and SBC on a
   SBC-only device.

---

## 3. Implementation steps (bead-sized, in order)

Each step builds both boards (`pimoroni_pico_plus2_w_rp2350`, `pico_link_hw`). Hardware
steps run after the board is free (one agent per board).

1. **Vendor-capability probe log.**
   - Log vendor ID, codec ID, length and raw bytes for every OTHER_CAPABILITY event,
     before the match loop (`a2dp.c:3838-3880`).
   - Hardware: connect the XM3 and record the SEP list into the bead.
   - About 10 lines. De-risks everything below.
2. **Vendor the AOSP aptX + aptX HD encoders.**
   - Create `firmware/vendor/aptx/` holding `encoder_for_aptx/` and
     `encoder_for_aptxhd/`, verbatim, with `PROVENANCE.md` (AOSP commit hash),
     `LICENSE` (Apache-2.0) and a `NOTICE` line plus the trademark line in the top-level
     `NOTICE`.
   - CMake: static libraries `pl_aptx_enc` and `pl_aptxhd_enc`, with the SRAM-rename
     step cloned from libldac (`CMakeLists.txt:317-329`) and the warning flag scoped to
     these targets.
   - No row yet.
   - Pass: both boards link, and the map shows the code in `.time_critical`.
3. **On-target encoder bench.**
   - Add `aptx_bench.c` under a new `PL_DIAG_APTX_BENCH` option, mirroring
     `ldac_bench.c`.
   - Measure µs per 112-frame aptX block and per 108-frame HD block, on core1 and from
     SRAM.
   - ~~Pass: worst case < 25 % of block duration~~ (superseded 2026-12-08: the 25 %
     line had no derivation; it failed at 58 % / 61 %). Pass: see 2.5a. Result: met,
     `worst_case_encode_us = 1600` for both rows.
   - Board time: one flash, one read.
4. **Packet-shape seam** (no new codec; must not change SBC/LDAC on the wire).
   - Add `rtp_header` and `max_payload_bytes` to `pl_codec_frame_info_t`.
   - Gate the header write (`a2dp.c:2151`) and choose the send call (`:2152`).
   - `min` cap in `pl_a2dp_usable_payload` (`:1606`).
   - SBC and LDAC rows set `rtp_header = true`, `max_payload_bytes = 0`.
   - Add the `PL_DIAG_FORCE_CODEC_ID` option to the negotiation walk.
   - Host test for the cap arithmetic.
   - Hardware: LDAC and SBC regression on the XM3.
5. **Negotiation generalisation** (no new codec).
   - Per-row discovered slots replacing `other_*` (`a2dp.c:480-493`, `:3863-3877`).
   - Guard `< 6` (`:3856`, `:4050`).
   - `select_config` vtable entry; LDAC moves its bitmap check and
     `pl_codec_ldac_negotiated_info` behind it.
   - Raw codec information passed to init via OTHER_CONFIGURATION (`:4033-4068`).
   - Drop `ldacBT.h` from a2dp.c (`:96`).
   - `MAX_NR_AVDTP_STREAM_ENDPOINTS` 2 → 4 (`btstack_config.h:89`).
   - "degraded" = chosen index > first-offered index (`:3547`, `:4335`).
   - Host test: a pure helper that matches a list of remote SEP infos against a table.
   - Hardware: LDAC regression.
6. **aptX row.**
   - `codec_aptx.c/.h`, `PL_CODEC_ID_APTX = 3`, table order `LDAC, aptX, SBC`.
   - Link-cap gate (`board.h`).
   - Update stub rows and the ID-stability test.
   - Hardware: forced aptX on the XM3 against the 2.9 pass criteria. Unforced LDAC still
     wins.
7. **aptX HD row.**
   - `codec_aptx_hd.c/.h`, `PL_CODEC_ID_APTX_HD = 4`, order `LDAC, aptX HD, aptX, SBC`,
     link-cap gate (576).
   - Hardware: forced aptX HD on the XM3. Then confirm the 921600/330 build compiles
     both aptX rows out (boot log of the table).
8. **UI / web proof** (Tess).
   - Hero, Home and device-page screenshots with "aptX" and "aptX HD" at 240x240 and
     320x240, inspected zoomed and committed.
   - A web test fixture with `codecWord: "aptX HD"`.
   - No production code is expected. If the hero width overflows, that becomes a Fern
     issue.
9. **(Optional, needs Uma + Ada) codec picker.**
   - Wire the persisted `codec_id` into the negotiation walk (pinned row first, then
     automatic order; this replaces the step 4 diagnostic for users).
   - Turn the device page `CODEC` row into an Action with a picker listing the codecs
     both sides support.
   - Web equivalent.
   - The pin wins, following the LDAC quality ruling
     (`2026-09-07-ldac-abr-control-loop.md`).
   - This is the only way a user with an LDAC headphone can choose aptX on purpose.

Follow-ups outside the aptX path, each needing the user decision in section 0 first:
- AAC row: FDK-AAC vendoring, then a bench, then a row using BTstack's native
  MPEG-2/4 AAC helpers.
- aptX LL / FastStream rows: only if a test headphone exists.
- LHDC v5: only after a `no_std` port spike.
