# USB audio class switch at runtime: UAC2 or UAC1, applied on restart

Ada, 2026-12-15, epic `pico-link-53wk`. Builds on the shelved build-time UAC1
work (`pico-link-tn0q` at 6e0e6851, `pico-link-a74u` at 19c31b56, designs
`2026-12-14-uac1.md` and `2026-12-14-uac1-mic.md` on those branches).

Andreas's rulings (2026-12-15), folded in:
- Screenless boards switch class from the **web companion** only. No button
  gesture or LED design. Screen boards also get a Settings entry.
- UAC1 should become the **default if it holds up**. Section 9 evaluates that
  and recommends a gated flip.

Markers: [V] verified in code or on hardware, [I] inferred, [U] unverified
(general knowledge, no source in this repo; needs a hardware check).

## 1. Decisions (summary)

| # | Decision |
|---|---|
| D1 | One firmware image. The class is a byte, `s_uac_mode`, set once **before `tusb_init()`** and read-only afterwards. Drop the `PL_USB_UAC1` CMake option; no second build matrix. |
| D2 | Two `static const` configuration descriptors (UAC2 and UAC1), both checked at compile time. `tud_descriptor_configuration_cb` picks one, as it already does for ESP updater mode. Device descriptor: two consts, bcdDevice differs. |
| D3 | Interface numbers, endpoint addresses, BOS and MS OS 2.0 are **identical in both modes**. The web companion's vendor interface (iface 6) is unchanged by the switch. The checker asserts this. |
| D4 | The audio-out path, rate control, resync/trim and mic data path are **class-independent today**. Only control-request handling and the volume status interrupt need a runtime branch. |
| D5 | Persisted as a new record **PL:S:12** (`usb_class`) with a trial/commit state machine; backup **key 9**. |
| D6 | Switching = trial boot. The new class is committed only after a host's audio driver binds (first audio-class control request). Otherwise it reverts after 2 failed attempts. |
| D7 | Existing installs are **pinned to UAC2** on first boot of this firmware. Only a virgin or factory-reset store gets the build's default. |
| D8 | Ship with the fresh-install default = UAC2. Flip it to UAC1 in a separate one-line bead once gates G1-G5 pass (section 9). |
| D9 | Merge the a74u UAC1 mic work as part of this epic. Without it, UAC1 has no mic, and that would block D8. |

## 2. What actually differs (correcting the epic's premise)

