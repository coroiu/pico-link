# Single UAC2 audio function (speaker + mic) -- design and prototype gate

Bead: pico-link-1q4u.11. Author: Ada, 2026-12-07. Status: design, no code.
Branch base: 18ad3fc (bd-pico-link-1q4u.11).

Tags: **[V]** verified by reading the cited source/file in this session,
**[I]** inferred, **[U]** unknown.

## 0. Verdict first

The approved change rests on Tex's claim (bead comment 15:49): "one audio
function carrying both the adaptive speaker and the mic puts them on one
engine, which sets mSyncCompensation and multiplies the input safety offset by
2.5 (21 to 52 frames)". **In the AppleUSBAudio 273.4.1 source that claim is
false on both links.** I am highly confident about what 273.4.1 says, and I
have no evidence about what macOS 15 does (section 1.3). So the production
change described here should not be built yet. Run the throwaway prototype
in section 5. I expect it to show no improvement. If it does, the production
layout in section 3 is ready.

## 1. AppleUSBAudio source check

Source: `scratchpad/tex11/aua/AppleUSBAudio-273.4.1-master/`.

### 1.1 One function does not mean one engine [V]

`AppleUSBAudioDevice::createAudioEngines` (AppleUSBAudioDevice.cpp:1150-1200)
groups the stream interfaces of ONE audio function into engines in three
passes:

1. `findStreamsWithCommonSampleRates`
2. `findStreamsWithCompatibleEndpoints`
3. `findStreamsWithCommonClocks` (UAC2 only)

`streamsHaveCommonSampleRates` (:7413-7470) requires the two streams' rate
sets to be **identical**: `compareSampleRates(A,B) && compareSampleRates(B,A)`.
Our speaker offers {48000} (usb_audio.c:31) and the mic offers {16000}
(usb_mic.c:281-292). So the two streams land on **separate engines even inside
one IAD**. Exactly as they do today. The only way to get one engine is to
force it with the `UseSingleAudioEngine` override-kext property (:1099) or a
"known single sample rate device" quirk. Neither is available to a
driverless product.

### 1.2 Even on one engine, the input offset is not multiplied [V]

`AppleUSBAudioEngine::initHardware` (AppleUSBAudioEngine.cpp:1011-1200):

- With an adaptive main output, the **output becomes the master stream**
  (:1136-1144). In that branch neither compensation flag is set.
- `syncOutputCompensation` is set only when the master is the input (:1161).
  It applies `compensateForSynchronization(true)` to **output** streams only.
- `syncInputCompensation` is declared `false` (:1012) and is **never assigned
  anywhere in the file**. So the input `mSyncCompensation` path in
  `AppleUSBAudioStream::updateSampleOffsetAndLatency` (:1521, the
  `+ cautious * 3/2` = x2.5) is dead code for input in 273.4.1.

Net result in 273.4.1: input safety offset = (rate/1000 + 1) x 5/4 in every
topology. That is 21 frames = 1.31 ms at 16 kHz. A single function changes
nothing about it.

### 1.3 273.4.1 is not the code running on this Mac [V]

The kernel messages Tess captured are "USB Sound assertion (Input Fell
Behind)" and "(Resetting engine due to error returned in Read Handler)". They
come from `AppleUSBAudioDevice.cpp`. **Neither string exists anywhere in
273.4.1**, which has its read handler in `AppleUSBAudioStream.cpp`. The
shipping kext (720.24) is a restructured codebase. Its strings could not be
extracted from either KernelCollection here: grep for `UseSingleAudioEngine`
and the assertion text found nothing, presumably because the KC is
compressed. So:

- **Confidence that 273.4.1 contradicts the claim: high** (read directly, line
  numbers above).
- **Confidence about macOS 15 behaviour: none either way.** That also applies
  to Tex's 21-frame figure. Tess's 18ad3fc result (zero-fill gone once short
  packets stopped) is consistent with a small fixed input guard. That is the
  only on-target evidence for the model.

### 1.4 What one engine would cost if macOS 15 did form one [I]

In 273.4.1 an IOAudioEngine starts all of its streams together, and the master
is the adaptive output. So:

- **Recording would also run the speaker ISO OUT** (alt 1, zeros). The
  firmware treats speaker alt 1 as "host is playing". During an HFP call that
  can trigger A2DP start logic against a link that is in SCO. This is a
  product risk to check if the gate in section 5 shows one engine.
