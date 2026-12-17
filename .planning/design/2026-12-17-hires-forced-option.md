# 96 kHz setting: an "Only 96 kHz" option (pico-link-f1rf.16.9, H6)

Ada, 2026-12-17. Status: Proposed. Amends `2026-12-17-hires-as-setting.md` (rev 2).
Base: origin/main e7735970. Markers: [V] verified in code, [U] unverified host behaviour.

## 0. Should we build it? (read first)

What Only 96 kHz buys over On is narrower than it sounds:

- **LDAC already runs at 96 kHz with On.** The codec rate comes from the offered max
  rate (`pl_usb_hires_offered()`, codec_ldac.c), not from the host rate. A host at
  48 kHz gets the 48->96 interpolator. So Only 96 kHz does not change *whether* LDAC 96
  starts. It changes whether the host sends real 96 kHz samples or we upsample 48.
- **The host already remembers its choice.** macOS (Audio MIDI Setup) and Windows
  (Default format) keep the rate per device, and bcdDevice 0x0146 is stable while On.
  So "persist the host-negotiated rate as a preference" has nothing for us to persist.
  The only real gap is **the rate a host picks the first time it sees the device.**
- **It adds a new failure: a host that cannot play 96 kHz gets silence, with no crash.**
  With On, that host just picks 48.

A cheaper option fills the same gap without that failure: **"On prefers 96".** With On,
report CUR = 96000 at enumeration and list 96000 first (UAC2 RANGE, UAC1 tSamFreq). Hosts
that adopt the device's current rate open at 96. Hosts that can't do 96 still pick 48.
No new state, no wire change, about one small bead. The catch [U]: we don't know if
macOS or Windows adopt CUR/first-listed on first sight. That takes one Mac measurement
with a fresh device identity (a new serial, or delete the CoreAudio device plist).

**Recommendation:** run the H6-0 spike first (sec 6). If macOS opens a fresh device at
96 kHz, ship "prefers 96" as the behaviour of On and close H6 as not needed. If it
doesn't, or Andreas wants a guarantee anyway, build Only 96 kHz as designed below.
It is a sound design: opt-in, it recovers by itself during the trial, and the three ways
out (screen, web, BLE) never depend on audio. Its one remaining cost is sec 3.3.

## 1. State encoding

PL:S:15 has not shipped in any release (v0.19.0 does not contain it) [V, git grep on
the tags]. So the record can be redefined now, with no migration. **Gate: H6b must merge
before the first release that contains H2a.** If it lands later, a downgrade still
falls back to Off safely (see below).

| Surface | Today (H2a) | With Only 96 kHz |
|---|---|---|
| PL:S:15 `[ver 1, on, pending]` | on 0/1; pending 0 none, 1 off, 2 on | byte 1 becomes **mode** 0 Off / 1 On / 2 Only 96; pending 0 none, else **1 + target mode** (1..3). Version stays 1. Values 0/1 keep their meaning, so existing dev records read the same. |
| Older image reading mode 2 or pending 3 | n/a | `pl_uh_state_valid` fails -> `h_repair` -> Off, record rewritten (usb_class_logic.h:257-260) [V]. Downgrade = Off. Safe and not locked. |
| Op 32 SET_USB_HIRES | 0/1 | **0/1/2**. 2 on an image without Only 96 support -> INVALID. Same BLE rule (60 s uptime, cfg_router.c:599-602). |
| GET_INFO | v12, byte 102 `usb_hires` (bits 0-4) | **v13** appends byte 103 `usb_hires_mode`: bits 0-1 committed mode, bits 2-3 pending (0 or 1 + target), bit 4 the last revert was an Only 96 trial, bit 5 this boot's host asked for a rate we refused. Byte 102 keeps its v12 meaning, with ON set for mode >= 1. An old web build sees Only 96 as "On", and turning it Off with op 32 0 still works. |
| Backup | key 12 u8 0/1; **2 is rejected and fails the whole restore** (backup.rs:539-542) [V] | key 12 stays 0/1 (1 when mode >= 1). **New key 13 `[only96]` 0/1**, always emitted. Older firmware skips key 13 (unknown key) and restores On. Restore: 12=1 + 13=1 -> mode 2; 13=1 with 12=0 -> Off; 13 on an image without support -> mode 1. |

