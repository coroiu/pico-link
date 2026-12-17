# 96 kHz as an opt-in setting inside Standard and Compatible (pico-link-f1rf.16)

Ada, 2026-12-17. Status: Proposed. Base: origin/main 30e045d5 (v0.19.0).
Replaces the separate Hi-res USB class (usb_class 3, shipped in v0.19.0) with a
setting, default OFF, under which Standard (UAC2) and Compatible (UAC1) both
advertise 48 and 96 kHz. The host picks the rate and can move between them.

Andreas's constraints (bead comments): default OFF; "safe on a weak link" only
means the connection can still be established, more drops at 96 kHz are fine
for now; no effort on backwards compatibility beyond what is free.

Markers: [V] verified in code at the cited line, [I] inferred, [U] unverified
host behaviour, needs a hardware check (no claim is made about it here).

## 0. Decisions in one table

| Question | Decision |
|---|---|
| Wire/persist model | **Reuse usb_class values.** 3 = Standard + 96 kHz (today's Hi-res, re-meant), **4 = Compatible + 96 kHz** (new). No new PL:S key, op, backup key or record. |
| UAC2 | One streaming alt, EP 388 B, clock RANGE with two discrete subranges (48000, 96000), SET_CUR accepts either. |
| UAC1 | One streaming alt, Type I format with bSamFreqType 2 (48000, 96000), EP 388 B, CS endpoint declares the sampling-frequency control. |
| Host rate change | **No Bluetooth restart, ever.** Ring flush + converter path switch on core0, ~30 ms gap. |
| LDAC rate | Fixed per connection by **setting + sink caps**, not by the host rate: ON and sink has 96k = LDAC 96k for the whole connection. New 48->96 interpolator covers a 48 kHz host. |
| Apply | Re-enumeration reboot through the existing trial machine (op 27), same as a class switch. |
| Crash-revert | Kept, generalised: drop the 96 kHz flag (3->2, 4->1), never change Standard/Compatible. |
| Migration | Free: a committed 3 already means "Standard + 96 kHz". |
| Memory | < 1 KB new; the 64 KiB ring storage is already reserved. |

## 1. UAC2 (Standard + 96 kHz, value 3)

Facts [V]:
- The clock entity is host-programmable (`AUDIO_CTRL_RW << CLK_FRQ`,
  usb_descriptors.h clock source line in `TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESCRIPTOR`).
  Rates are not in the UAC2 descriptor at all: they are the GET RANGE reply,
  usb_audio.c:116-124, today one subrange (`N_SAMPLE_RATES 1u`, usb_audio.c:37).
- SET_CUR SAM_FREQ: usb_audio.c:143-151, Hi-res STALLs anything but 96000.
- TinyUSB 0.18 (pico-sdk 2.1.1) allocates ISO DPRAM once at open, sized to the
  **largest wMaxPacketSize over every alt setting** of the function
  (audio_device.c:1755-1821, `TU_MAX(...)`), then `dcd_edpt_iso_activate` per
  alt only re-points (audio_device.c:2009, dcd_rp2040.c:504-513).
  `ep_out_sz` follows the active alt's descriptor (audio_device.c:2054).
- `CFG_TUD_AUDIO_FUNC_1_MAX_SAMPLE_RATE 96000` with PL_HIRES_USB (default ON,
  CMakeLists.txt:1182) already sizes the EP buffer 388 and the SW FIFO 1552
  (tusb_config.h:126-145).

Design:
- **One alt setting, wMaxPacketSize 388** (the existing `usbd_desc_cfg_hires`,
  usb_descriptors.c:322-336, unchanged). A second alt for 48 kHz buys nothing:
  UAC2 selects the rate on the clock, not the alt, and DPRAM is the max anyway.
  The host reserves 388 B/frame even at 48 kHz; the FS periodic budget is
  388 + mic 34 = 422 B of ~1350 B [V arithmetic].
- RANGE replies two subranges, ascending: {48000,48000,0}, {96000,96000,0}
  (`N_SAMPLE_RATES` becomes a function of the class). GET CUR returns the
  current rate, 48000 until the host sets one.
- SET_CUR accepts 48000 and 96000, STALLs anything else, and **latches the
  requested rate** for the switch in sec 3 (it never touches the ring from the
  control callback).
- OFF (value 2): byte-identical to today's Standard (196 B EP, one subrange).
  The descriptor checker pins this.
- Host behaviour [U, prove in H6]: macOS AppleUSBAudio lists both rates in Audio
  MIDI Setup and lets apps (Apple Music lossless) switch per track; which rate a
  fresh device starts on is unknown. Windows usbaudio2.sys offers both in the
  Sound panel "Default format"; shared mode stays on the chosen rate. iOS and
  Android: unknown.

## 2. UAC1 (Compatible + 96 kHz, value 4)

Facts [V]: UAC1 rates are in the descriptor: Type I format, one discrete
48000 (usb_descriptors.h:229), and the CS ISO endpoint declares no
frequency control (usb_descriptors.h:233). The endpoint request handlers
(usb_audio.c:282-302) answer GET_CUR with a fixed per-endpoint rate and accept
only that rate on SET_CUR (uac_req_logic.h:81-99).

Design:
- One streaming alt. Type I format grows 11 -> 14 B: bSamFreqType 2,
  tSamFreq 48000 then 96000. 48000 first, so a host that takes "the first rate"
  lands on 48 [U].
- CS ISO endpoint bmAttributes bit 0 = 1 (Sampling Frequency control). Without
  it a conforming host has no way to choose between two rates.
- EP wMaxPacketSize 388 (96 x 4 + one extra frame, the same rule as 196 at 48k).
  FS ISO max is 1023 B per endpoint, so it fits; per frame 388 + mic 34 [V arithmetic].
- GET_CUR/SET_CUR on the speaker endpoint become rate-aware: SET accepts 48000
  and 96000 and latches like UAC2; the mic endpoint stays 16000 only.
- Function length +3 B; `PL_UAC1_SPEAKER_DESC_LEN` and the checker's
  `UAC1_FUNCTION` bytes get a 96 kHz variant. Value 1 (OFF) stays byte-identical.
- bcdDevice: bit 6 (0x0040) now means "96 kHz offered", bit 7 UAC1, so value 4
  is 0x01C5/0x01C6 (usb_descriptors.c:117-122 pattern). Windows keys its
  descriptor cache on bcdDevice, so every variant needs its own.
- DPRAM: the speaker EP rounds to 448 B instead of 256 (dcd_rp2040.c:69-82,
  64-byte rounding) = +192 B, the same delta the v0.19.0 Hi-res set already
  carries; well under the 3712 B `epx_data` (check_usb_descriptors.py:31).
- Host behaviour [U, all unverified]: macOS UAC1 multi-rate with the endpoint
  control is standard. Windows usbaudio.sys handles discrete multi-rate UAC1
  devices at FS (96k/16-bit DACs exist), unproven for us. PS5 and other
  consoles: unknown whether they SET 48000 or choke on two rates. This is the
  one real risk of value 4. It is opt-in, the trial machine reverts a host
  that never sends an audio request, and the device screen can turn it off.
- Defensive diagnostic (not a rate source): count packets whose size says the
  other rate (192±4 vs 384±4) as `rate_mismatch`. A host that streams 96k
  without a SET_CUR shows up there instead of as noise.

## 3. Runtime rate change

**Why not restart the stream.** LDAC is chosen at SET_CONFIGURATION. BTstack's
`a2dp_source_reconfigure_stream_sampling_frequency` handles SBC/MPEG/AAC/ATRAC
only, not vendor codecs (btstack a2dp_source.c:242-280) [V], and our own codec
change is a full reconnect (bt.c:2687-2707, PL_BT_PENDING_RECONNECT) [V].
Apple Music changes the device rate per track [U], so "restart on rate change"
means a 2-3 s reconnect between tracks. Rejected.

**Rule: the codec rate is fixed for the connection; the host rate only moves the
converter in front of it.**

| Setting / sink | Codec rate | Host 48 | Host 96 |
|---|---|---|---|
| OFF, any sink | 48 | direct | (not offered) |
| ON, LDAC sink with 96k (caps byte 6 & 0x04) | 96 | **48->96 interpolator (new)** | direct |
| ON, LDAC 48-only, SBC, AAC, aptX/HD | 48 | direct | 96->48 decimator (exists, decim96.c) |

- The interpolator is decim96's mirror: same half-band taps (decim96.c odd
  Q15 table), zero-stuffed polyphase, ~16 MAC per output sample per channel,
  same SRAM placement. 96 kHz LDAC carrying 48 kHz content is a transient path,
  not the "placebo feature" rejected in 2026-12-15-ldac-96khz sec 0: it exists so
  a host rate change never touches the radio. Cost: a user who opts in and plays
  48 kHz pays the LDAC-96k encode cost and its weak-link drop rate (f1rf.15).
  Andreas accepted the drops; the help text tells users to leave it off unless
  their music is 96 kHz.