- Input timestamps would then follow the host-frame timeline of the output.
  Our mic delivers at the headset's mSBC clock (the servo tracks ring fill),
  not at SOF rate. Drift against a system-clock-domain engine may produce
  **periodic** glitches in place of episodic ones. Unmeasured.

## 2. UAC1 instead? (coordinator follow-up)

- **Input safety offset [V]:** `updateSampleOffsetAndLatency` has no protocol
  branch. The formula depends only on rate (and on the EHCI split-transaction
  term, which does not apply at FS direct). UAC1 and UAC2 get the same guard.
- **Engine grouping [V]:** UAC1 skips only the common-clock pass (:1172-1190).
  The identical-rate-set rule still applies. So UAC1 with 48 k speaker and 16 k
  mic is still two engines.
- **UAC-specific code paths [V]:** the remaining `IP_VERSION_02_00` branches
  in Stream/Engine (Stream.cpp:189, :375, :1245, :1281; Engine.cpp:485) cover
  clock-path rate setting and the HS interval. None of them touch input
  timing at FS.
- **Cost [V]:** TinyUSB in both pico-sdk 2.1.1 and 2.2.0 is 0.18.0 and has no
  UAC1 (`AUDIO10` absent from usbd.h and audio_device.c). UAC1 descriptors
  exist in TinyUSB master (`tex11/dl/usbd_master.h:476+`, `TUD_AUDIO10_*`). Our
  hd-voice doc sec 0.3 places UAC1 at 0.21 (PR #3270). A bump means re-basing
  our SDK patches 01/02/03/06 onto a different `dcd_rp2040.c`/`usbd.c`. 04/05
  are upstream since 0.19, so they would be dropped, not ported. It also means
  re-proving the 2ap/9ziq ISO-OUT fixes on hardware. hd-voice sec 0.4 adds
  that UAC1 loses the AC status interrupt the volume path uses.
- **UAC1 single function vs UAC2 single function [I]:** same engine outcome,
  same guard, higher cost, plus a volume-path regression. **Do not pursue UAC1
  for the mic.** The only UAC1 benefit on record is Windows feedback-format
  compatibility. Adaptive-no-FB (ycm2.7.2) already removed that problem.

## 3. Production design (build only if section 5 passes)

### 3.1 Constraint

UAC2 needs every AS interface of a function inside its IAD's contiguous range
`[bFirstInterface, bFirstInterface + bInterfaceCount)`. AC 0 + speaker AS 1
means the mic AS must be iface 2. USB 2.0 also requires interface numbers
`0..bNumInterfaces-1` with no holes.

### 3.2 Who depends on which number [V]

| Consumer | How it finds the interface | Sensitive to |
|---|---|---|
| Web app (live, deploys from main) | `RESET_INTERFACE_NUMBER = 4` (web/src/update/webusbPicoboot.ts:9), `PL_CONFIG_INTERFACE_NUMBER = 6` (web/src/transport/webusb.ts:23), used for both claim and wIndex | 4, 6 |
| Helper 0.2.0 | VID/PID + class triple FF/02/01, wIndex = discovered number (helper/src/transport.rs:85-97, 143) | nothing |
| Firmware v0.2.2 -> update path | the web app claims iface 4 on the **running old firmware**; the old firmware's layout is fixed, so this is unaffected by new firmware | old layout only |
| usb_reset.c / usb_config_itf.c / usb_np_itf.c | bind by class triple, compare wIndex to the bound `itf_num` | nothing |
| MS OS 2.0 function subsets | `ITF_NUM_CONFIG`, `ITF_NUM_RESET`, `ITF_NUM_NOWPLAYING` enum values (usb_descriptors.c:251,276,293) | rebuild only |
| cdc_reader.py / cdc_sender.py (`--bootsel` flash path) | CDC-Data by class 0x0A | nothing |
| pl_eq_import.py, pl_eq_ops.py, pl_telemetry.py | literal `ITF_NUM_CONFIG = 6` | 6 |
| np_send.py | literal 7 | 7 |
| cdc_rw.py | `--iface` default 3 | 3 (CDC data) |
| Hand-run press-free BOOTSEL snippet / picotool `-f` (usb_descriptors.h:62-74) | literal 4 | 4 |

### 3.3 Layout (custom board, PL_USB_MIC=1)

Keeps 4, 6 and 7. Moves CDC and HID. Fills the one hole.

| iface | today (0x0106) | proposed (0x0107) |
|---|---|---|
| 0 | AC (speaker fn) | AC (headset fn, IAD count 3) |
| 1 | speaker AS | speaker AS (EP 0x01 OUT, adaptive) |
| 2 | CDC comm | **mic AS** (EP 0x86 IN, async) |
| 3 | CDC data | **HID** (EP 0x84) |
| 4 | RESET | RESET (unchanged) |
| 5 | HID | **Reserved**: zero-EP vendor iface FF/00/00 ("Pico Link Reserved"), WinUSB compatible ID in MS OS 2.0 so Windows shows no unbound device |
| 6 | CONFIG | CONFIG (unchanged) |
| 7 | NOWPLAYING | NOWPLAYING (unchanged) |
| 8 | mic AC | **CDC comm** (EP 0x82) |
| 9 | mic AS | **CDC data** (EP 0x03/0x83) |

- Endpoint numbers are unchanged. No DPRAM change: the mic EP already exists.
- **Pimoroni (PL_USB_MIC=0): layout and bcdDevice 0x0105 unchanged.** It has
  no mic, the single function would be speaker-only, and nothing on the host
  side reads the board's layout beyond 4/6/7. Two layouts behind one `#if`
  is acceptable because every consumer reads either the fixed points or
  class triples.
- **Rejected alternative: shift everything +1** (CDC 3/4, RESET 5, HID 6,
  CONFIG 7, NP 8). The web app would misfire. Chrome refuses the HID claim at
  6, so it fails loudly. The iface-4 BOOTSEL snippet would hit CDC data and
  stall silently, on the recovery path. The only gain is no reserved iface.
- **The reserved iface is a small, permanent cost.** It is there to keep 4/6
  for the released web app and the hand snippet. The sustainable follow-up,
  independent of this bead, is to make the web app and the three Python tools
  discover 4/6/7 by class triple, as the helper already does. Then interface
  numbers stop being a contract.

### 3.4 Descriptor: one IAD, two clocks [V for TinyUSB, I for hosts]

- Hand-written `TUD_AUDIO_HEADSET_ADAPTIVE_DESCRIPTOR` in usb_descriptors.h,
  shaped after the vendored `examples/device/uac2_headset` (MIT). The stock
  macros cannot be concatenated: both use entity IDs 1/2/3/4 (usb_mic.c:25-27
  vs usb_descriptors.h:55-58), and IDs must be unique within a function.
- Entities: speaker keeps CLK 0x04, IT 0x01 (USB streaming), FU 0x02, OT 0x03.
  Mic gets **CLK 0x14** (internal fixed, 16000 only), IT 0x11 (microphone),
  FU 0x12, OT 0x13 (USB streaming, bCSourceID 0x14). The CS AC header
  wTotalLength covers both chains. Category: `AUDIO_FUNC_HEADSET`.
- Two clock sources = two clock domains. Under 273.4.1 rules that guarantees
  two engines (section 1.1), which is the opposite of the hypothesis. Only
  the section 5 gate can say what macOS 15 does.
- Windows usbaudio2.sys supports adaptive OUT and async IN (hd-voice sec 0.1).
  Whether it supports **two clock sources in one function** is **[U]** and
  must be part of the production hardware pass.

### 3.5 TinyUSB changes [V]

0.18's audio_device.c tracks `ep_in_as_intf_num` and `ep_out_as_intf_num` per
function (:315, :321, :1861-1991), so one function with both directions is
supported (the uac2_headset example). Changes are config and callback only:

- tusb_config.h: `CFG_TUD_AUDIO 1`.
  - `FUNC_1_DESC_LEN` = the headset length.
  - `FUNC_1_N_AS_INT 2`.
  - `FUNC_1_EP_IN_SZ_MAX TUD_AUDIO_EP_SIZE(16000,2,1)` (34).
  - `FUNC_1_EP_IN_SW_BUF_SZ 4*34`.
  - Delete `FUNC_2_*`.
- usb_mic.c: `PL_MIC_FUNC 0`.
  - The `tx_done_pre_load_cb` func_id check becomes an `ep_in == EPNUM_MIC_IN`
    check.
  - Entity IDs move to 0x11-0x14.
- usb_audio.c: route `get/set_req_entity_cb` by **entity ID**, not by
  `bInterface == ITF_NUM_MIC_CONTROL` (:226, :242), because both chains now
  share AC iface 0. `set_itf_cb` / `close_EP_cb` already route by AS iface
  number (:266, :270, :297). Only the enum values change.
- **SDK patches: none change.**
  - 01/02/05 are dcd-level and function-agnostic.
  - 03 is usbd SOF.
  - 04's `audiod_xfer_isr` claims only `audio->ep_out` (default OFF), and 06
    counts only that path. The mic IN keeps the task-context path it has
    today.
- check_usb_descriptors.py: expect interfaces=10 and DPRAM unchanged. The
  wTotalLength changes (one IAD/AC header fewer, a reserved iface added).

### 3.6 Compatibility story

- **bcdDevice 0x0106 -> 0x0107** (custom board only). Windows re-reads MS OS
  2.0 and rebinds. Child device instances (MI_xx) change once, so the COM
  port number may change. The macOS tty suffix changes; the reader does not
  care.
- **Web app (live):** works unmodified with both layouts (4/6 preserved).
  Recommend the class-triple discovery follow-up anyway.
- **Helper 0.2.0:** works unmodified (triple discovery, 7 preserved).
- **Firmware v0.2.2 devices:** unaffected. The web updater talks to their
  own iface 4.
- **Tools:** pl_eq_*, pl_telemetry, np_send unaffected (6/7 preserved).
  cdc_rw.py default 3 breaks: switch it to class lookup like cdc_reader.

## 4. Risks

- **Main risk:** macOS 15 still makes two engines, so the change is pure
  churn. Sections 1.1 and 1.3 say this is likely.
- If one engine forms: the speaker runs whenever the mic records (1.4), with
  A2DP interaction during calls.
- Windows: one function with two clock domains is [U]. Composite rebind
  happens once per PC.
- The reserved iface is permanent cruft until the triple-discovery
  follow-up lands.

## 5. Prototype: smallest test of the hypothesis

**P1 (one Ruby round, throwaway branch, never merged):**

- Single IAD with ifaces 0 AC, 1 speaker AS, 2 mic AS. Everything after
  shifts +1. No reserved iface, no compat work.
- Mic entity IDs 0x11-0x14 and its own 16 k clock.
- Config/callback edits as in 3.5. bcdDevice 0x01F0 (scratch value, so no
  host cache is reused).
- Flash with `cdc_sender.py --bootsel`. It finds CDC by class, so the shift
  is harmless. Physical BOOTSEL is the fallback.

**Gate G (seconds, before any recording):**

- Run `system_profiler SPAudioDataType` and check
  `ioreg -lw0 -r -c IOAudioEngine | grep -c IOAudioEngine`.
- **One** CoreAudio device with both input and output channels means one
  engine.
- **Two** devices means two engines, and the stated mechanism is absent on
  macOS 15. Record which.

**Measurement (same protocol as the 18ad3fc round):**

- 20 fresh 6 s ffmpeg avfoundation opens, MIC TONE 1000, helper stopped,
  only the Pico on the bus, same classify.py.
- **Run a concurrent control first:** 20 opens on 18ad3fc in the same
  session and the same RF/USB environment, then 20 on P1. The 5/20 baseline
  is from another session.

**Stop criterion (decided now):**

- **PASS:** P1 is <= 1/20 broken AND <= 1/20 opens with an engine reset,
  while the same-session control is >= 4/20 broken. Then extend both arms to
  40 opens once to confirm. Only then build section 3.
- **FAIL:** P1 >= 3/20 broken, OR P1 resets in >= 3 opens, OR gate G shows
  two engines and P1 is not clearly better (within 2 of control). Discard
  the branch, do not productionise, bank the result in the bead.
- **Anything between:** one extension to 40 opens per arm, then PASS/FAIL
  on the same ratios. **No further rounds.**
- If the control itself is < 4/20, the session cannot discriminate. Stop and
  report; do not retune.
- **Cap:** 1 Ruby round + 1 hardware session (about 15 min of opens). No
  48 kHz mic variant unless P1 passes gate G with one engine. A 48 k mic on
  the shared clock is the only topology 273.4.1 would merge, but it also
  triples the packet granularity of the guard (confounded), so it is a
  separate, later question.

**If FAIL:** the remaining failure is the read-handler engine reset, which is
not explained by the safety offset. The next step should be a desk pass on
what error status the IN frame list returns (USB analyser, or an IOUSBHost
trace via `log stream --predicate 'senderImagePath CONTAINS "USBAudio"'`
with debug level). Do not do more descriptor work.

## 6. Tasks

1. P1 prototype build (section 5) -> Ruby (rust-embedded-supervisor),
   throwaway branch off 18ad3fc.
2. Gate G + same-session A/B measurement -> Tess. Stop criterion as written.
3. Only on PASS: production change per section 3 -> Ruby; descriptor check +
   macOS + Windows pass -> Tess.
4. Independent of the outcome: web app + tools discover interfaces by class
   triple -> Ruby (small; removes the frozen-number contract).