The rider logic (`pl_uc_candidate_cfg`, :163-167) generalises from `hi: bool` to
`mode: u8`. `pl_uc_cfg_t` becomes `{cls, mode}`. `pl_usb_hires_offered()` stays (mode >= 1),
and `pl_usb_hires_only96()` is added. Crash-revert (sec 5.2 of the parent) is unchanged:
"96 offered" crashed -> mode 0, class kept. boot_health bit 7 still means offered.

## 2. Descriptors and rates (mode 2)

- **UAC2:** RANGE returns one subrange {96000}. GET CUR returns 96000 from enumeration.
  SET_CUR accepts 96000 only and STALLs 48000, which counts bit 5 `rate_refused`.
  Same alt and EP 388 as On.
  The RANGE loop at usb_audio.c:131 needs `n = 1` and the first rate from
  `pl_usb_uac_rate_hz()`.
- **UAC1:** Type I with bSamFreqType 1, tSamFreq 96000. That is OFF's 11-byte shape
  (`PL_UAC1_SPEAKER_DESC_LEN`) with a different rate. The CS ISO EP declares no frequency
  control, as with Off. EP 388. Endpoint GET_CUR returns 96000, SET_CUR 48000 is refused
  and counted.
- **bcdDevice:** bit 5 (0x0020) = Only 96, so 0x0166 for UAC2 and 0x01E6 for UAC1
  (0x01E5 without mic). Windows then re-reads a set of rates that differs from On's.
  Ruby confirms bit 5 is free (usb_descriptors.c:122 area).
- **Rate:** `pl_usb_uac_rate_hz()` (usb_class.c:30, today a constant 48000) returns 96000
  in mode 2, so main.c:615 starts the ring at 96000. The H1 rate switch never fires
  because only one rate is accepted. interp48 is never used. Sinks with LDAC 96k
  run direct. Every other sink (LDAC 48-only, SBC, AAC, aptX) uses decim96.
- Descriptor checker: add Only 96 variants for both classes. DPRAM is the same as On.

## 3. Recovery: a host that cannot play 96 kHz

### 3.1 Commit only when audio actually streams (Only 96 trials)

Today a trial commits on **any** speaker-function audio-class request
(usb_audio.c:266/283/305/319 -> usb_class.c:112-118). A host that can't play 96 kHz still
reads volume and clock entities when it binds, so it would **commit Only 96 and then play
nothing**. That is the hole. The rule for a trial whose candidate mode is 2:

- **Commit** = the speaker AS interface is set to alt 1 **and** at least 1 s of ISO OUT
  packets has arrived (counted in the pump, latched like `s_audio_req_latch`). Control
  requests do not commit.
- **Fail** = no commit within **90 s** of mount. Today's limit is 15 s
  (`PL_UC_FAIL_TIMEOUT_MS`), but the stream only starts when something plays. The confirm
  asks the user to play something. When the time runs out, the device reboots and reverts
  **at once**: a timeout on an Only 96 candidate is final and does not spend a second
  attempt, because a host that can't play 96 kHz won't learn to on a retry. A crash still
  follows the normal two-attempt rule.
- The device reverts to the **committed** mode (Off or On), sets last_result REVERTED
  and sets the v13 bit 4. Class and On trials keep today's commit signal.
- Debug command `TRIALNOSTREAM` blocks the stream commit, so H6f can prove the revert on a
  Mac (H5 also noted it needs a way to fail a trial).

### 3.2 Ways out later (none depend on audio)

Device screen: USB audio page. Web page: the vendor interface enumerates whatever the
audio does. Phone: BLE op 32 (CYW43 boards). The PL_BOARD_HAS_DISPLAY 0 boards need a
computer with the web page.

### 3.3 After a commit (the remaining cost)