The epic text says "UAC2 async feedback vs UAC1 adaptive no-feedback". **That
is not main.** [V] main's UAC2 speaker has been adaptive ISO OUT with no
feedback EP since `ycm2.7.2` (`tusb_config.h`: "speaker, stereo, 16-bit,
adaptive, no feedback EP"; macro `TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESCRIPTOR`).
Both classes therefore carry the **same stream**: 48 kHz, 16-bit, stereo,
adaptive, EP 0x01, max packet 196 B. The mic is 16 kHz mono 16-bit async ISO
IN on EP 0x86 in both.

Diff of tn0q+a74u against main, classified:

| Site | Today (build-time) | Runtime design |
|---|---|---|
| `usb_descriptors.h` UAC1 speaker/mic macros (112 B / 110 B) | `#if PL_USB_UAC1` | keep both macros, emit both arrays |
| `usb_descriptors.c` config array, `USBD_DESC_LEN` | `#if` | two arrays `usbd_desc_cfg_uac2[]`, `usbd_desc_cfg_uac1[]`, two length macros, two `_Static_assert`s |
| bcdDevice `0x0105/6` vs `0x0185/6` | `#if` | two const device descriptors (keep tn0q's bit-7 rule: Windows caches per VID/PID/bcdDevice) |
| `tusb_config.h` `CFG_TUD_AUDIO_FUNC_{1,2}_DESC_LEN` | `#if` | **runtime expression** (sec 3.2) |
| `tusb_config.h` `CFG_TUD_AUDIO_ENABLE_INTERRUPT_EP` | 1 / 0 | **stays 1**. A UAC1 AC interface with `bNumEndpoints=0` is legal under it [V] `audio_device.c:1725` asserts only when there is 1 EP |
| `pl_usb_audio_send_fu_status_interrupt` | stub returns true under UAC1 | runtime: return true without sending when mode is UAC1, else main.c retries every frame |
| `tud_audio_{get,set}_req_ep_cb` (UAC1 sample-rate on the endpoint) | defined only under UAC1 | always defined, return false in UAC2 mode (same as TinyUSB's weak default) |
| `pl_uac_classify / pl_uac_fu_channel_ok` (`uac_req_logic.h`) | called with `PL_USB_UAC1` | already take the class as a **parameter** [V]; pass `pl_usb_uac_mode()` |
| `usb_mic.c` clock/connector branches | `#if !PL_USB_UAC1` | `if (mode == UAC2)`. Under UAC1 these requests never arrive (no clock entity) |
| `bi_program_feature("USB audio: UAC1")` | UAC1 image only | **drop**. One image now; the active class is reported over GET_INFO (sec 6) |
| SDK patch 11 (`pl_ac_total_len` by bcdADC; accept protocol 0) | required by both builds | unchanged; already inert for UAC2 [V] |
| CMake mic default | a74u already removed the UAC1 term | as a74u |

Not class-dependent, no change [V/I]: `usb_audio.c` OUT path, the ring,
resync/trim (`2026-09-23-core1-resync-trim.md`), the PCM servo, the ISO
xfer_isr backport (patch 07), the 2ap undersupply tolerance, the mic ISR
re-arm. The tn0q hardware run measured speaker got/sof 312646/312678 over 5
minutes in UAC1, the same 1:1 shape as UAC2.

## 3. Mechanics

### 3.1 Choosing the class before `tusb_init()`

[V] `tusb_init()` runs at `main.c:518`. `pl_persist_init()` runs much later,
inside `pl_bt_init()` (`bt.c:2344`), and it calls `hci_set_link_key_db()`,
which needs `hci_init()` first. So the record cannot be read with today's
ordering.

**Decision: split `pl_persist_init()`.**
- `pl_persist_open()` (new, called in `main()` before `tusb_init()`, after
  the ESP updater boot decision): creates the TLV flash-bank instance and
  runs the firmware-collision check. Touches no BTstack HCI state.
- `pl_persist_usb_class_boot()` (new): reads PL:S:12, applies the trial
  rules (sec 4), writes back if needed and returns the class to use.
- `pl_persist_init()` keeps everything else (link-key DB, records), minus
  the instance creation.

Rejected quick path: raw-reading the flash bank in `main.c` with our own TLV
parser. It duplicates the store's format knowledge outside `persist.c` and
breaks silently the next time the TLV layout or bank offset changes.

Flash writes at this point happen before core 1 and the radio start, so there
is no lockout concern. They happen only on trial boots and on the one-time
migration pin (sec 5).

ESP updater mode is unchanged. It has its own vendor-only descriptor and
returns before any of this.

### 3.2 TinyUSB descriptor length

[V] TinyUSB 0.18 uses `CFG_TUD_AUDIO_FUNC_n_DESC_LEN` in exactly one place:
the runtime assignment `_audiod_fct[i].desc_length = ...`
(`audio_device.c:1741/1745`). It bounds descriptor parsing and gives the
driver length returned to usbd (`drv_len`, :1879). If that length is wrong,
usbd misparses every interface after the audio function. So:

```c
// tusb_config.h
#define CFG_TUD_AUDIO_FUNC_1_DESC_LEN (pl_usb_uac_speaker_desc_len())
#define CFG_TUD_AUDIO_FUNC_2_DESC_LEN (pl_usb_uac_mic_desc_len())
```

These are plain functions over `s_uac_mode`. No SDK patch is needed. Our own
compile-time uses (`USBD_DESC_LEN`, `_Static_assert`s) must switch to the
named constants (`TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESC_LEN`,
`PL_UAC1_SPEAKER_DESC_LEN`, ...). Ruby must grep for every use of the `CFG_`
names first. A compile error is the good outcome there. A silent wrong length
is the bad one.

### 3.3 Accessor

`firmware/src/usb_class.h`: `typedef enum { PL_UAC2 = 2, PL_UAC1 = 1 } pl_uac_mode_t;`
plus `pl_usb_uac_mode()`, set once by `pl_usb_uac_mode_init()` before
`tusb_init()`. This is the only place class-dependent code branches; it never
branches on the board (tn0q's rule, kept).

### 3.4 Cost

- Flash: one extra configuration descriptor (UAC1 with mic 349 B, UAC2 402 B
  [V] from tn0q stage 1), a second 18 B device descriptor, the UAC1 request
  handlers that are now always linked (a few hundred B), and the trial logic.
  **Under 2 KB total.**
- RAM: a few bytes (mode and trial state). Descriptors are const. TinyUSB's
  buffers are already sized for the larger UAC2 function. **Negligible**, which
  matters because SRAM is full.
- Test matrix: one image, two runtime modes. The checker validates both arrays
  from one ELF. This is cheaper than two CI build legs.

## 4. Persistence, trial and fail-safe

### 4.1 Record PL:S:12 `usb_class` (version 1, CRC16 like PL:S:0)

| Field | Values |
|---|---|
| `committed` | 1 = UAC1, 2 = UAC2 |
| `trial` | 0 = none, 1 or 2 = candidate class |
| `trial_attempts` | 0..2 |
| `last_result` | 0 none, 1 committed, 2 reverted (one-shot, cleared when the web reads it) |

An absent record follows the migration rule (sec 5). A bad CRC or version
counts as absent **for a virgin store only**. For an existing install it
counts as UAC2. A corrupt record must never move a working install to a new
class.

### 4.2 Switching

1. Web (op 27 `SET_USB_CLASS`, sec 6) or screen Settings asks for class C.
   C == committed with no trial pending: nothing to do.
2. Firmware writes `trial=C, trial_attempts=0`, acknowledges, and reboots
   through the single reboot funnel (`2026-12-14-stale-link-after-reboot.md`)
   about 300 ms later, so the op status reaches the web first.
3. Boot: `trial != 0`. If `trial_attempts >= 2`: clear the trial, set
   `last_result=reverted`, use `committed`. Otherwise increment
   `trial_attempts`, write the record, use `trial`.
4. **Commit** = the first audio-class control request served on the speaker
   function (FU GET_CUR/RANGE or the UAC1 endpoint rate request). macOS,
   Windows, Linux and (expected [U]) consoles all read the volume range when
   their audio driver binds. Write `committed=C, trial=0, last_result=committed`
   from thread context, not from the USB IRQ: the IRQ sets a latch and the
   superloop writes.
5. **Fail timer:** if the bus is up (SOF seen) in trial mode and no audio
   request has arrived 15 s after `tud_mount_cb`, reboot. (The SOF counter is
   armed in `tud_mount_cb`, so "SOF seen" implies mounted: the timer is
   effectively mount-armed and the 15-s-after-first-SOF branch in
   `pl_uc_trial_timed_out` is dead code kept for correctness.) That counts the attempt (step 3 already did).
   With no SOFs (a charger, no host) the timer never runs. A wasted attempt
   costs nothing.
6. A web connection (GET_INFO on iface 6) during a trial also commits. A user
   whose host binds the vendor interface but not audio (a misbehaving host)
   still keeps their choice if they explicitly confirm in the web UI. **Decide
   in the web bead:** commit on any GET_INFO, or only on an explicit
   "Keep this" op. Recommendation: explicit op, to avoid committing a class
   the host could not play.

Worst case after a bad switch: two reboots, about 35 s, then back on the old
class. The vendor interface enumerates in both modes, so the web can see the
result (`last_result=reverted`) and say so.

### 4.3 Escape hatches beyond the trial

- Screen boards: Settings entry (sec 7) works with no host at all.
- Factory reset of settings: deletes PL:S:12, so the store is virgin and gets
  the build default.
- Physical BOOTSEL plus reflash: last resort, unchanged.
- No power-up button gesture (Andreas: web-only on screenless boards). On the
  Pico 2 W, BOOTSEL held at power-up enters the ROM bootloader anyway, so
  there is no button free for it.

## 5. Migration rule for existing installs (recommendation)

A class change makes the host see a different audio device: a different
bcdDevice and different control descriptors. Expect a new entry in Windows
Device Manager and Sound settings, and possibly a reset of the default output
and per-device volume on macOS [I]. **Never change an existing user's class
silently.**

Rule, in `pl_persist_usb_class_boot()`:
- PL:S:12 present: obey it.
- Absent, and the store shows a prior install (PL:M:0 marker present, or any
  PL:D/PL:S record): **write `committed=UAC2`** (pin). The device then
  behaves exactly as before the update, and later default flips do not move
  it.
- Absent and virgin (fresh flash or factory reset): write
  `committed=PL_USB_UAC_DEFAULT`. That is a CMake cache value: UAC2 until D8's
  gate passes, then UAC1.

The pin is written once, on the first boot of the new firmware. Restore from
backup (sec 6) writes the class as a **trial**, never as committed, so the
fail-safe also covers a restored class on a new host.

## 6. Web companion and wire

- **Vendor interface in both modes [V by construction]:** interface numbers
  are equal (audio is iface 0/1, mic 8/9 in both; config iface 6 and reset
  iface 4 are unchanged), and BOS/MS OS 2.0 are not class-dependent. tn0q
  stage 1 measured iface 6 info and iface 4 / CDC BOOTSEL working under UAC1
  on macOS [V]. Windows re-reads MS OS 2.0 because bcdDevice changes, so
  WinUSB binds iface 6 in both modes [I]. Needs a check on Windows (gate G3).
- **GET_INFO v6:** append `usb_class_active`, `usb_class_committed`,
  `usb_class_trial`, `usb_class_last_result` (4 B). Bump the info fixture.
- **Op 27 `SET_USB_CLASS`** [class:u8]. Op 27 is the next free bit in
  `PL_CFG_OP_MASK` on main. Check no unmerged branch took it. The mask is a
  u32 and has 4 bits left: flag that for a later widening, not this epic.
- **Backup key 9 `usb_class`** = committed class (1 B). Restore writes it as
  a trial (sec 5). Old images without key 9 restore as "no change".
- The web updater no longer needs image variants. The tn0q plan's
  "web variant handling" bead is **dropped**.
- Web UI: a "USB audio mode" row in the web Settings, with the two choices,
  the restart warning ("your computer will see a new sound device"), and the
  reverted state. **Uma owns the copy.**

## 7. Screen boards

A Settings row, "USB audio", with a single-select picker of two entries and a
confirm ("Restart to apply"), which then goes through the same trial path.
Core gets one setting with no persistence of its own. Firmware owns PL:S:12,
because the class must be known before core exists. Core receives the
active, committed and trial values over the existing settings FFI and emits a
command tag to request a switch. **Labels are Uma's call.** Suggested
direction: name the host, not the spec ("Computers (UAC2)" /
"Consoles & older hosts (UAC1)").

## 8. PlayStation and other UAC1-only hosts

[U] Everything here is from general knowledge and vendor guidance for USB DACs
(several dongle makers ship a "UAC1 / console mode" switch for exactly this).
No PlayStation has been tested.
- PS4 and PS5 support USB audio class 1 only. They do not bind UAC2 devices.
  Nintendo Switch is the same.
- Output: 48 kHz, 16-bit, stereo. That is exactly our format. Keep the single
  discrete rate (more rates add nothing for consoles).
- Volume: the console drives the FU volume. Same 1/256 dB units, works [I].
- Mic: party chat wants a USB headset mic. **Open risk:** our mic is 16 kHz
  only. Some console stacks may expect 48 kHz (or 16 and 48). If a PS rejects
  the 16 kHz mic, add a 48 kHz alternate setting with upsampling in the mic
  path as a follow-up bead. Do not pre-build it.
- Composite device: we expose CDC, HID, reset, config and now-playing
  interfaces beside audio. **Second open risk:** consoles may ignore or reject
  unknown interfaces. Most commercial headsets are audio plus HID, so audio
  plus HID is safe [I]. CDC and vendor interfaces are the unknown. If G4 fails
  on composition, a third "minimal" descriptor set (audio + HID + config
  iface) is the remedy. This design keeps descriptor selection table-driven so
  that is an additive change, not a rewrite.
- Hubs: PS front ports and hubs generally pass USB audio through [U]. Test
  direct first.
- Power: 250 mA `bMaxPower` is within console port budgets.
- The trial commits on a console as soon as its audio driver reads the FU. A
  console that never binds reverts the device to the previous class after two
  attempts. That is the right outcome: the user returns to a working PC setup.

## 9. Should UAC1 be the default? (evaluation)

**Gains**
- PS4/PS5, Switch and other UAC1-only hosts work out of the box. This is the
  reason for the epic.
- Hosts without a UAC2 class driver: Windows before 10 1703, older Android
  stacks, some TVs and cars [U]. Windows 10/11 has a UAC2 driver, so UAC2 on
  Windows is *untested*, not unsupported. UAC1's `usbaudio.sys` is the more
  mature path there.

**Losses**
1. **Direction-B volume sync (bead `53wk.9`).** [V] VT4a proved macOS acts on
   the UAC2 AC status interrupt: the host slider follows headphone and knob
   volume changes. macOS and Windows reportedly ignore UAC1 status interrupts
   (tn0q design) [U]; Linux (`snd-usb-audio`) handles them. **Andreas
   decided 2026-12-15: no HID media-key fallback; the status interrupt only.**
   Implemented in `53wk.9`: the UAC1 AC interface declares `bNumEndpoints 1`
   and a 9-byte standard interrupt IN endpoint 0x85 (same address as UAC2's,
   so no endpoint-map change; `wMaxPacketSize` 2, `bInterval` 1) after the AC
   units, outside the header's `wTotalLength`. The word is the 2-byte status
   of UAC1 spec 3.7.2.2: `bStatusType` 0x00 (originator = AC interface, no
   pending/memory flags), `bOriginator` = the feature unit ID (2); bytes in
   `uac1_status_logic.h`, host-tested. Sent from the same place as the UAC2
   message (`pl_usb_audio_send_fu_status_interrupt`, called from main's
   `pl_volume_take_fu_report` path, covering headphone and knob changes).
   **Why no SDK patch:** TinyUSB's `tud_audio_int_n_write` only knows the
   6-byte UAC2 message and always transfers the whole 6-byte buffer, but
   `audiod_open` already opens any IN interrupt endpoint in the AC span for
   either class (patch 11 admits UAC1 protocol 0) and routes its completion to
   `tud_audio_int_done_cb`. A direct `usbd_edpt_claim` + `usbd_edpt_xfer` of
   our own 2-byte buffer is therefore smaller and safer than patching the
   vendored class driver. The UAC2 descriptor bytes and send path are
   unchanged (golden check passes). **Unproven on any host:** whether macOS,
   Windows 11 and Linux move the slider on the UAC1 word. G5 below is now
   "volume sync is measured to work on UAC1 on the hosts we care about",
   not "Andreas accepts the loss". Remedy if a host ignores it is a fresh
   decision (the HID path was ruled out), not a silent fallback.
2. **Mic and HD voice.** Gone in UAC1 **only if a74u is not merged**. With
   a74u (D9): same 16 kHz mono, proven on macOS for enumeration, silence,
   tone and 5 min duplex [V]. Headset-voice stage 3 (mSBC/CVSD end to end) is
   **not yet run under UAC1**.
3. **Hi-res:** nothing lost. RP2350 is USB full speed. Both classes run
   48/16 today, and FS caps both classes at the same 1023 B/frame. UAC1 can
   declare discrete rates up to 96 kHz/24-bit stereo (576 B/frame) if that is
   ever wanted. UAC2's clock entities matter for rate switching at high speed,
   which we do not have.
4. **Rate matching:** nothing lost. Both classes are adaptive with no
   feedback. The 2ap halving was a TinyUSB DCD bug (ISO xfer_isr, fixed by
   patch 07 and the backport), below the class layer. UAC1 neither fixes nor
   reintroduces it. Not yet proven: a **long** UAC1 drift and soak run at
   LDAC 990. 5 min is not enough to claim parity with the UAC2 soak history.
5. **macOS/Linux behaviour:** AppleUSBAudio and snd-usb-audio both handle
   UAC1 adaptive OUT. The hd-voice research found UAC1 skips only the
   common-clock grouping pass on macOS; speaker and mic are two engines in
   both classes [V, `2026-12-07-single-audio-function.md` sec 2]. No change.
6. **Windows MI_00 stickiness** when switching an existing install (tn0q
   sec 7). The bcdDevice bit mitigates it. Fresh installs never switch, so
   this does not argue against a UAC1 default for them.

**Recommendation (D8).** UAC1 is a sound default for **new** installs once
these gates pass. Until then, ship the switch with UAC2 as the default:
- **G1** a74u mic merged, and stage 3 (headset voice, mSBC and CVSD) passes in
  UAC1.
- **G2** UAC1 soak on macOS with LDAC 990, 30 min, same pass bars as the UAC2
  soak (U/ur/af, got/sof, resync_drops no worse than `2rte`'s 0.7%).
- **G3** Windows 11: UAC1 enumerates, plays, mic records, and the web
  companion claims iface 6. Plus one switch UAC2 -> UAC1 -> UAC2 on the same
  PC with no stale driver.
- **G4** PS5 (and PS4 if available): playback, console volume, mic in party
  chat.
- **G5** UAC1 volume sync proven (`53wk.9`): the host slider follows device
  volume on macOS, Windows 11 and Linux, or Andreas explicitly accepts the
  hosts where it does not (no HID fallback).

Flipping the default is then a one-value change (`PL_USB_UAC_DEFAULT`).
Existing installs stay pinned to UAC2 (sec 5) whatever the default is.

## 10. Quick path vs sustainable path (named)

- **Quick:** merge a74u as is and ship two images (UAC2 and UAC1), with web
  image variants. Future cost: every release doubles CI and hardware proof,
  the web updater must track variants per user, and a user on the wrong image
  needs a reflash to switch. That is the debt this epic exists to avoid.
- **Sustainable (this design):** one image with runtime selection. Present
  cost: the persist split (3.1), the trial machine (4.2), info v6, op 27,
  backup key 9, a Settings row. About 6 beads; most code already exists on
  a74u.

## 11. Bead breakdown (children of `pico-link-53wk`)

1. **R1 Port a74u to main as runtime-ready, still UAC2-only at runtime.**
   Rebase or cherry-pick the UAC-relevant parts of tn0q+a74u onto main: patch
   11, `uac_req_logic.h` + test, UAC1 macros, mic counters, checker. Turn
   every `#if PL_USB_UAC1` into a `pl_usb_uac_mode()` branch. Two descriptor
   arrays, runtime DESC_LEN (3.2), drop the CMake option and
   `bi_program_feature`. The mode is hard-wired to UAC2 here. Gate: UAC2
   config and device descriptors byte-identical to main (checker), host tests
   green, builds for pimoroni, pico_link_hw and pico2_w. -> Ruby
2. **R2 Boot-time class selection + PL:S:12 + trial machine.** Persist split
   (3.1), record, migration pin (sec 5), trial/commit/revert (4.2) with
   host-tested pure logic (`usb_class_logic.h`, like the other `*_logic.h`),
   fail timer, debug-remote `UAC SET <1|2>` / `UAC STATUS` for testing.
   Depends on R1. -> Ruby
3. **R3 Wire: GET_INFO v6, op 27, backup key 9.** C side + core
   (`backup.rs` key 9, restore-as-trial) + fixtures. Depends on R2. -> Ruby
4. **R4 Web: USB audio mode setting.** Settings row, switch flow, reboot wait,
   reverted message, explicit "Keep this" decision (4.2 step 6). Depends on
   R3. Uma first for copy. -> Uma, then Ruby
5. **R5 Screen Settings entry.** Core setting + picker + confirm + FFI command
   tag. Depends on R2 (R3 for the shared core types). -> Uma, then Ruby
6. **T1 Hardware proof, desk hosts.** Pico 2 W and custom board on macOS: both
   modes enumerate and play; switch both ways via debug remote and via web;
   forced bad trial (a test hook that skips the commit) reverts in 2
   attempts; existing-install pin observed on an upgraded board; G2 soak.
   Depends on R2 (R4 for the web leg). -> Tess
7. **T2 Gates G1, G3, G4** (headset voice in UAC1, Windows 11, PlayStation).
   Needs Andreas (headset, a Windows PC, a PS). Depends on T1. -> Tess with
   Andreas
8. **D1 Flip the fresh-install default to UAC1.** One value plus release
   notes. Depends on T2 and Andreas's G5 call. -> Ruby
9. (Follow-up, not a child until Andreas asks) volume-sync M2 over HID for
   UAC1 direction B; 48 kHz mic alternate if a PS rejects 16 kHz; minimal
   descriptor set if a PS rejects the composite device.

Existing beads: `pico-link-tn0q` and `pico-link-a74u` are superseded by R1.
Close them when R1 merges and keep their branches as references.

## 12. Risks

- A wrong runtime DESC_LEN misparses the whole config. Mitigated by the
  checker comparing both arrays and by R1's UAC2 byte-identity gate.
- Moving TLV instance creation earlier: if the flash-bank init has a hidden
  dependency on BTstack state, boot breaks on every board. R2 must boot-test
  all three boards before anything else.
- A commit signal too weak (a host that reads FU but cannot stream) would
  commit a non-working class. Acceptable: the user still has the web/Settings
  switch. The trial exists for the cases where they could not.
- PlayStation specifics are unverified (sec 8). G4 is the only real evidence.
- Op-mask space: 4 bits left after op 27.