- `rate_path_logic.h:21-33` gains `PL_RATE_PATH_INTERP_48_96` (ring 48, codec 96,
  1 ring frame -> 2 codec frames). The a2dp.c:1808 fill branch handles it; the
  quiesce _Static_assert at a2dp.c:2770 must also cover one interpolator block.
- **LDAC selection must stop reading the ring rate** [V trap]:
  `pl_ldac_local_caps_byte6(pl_pcm_rate_hz())` (codec_ldac.c:84) is evaluated at
  SEP registration, when the ring is still 48 kHz, so it would never advertise
  96k under the new model. `pl_ldac_select_fs_byte` (codec_ldac.c:93) and
  `pl_ldac_fs_usable` (codec_ldac.c:510) likewise. All three take the **offered
  max rate** (96000 when this boot's class is 3 or 4, else 48000).
- DSP and encoder run at the codec rate, which never changes inside a
  connection, so no DSP program swap at a host switch.

**Switch sequence** (producer = USB ISR: `tud_audio_rx_done_pre_read_cb` is
called from `audiod_xfer_isr`, audio_device.c:877 [V]; consumer = core1 fill):
1. Control callback (UAC2 SET_CUR clock, UAC1 SET_CUR endpoint): if the rate
   differs from the ring's, store it in `s_rate_pending` and set
   `s_rate_switching`. The ISR push path drops packets while that flag is set
   (count `rate_switch_drops`). No ring access here.
2. Superloop (core0), next iteration: `pl_a2dp_core1_quiesce_and_wait` (bounded
   5 ms, a2dp.c:2734); USB IRQ off for the O(1) part:
   `pl_pcm_set_rate_hz(new)` (pcm_ring.c:68-77; drop its "boot only" contract:
   capacity 32 KiB at 48, 64 KiB at 96 out of the static 64 KiB storage; head
   and tail reset), reset decim/interp history, reset drain servo and
   host_clock_ref accumulators, clear `s_rate_switching`; IRQ on.
3. A2DP state goes to PRIMING with the existing flush accounting
   (`flush_frames += pl_pcm_reset()` pattern, a2dp.c ~5144); core1 resumes;
   the next fill picks the path from `pl_rate_path(ring, codec)`.
   Audible result: one ~30 ms re-prime gap. The AVDTP stream stays open.
4. Works whether the host sets the rate on alt 0 (the usual order [U]) or while
   alt 1 is streaming: the flag makes both the same.
- Every consumer of `pl_pcm_rate_hz()` / `pl_pcm_bytes_per_ms()` must read it
  live, not cache it at boot (fault.c supply level, usb_audio.c short-packet
  count, drain_servo, host_clock_ref, voice_dsp's HFP decimator ratio). H1
  audits them; any boot-time copy is a bug.
- main.c:613 sets the ring to 48000 at every boot (the host decides afterwards).

**Ring sizing** (f1rf.9, 2026-12-15-hires-memory-plan sec 2a): unchanged. The
static 64 KiB storage exists under PL_HIRES_USB; capacity tracks the current
rate (170 ms either way). Nothing new to find.

## 4. Fate of the v0.19.0 Hi-res pieces

| Piece | Fate |
|---|---|
| usb_class value 3 | Kept, re-meant "Standard + 96 kHz". Descriptor bytes unchanged; only the RANGE/SET_CUR answers widen. Users who committed 3 migrate with no code. |
| value 4 | New: "Compatible + 96 kHz". |
| PL:S:12 record, op 27, backup key 9 | Unchanged layout; carry 1..4. |
| GET_INFO modes mask | Bit 3 = accepts value 3 (as today); **bit 4 = accepts value 4**. The web shows the 96 kHz switch under a class only when that class's 96 bit is set. |
| Trial machine (53wk) | Unchanged; a 96 kHz toggle is a class switch to the paired value. |
| Crash-revert (f1rf.10, usb_class_logic.h:222-252, boot_health.c) | Generalised from `== HIRES` to "has the 96 flag": two early crashes drop the flag (3->2, 4->1), keep the class. f1rf.13 (pure hang not counted) stays open as is. |
| Device UI "Hi-res" row (core/src/app/usb_class.rs:78) | Removed. USB audio page: Standard / Compatible plus one 96 kHz switch. Revert notice names "96 kHz", not "Hi-res". |
| Web UsbModeCard | Same shape as the device. |
| Old web on new firmware | Its "Hi-res" option sends 3 = Standard + 96: still correct. |
| New web on v0.19 firmware | No bit 4, so no switch under Compatible; under Standard the switch sends 3 = v0.19 Hi-res (96-only). Acceptable. |
| Downgrade to v0.19 with committed 4 | v0.19 treats 4 as unknown and runs UAC2 (usb_class_logic.h:7-14). A console user who downgrades loses Compatible until they pick it again. Accepted (no backwards-compat work, per Andreas). |
| f1rf.11 leftovers | Current sample rate in telemetry rides H4 (needed for the Home rate anyway); `restoreNoHires` and the "48 kHz" wrap are superseded by the new copy. |

Value encoding is a two-axis product squeezed into one enum. Cheap and right
for two axes; code must go through `pl_uc_class_base(v)` / `pl_uc_class_96k(v)` /
`pl_uc_class_compose(base, hi)` (C) and the Rust mirror, never a raw `== 3`.
If a third axis appears (24-bit, 44.1 kHz), move PL:S:12 to a bitfield then.

## 5. Setting, op, apply

- No new record: the setting is the 96 flag of the committed class.
- Device: toggling it confirms, then requests the paired class value through
  `pl_usb_class_request_switch` (usb_class.h:79): trial boot, re-enumeration,
  commit on the host's first audio request, revert after 2 failed attempts.
  User-initiated: never blocked by streaming (the sound cuts for the reboot).
- BLE/host: op 27 with the paired value. Over BLE the only guard is the 60 s
  uptime rule (`PL_UC_BLE_MIN_UPTIME_MS`). **That relaxation is on branch
  bd-pico-link-l838.16 (96d86b44), not on main**: it must merge first or this
  work inherits the old streaming/trial refusals.
- Backup key 9 restores 1..4 as a trial; a value the image lacks is "no change".

## 6. Memory (custom board, free 11420 release / 8660 debug-remote)

New: interpolator history 62 frames x 4 B = 248 B plus ~0.3 KB SRAM code;
UAC1 96 descriptor +3 B and its checker copy; RANGE reply +12 B stack. Ring,
EP buffer and SW FIFO are already sized by PL_HIRES_USB. Total < 1 KB; the
build's stack/bss and libldac-reserve checks still decide. H1 pastes the
stack-check lines for both builds.

## 7. Beads (children of pico-link-f1rf.16, one supervisor each)

| # | Work | Deps | Owner |
|---|---|---|---|
| H0 | Copy: setting name, help, confirm, revert notice, web card text, changelog lines, via ux-copy + copy-editor. Draft below. | none | Uma (ux-copy) + copy-editor |
| H1 | Pipeline: runtime ring-rate switch (sec 3 steps 1-3, debug command `RATESW 48/96` to drive it before H2), 48->96 interpolator + path, LDAC caps/select/init from the offered max rate, live-rate audit, host tests (path table, interp vs reference, 48k OFF hash identical). | none | Ruby |
| H2 | USB: value 3 two-rate RANGE/SET_CUR, value 4 UAC1 descriptor + endpoint requests, latch into H1's switch, modes bit 4, bcdDevice bit 6 on UAC1, checker, base/96k helpers, crash-revert generalised, host tests. | H1 | Ruby |
| H3 | Device UI (core): USB audio page Standard/Compatible + 96 kHz switch, revert notice, info page, Rust value helpers, backup apply, host_op mask bit 4. Strings from H0. | H0 | Ruby |
| H4 | Web: UsbModeCard switch, bit 4, current rate in telemetry (f1rf.11), Home rate qualifier. Strings from H0. | H0 | Ruby |
| H5 | Hardware proof, Mac only: OFF descriptors identical; ON Standard and ON Compatible show 48+96 in Audio MIDI Setup; switch rates while streaming to the XM3 (interp at 48, direct at 96) and to an SBC/aptX sink (decimator at 96), gap per switch, 10 min each; migration from a v0.19 board committed to 3; toggle via device and web; custom board without antenna: ON connects and streams (drops recorded, not gated). | H1-H4 | Tess |
| H6 | Community tester script: Windows (both classes, rate list, Default format switch) and PS5 (Compatible + 96: binds? which rate?). Results banked, failures become bugs. | H5 | Tess (script), Andreas (sends) |

Release gate: H5 green. Changelog says tested on macOS only until H6 reports.

**Draft copy (drafts only; H0 owns the final words):** setting "96 kHz audio";
help "Lets your computer send 96 kHz audio. Only helps if your music is 96 kHz.
Off works best on a weak Bluetooth link." Revert: "96 kHz didn't work after two
tries. It's off again."

## 8. Risks

- Consoles on value 4 [U]: the opt-in and the trial revert contain it; H6 measures it.
- LDAC 96k for 48 kHz content raises core1 load and weak-link drops for opted-in
  users (f1rf.15 is unchanged by this design; leave it open, not a release blocker).
- Hosts that SET the rate while streaming: covered by the switch flag, unproven [U].
- l838.16 not on main: merge before H2 or BLE refuses op 27 while streaming.