Once committed, Only 96 is kept across reboots and hosts. We can't tell "nobody is playing"
from "this host can't play 96", so **there is no automatic revert after a commit**. The
safety net is to make the cause visible, without changing anything on its own. If a host
asks for a rate we refuse (bit 5, e.g. Linux or a console sending SET_CUR 48000), the
device shows a notice that offers one press to switch to On. Home's rate qualifier reads
"96 kHz only" while the mode is 2. A host that refuses silently (no SET_CUR) shows
nothing. That case goes to the field (PS5, some Windows setups [U]).

## 4. UI (DRAFT strings, ux-copy + copy-editor before merge)

- Device row "96 kHz audio": values **Off / On / Only 96 kHz**. It is a field cycle like
  the codec field. Pending shows as today.
- Confirm when choosing Only 96: "Your computer will always play at 96 kHz. If it can't,
  you'll hear nothing. Play something now. If it doesn't play in 90 seconds, it goes back."
- Revert notice (bit 4): "Your computer didn't play at 96 kHz. Set back to {On/Off}."
- Refused-rate notice: "This computer asked for 48 kHz. Switch to On?" [Switch] [Keep]
- Help: "On: your computer picks 48 or 96 kHz. Only 96 kHz: always 96 kHz. Some
  computers and consoles can't do this and stay silent."
- Web UsbModeCard: the Switch becomes a three-way segmented choice when info_ver >= 13 and
  SUPPORTED. Below v13 it stays the On/Off switch. The confirm and the notice use the
  same copy. Changelog: "tested on macOS only."

## 5. Test plan

- **Host (C logic tests):** mode and rider round-trips; mode 2 or pending 3 on the
  old-image path repairs to Off; stream commit vs control-only (no commit); 90 s timeout
  is final for mode 2 and stays two attempts for others; crash-revert from mode 2 -> 0;
  power-cut orders (PL:S:15 before 12) with mode 2.
- **Rust:** key 12/13 every combination plus an old backup with key 12 only; op 32 value 2
  gating; GET_INFO v13 golden fixture; model and notice.
- **Checker:** Only 96 UAC2/UAC1 byte sizes, one subrange, bcdDevice 0x0166/0x01E6.
- **Hardware, Mac (Tess):** Audio MIDI Setup lists only 96000 for both classes and opens
  at 96; XM3 LDAC 96 direct (`interp` counters 0); SBC sink on decim96; a trial commits on
  play; `TRIALNOSTREAM` -> revert in 90 s to the previous mode; device, web and BLE all
  leave Only 96; downgrade to a pre-H6 image -> Off. Windows and PS5: unverified, left to
  the field.

## 6. Beads (children of pico-link-f1rf.16, after H5)

| Bead | Scope | Deps | Owner |
|---|---|---|---|
| H6-0 | Spike: "On prefers 96" (CUR 96000 at enumeration, 96000 first). Measure the first-sight rate on macOS with a fresh identity. Decide sec 0. | H5 | Ruby + Tess |
| H6a | Copy: row values, confirm, revert and refused notices, help, web, changelog | H6-0 says build | Uma + copy-editor |
| H6b | Firmware state and wire: PL:S:15 mode, rider, op 32 = 2, GET_INFO v13 byte 103, stream commit, 90 s final timeout, `TRIALNOSTREAM`, Rust model, backup key 13, host tests | H6-0 | Ruby |
| H6c | Descriptors and rate: UAC2/UAC1 Only 96, `pl_usb_uac_rate_hz()` = 96000, bcdDevice bit 5, refused-rate counter, checker | H6b | Ruby |
| H6d | Device UI: three-value row, confirm, notices, Home qualifier | H6a, H6b | Ruby |
| H6e | Web: segmented choice, v13 parse, fallback for older versions | H6a, H6b | Ruby |
| H6f | Hardware proof on the Mac (sec 5) | H6c-e | Tess |

Order: H6-0, then H6b, then H6c with H6a in parallel, then H6d and H6e in parallel, then
H6f. Memory: under 200 B (one descriptor variant, one byte, two latches). This matters
because the debug-remote build with BLE has 644 B free (H5).
