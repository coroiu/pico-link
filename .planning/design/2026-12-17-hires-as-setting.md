# 96 kHz as an opt-in toggle under Standard and Compatible (pico-link-f1rf.16)

Ada, 2026-12-17. Status: Proposed (revision 2). Base: origin/main cab3239a.
Revision 1 (8c2f79d2, branch bd-pico-link-f1rf.16) encoded 96 kHz as usb_class
values 3/4. **Andreas rejected that (bead DECISION 2026-12-17 06:06): 96 kHz is a
separate toggle with its own persisted setting and backup key; the mode picker
stays Standard / Compatible.** This revision replaces revision 1 entirely.

Andreas's constraints (bead comments): default OFF; "safe on a weak link" only
means the connection can still be established, more drops at 96 kHz are fine;
no backwards-compatibility effort beyond what is free; no community tester
script (f1rf.16.7 closed).

Markers: [V] verified in code at the cited line, [I] inferred, [U] unverified
host behaviour, needs a hardware check.

## 0. Decisions in one table

| Question | Decision |
|---|---|
| Model | Two independent axes: **class** (1 Compatible/UAC1, 2 Standard/UAC2, unchanged) and **96 kHz** (0/1, new). Neither is encoded in the other anywhere: wire, flash, backup, C, Rust. |
| Persist | **PL:S:15** (next free; 13 hide, 14 phone control are taken), 3 bytes [version 1, on, pending]. PL:S:12 layout unchanged. |
| Backup | **Key 12** (next free; 9 class, 10 hide, 11 phone control taken), u8 0/1, always emitted. |
| Host op | **Op 32 SET_USB_HIRES** (next free; ops 28-31 taken), `on` u8 0/1. Same BLE rule as op 27 (60 s uptime only). |
| GET_INFO | **info_ver 12**, one byte `usb_hires` appended at **offset 102** (phone_control is 101). Bits: 0 supported, 1 on (committed), 2 offered this boot, 3 change pending, 4 last revert was the 96 kHz change. `usb_modes_supported` drops bit 3 (0x06 again). |
| Apply | A toggle change re-enumerates through **the existing trial machine**, generalised from "trial a class" to "trial a USB configuration (class, 96)". One trial at a time; one attempt counter. |
| Crash-revert | Two early crashes with 96 kHz offered: **toggle OFF, class kept**. |
| Migration | Committed or pending usb_class 3 (v0.19/v0.20 Hi-res) -> class 2 + toggle ON, written once at first boot, idempotent. Backup key 9 = 3 -> same. Op 27 with 3 -> no-op (as any unknown class today). |
| UAC2 / UAC1 / rate switch / LDAC | Unchanged from revision 1 (sec 1-3 below): both classes advertise 48+96 when ON, host picks; LDAC rate fixed per connection; no mid-stream BT restart; ring flush + converter switch. |
| Memory | < 1 KB new. |

## 1. UAC2 with 96 kHz ON (unchanged from rev 1)

Facts [V]: the clock entity is host-programmable; rates live in the GET RANGE
reply (usb_audio.c:116-124, `N_SAMPLE_RATES 1u` at usb_audio.c:37); SET_CUR
SAM_FREQ at usb_audio.c:143-151. TinyUSB allocates ISO DPRAM at open sized to
the largest wMaxPacketSize over all alts (audio_device.c:1755-1821).
`CFG_TUD_AUDIO_FUNC_1_MAX_SAMPLE_RATE 96000` under PL_HIRES_USB (default ON,
CMakeLists.txt:1182) already sizes EP 388 / SW FIFO 1552 (tusb_config.h:126-145).

- ON: one alt, wMaxPacketSize 388 (today's `usbd_desc_cfg_hires`,
  usb_descriptors.c:322-336). RANGE replies two subranges {48000},{96000};
  GET CUR returns the current rate (48000 until set); SET_CUR accepts 48000 and
  96000, STALLs others, and **latches** the rate for sec 3 (no ring access in
  the control callback).
- OFF: byte-identical to today's Standard (196 B EP, one subrange). Checker pins it.
- bcdDevice: bit 6 (0x0040) = "96 kHz offered" (today's PL_BCD_DEVICE_HIRES,
  usb_descriptors.c:122), bit 7 = UAC1. So UAC2+96 keeps 0x0146 (Windows cache
  continuity for migrated Hi-res users), UAC1+96 is 0x01C6 (0x01C5 without mic).
- Host [U, H5]: macOS lists both rates in Audio MIDI Setup; Windows offers both
  in Default format. Others unknown and not tested (no tester script).

## 2. UAC1 with 96 kHz ON (unchanged from rev 1)

Facts [V]: Type I format with one discrete 48000 (usb_descriptors.h:229); the CS
ISO endpoint declares no frequency control (usb_descriptors.h:233); endpoint
requests answer a fixed rate (usb_audio.c:282-302, uac_req_logic.h:81-99).

- ON: Type I format 11 -> 14 B, bSamFreqType 2, 48000 then 96000; CS ISO EP
  bmAttributes bit 0 = 1; EP 388 B; speaker GET/SET_CUR rate-aware and latching;
  mic stays 16000. `PL_UAC1_SPEAKER_DESC_LEN` and the checker's `UAC1_FUNCTION`
  get a 96 variant. OFF byte-identical.
- DPRAM +192 B (448 vs 256 after 64-byte rounding, dcd_rp2040.c:69-82), under
  the 3712 B `epx_data` (check_usb_descriptors.py:31).
- Host [U]: consoles with two UAC1 rates are the real risk. Contained by: opt-in,
  the trial machine (a host that never sends an audio request reverts), the device
  screen, the web, and BLE op 32.
- Diagnostic `rate_mismatch`: packets whose size says the other rate.

## 3. Runtime rate change (unchanged from rev 1)

No Bluetooth restart, ever: BTstack cannot reconfigure vendor codecs
(a2dp_source.c:242-280) [V]; our codec change is a full reconnect
(bt.c:2687-2707) [V]. **The codec rate is fixed for the connection; the host
rate only moves the converter in front of it.**

| Toggle / sink | Codec rate | Host 48 | Host 96 |
|---|---|---|---|
| OFF, any sink | 48 | direct | (not offered) |
| ON, LDAC sink with 96k (caps byte 6 & 0x04) | 96 | 48->96 interpolator (new) | direct |
| ON, LDAC 48-only, SBC, AAC, aptX/HD | 48 | direct | 96->48 decimator (decim96.c) |

- Interpolator: decim96's mirror (same half-band taps, zero-stuffed polyphase,
  SRAM). `rate_path_logic.h:21-33` gains `PL_RATE_PATH_INTERP_48_96`; the
  a2dp.c:1808 fill branch handles it; the quiesce _Static_assert (a2dp.c:2770)
  covers one interpolator block.
- **LDAC selection reads the offered max rate, not the ring rate** [V trap]:
  codec_ldac.c:84 (`pl_ldac_local_caps_byte6(pl_pcm_rate_hz())`, evaluated at
  SEP registration while the ring is 48), :93 and :510. The offered max rate is
  96000 when **this boot's 96 kHz flag** (sec 5.3, `pl_usb_hires_offered()`) is
  set, else 48000. Revision 1 derived it from class 3/4; that is gone.
- Switch sequence: control callback latches `s_rate_pending` and sets
  `s_rate_switching` (ISR push drops while set, counted `rate_switch_drops`);
  next superloop: `pl_a2dp_core1_quiesce_and_wait` (a2dp.c:2734), IRQ off,
  `pl_pcm_set_rate_hz(new)` (pcm_ring.c:68-77, drop its boot-only contract),
  reset converter history, drain servo, host_clock_ref; IRQ on; A2DP to PRIMING
  with the flush accounting (a2dp.c ~5144). The firmware's own part is the re-prime cushion (30 ms of audio, a few ms of work); the host's stream restart before it (alt 0 idle, then PCM again) is host-owned and measured about 0.8 s on macOS (H5b), so the audible gap is ~0.8 s there, not ~30 ms. The log reports `host_idle_ms` and `fw_prime_ms` separately (`gap_ms` is their sum). Re-prime give-up is 3 s (host went away). AVDTP stays open.
- Every consumer of `pl_pcm_rate_hz()` / `pl_pcm_bytes_per_ms()` reads it live
  (fault.c, usb_audio.c short-packet count, drain_servo, host_clock_ref,
  voice_dsp). main.c:613 sets 48000 at every boot.
- Ring: static 64 KiB under PL_HIRES_USB, capacity tracks the rate (170 ms).

## 4. The trial machine, generalised to a USB configuration

The unit a trial protects is what the host sees at enumeration: (class, 96).
A toggle change can stop a host binding (two UAC1 rates on a console) just like
a class change, so it gets the same protection. Two independent trial machines
would let two trials overlap with one attempt budget and no way to say which
failed; one machine over the pair has neither problem.

### 4.1 Records

- **PL:S:12** (usb_class_logic.h:51-62, unchanged layout, v1): committed class,
  trial class (0 = no trial), attempts, last_result.
- **PL:S:15** (new): `[version=1, on, pending]`. `on` = committed toggle.
  `pending` = 0 no change riding the trial, 1 trial wants OFF, 2 trial wants ON.
  Absent = (on 0, pending 0). Read in `pl_persist_usb_class_boot` before
  tusb_init, like PL:S:12. Same CRC/classify discipline as PL:S:12
  (`pl_uc_classify`; a newer/longer record is FOREIGN: run OFF, never rewrite).

**Invariant: a trial is pending iff PL:S:12.trial != 0.** The candidate
configuration is `(PL:S:12.trial, pending ? pending - 1 : on)`. A toggle-only
change sets PL:S:12.trial = committed class plus a rider. Today
`pl_uc_boot_decide` drops `trial == committed` as never-created
(usb_class_logic.h:146-153); the new rule drops it only when the **candidate
equals the committed configuration** (rider absent or equal to `on`).

Why a rider instead of a PL:S:12 v2 with two more bytes: a v2 record reads as
FOREIGN on v0.19/v0.20 (`pl_uc_classify`, :93-104), which pins UAC2 after a
downgrade. With the rider, an older image sees `trial == committed`, drops it,
ignores PL:S:15, and runs the committed class at 48 kHz. Downgrade is free.

### 4.2 Pure logic (usb_class_logic.h, host-tested)

Introduce `pl_uc_cfg_t {uint8_t cls; bool hi;}` and a `pl_uh_state_t {on, pending}`.
Signatures (Ruby may rename; the shape is the contract):

```c
pl_uc_boot_t pl_uc_boot_decide2(kind12, const pl_uc_state_t *s12, kind15,
                                const pl_uh_state_t *s15, bool store_existing,
                                uint8_t default_class, bool crash_revert);
// out: use = {cls, hi}, next12, next15, write12, write15, trial_boot,
//      ram last_trial_cfg (what reverted)
bool pl_uc_request_cfg(pl_uc_state_t *s12, pl_uh_state_t *s15, pl_uc_cfg_t want);
bool pl_uc_commit2(pl_uc_state_t *s12, pl_uh_state_t *s15);
```

- **Request** composes onto the pending candidate: op 27 changes `cls`, op 32
  changes `hi`, the other axis keeps the candidate's value. Candidate equal to
  committed = cancel the trial (both fields cleared). Attempts reset to 0.
- **Boot**: attempt counting exactly as today. At the limit: clear trial and
  rider, last_result REVERTED, RAM `last_trial_cfg` = the candidate.
- **Orphan rider** (pending != 0, PL:S:12.trial == 0): drop it, write PL:S:15.
- **Commit** (host audio request on a trial boot, usb_class.c): PL:S:15 `on` =
  candidate.hi, pending 0; PL:S:12 committed = trial, trial 0, COMMITTED.
- **Write order, always PL:S:15 before PL:S:12.** A power cut between them
  leaves PL:S:12 still showing the trial, so the next boot repeats an
  already-applied step (idempotent). The reverse order could leave an orphan
  rider that silently loses a commit.
- **Write failure** on a trial boot (`pl_uc_boot_write_failed`, :245-251):
  either record failing falls back to the committed configuration.
- Value 3 and `PL_UC_CLASS_HIRES` leave `PL_UC_MODES_SUPPORTED`; `pl_uc_class_valid(3)`
  is false. 3 survives only as `PL_UC_CLASS_LEGACY_HIRES`, read by migration.

### 4.3 Internal representation

`pl_uac_mode_t` loses `PL_UAC2_HIRES` (main.c:612). Descriptor selection,
usb_audio.c rate answers, bcdDevice and the checker take `(mode, hi)`. A single
`pl_usb_hires_offered()` (set once at boot from the decision, read by codec_ldac.c,
usb_audio.c, boot_health.c) is the only runtime source of "96 kHz this boot".
Rust: `model.usb_class` stays 1/2; a new `model.usb_hires { supported, on,
offered, pending, last_revert_hires }`. Never compare a class to 3 anywhere new.

## 5. Migration, crash-revert, backup, ops

### 5.1 Migration from v0.19/v0.20 Hi-res (first boot of the new image)

In `pl_uc_boot_decide2`, before anything else, on a CRC-valid PL:S:12 whose
fields are sane once 3 is allowed (today's `pl_uc_state_valid` with 3 accepted):

| Stored PL:S:12 | Becomes |
|---|---|
| committed 3, no trial | committed 2; PL:S:15 on 1 |
| committed 3, trial 1 or 2 | committed 2, on 1; trial kept, rider OFF (v0.19 meant that class at 48) |
| committed 1/2, trial 3 | trial 2, rider ON (if that equals committed, the trial is dropped) |
| committed 3, trial 3 | impossible (dropped as never-created), treat as committed 3 |

Attempts and last_result are carried. Both records written (PL:S:15 first);
the migration is a pure function of the stored record, so a power cut before
the PL:S:12 write simply reruns it. No trial is started: a migrated user was
already enumerating as UAC2 at 96, and UAC2+96 offers a superset of that.
The PL:S:12 existing-install pin (corrupt record -> UAC2) is unchanged; a
missing PL:S:15 is OFF.

### 5.2 Crash-revert (f1rf.10, generalised)

- boot_health.c (:25, :44, :59): `class_run` keeps its byte; **bit 7 = 96 kHz
  offered** (`pl_boot_health_set_class(cls | (hi ? 0x80 : 0))`). The RAM layout
  and magic are unchanged, so a v0.19/v0.20 RAM record that says 3 reads as
  "96 offered" too (legacy alias).
- `pl_uc_crash_eval` (:213-221): the condition becomes "previous boot ran with
  96 kHz offered", not `class_run == HIRES`.
- On revert with no trial pending: PL:S:15 on 0 (class kept), PL:S:12
  last_result REVERTED, RAM `last_trial_cfg = {committed, hi=1}`. A pending
  trial is still left to the trial machine. Log line names "96 kHz".
- f1rf.13 (pure hang not counted) is unaffected and stays open.

### 5.3 GET_INFO v12

`PL_CFG_INFO_VERSION` 11 -> 12 (usb_config_itf.h:313); append
`uint8_t usb_hires` after `phone_control` (wire offset 102; update the size
_Static_assert and the golden fixture). Bits:
`PL_CFG_USB_HIRES_SUPPORTED` (0, image built with PL_HIRES_USB),
`_ON` (1, committed), `_OFFERED` (2, this boot), `_PENDING` (3, a rider is
pending), `_LAST_REVERT` (4, the last revert's candidate differed from committed
in the 96 axis: the notice names 96 kHz). `usb_class_last_trial` (offset 100)
keeps naming a class: when only the toggle reverted it carries the committed
class and bit 4 tells the host which axis failed. `usb_modes_supported` = 0x06.

### 5.4 Op 32 SET_USB_HIRES

Payload `on` u8 0/1, else INVALID. `UNKNOWN_OP` without PL_HIRES_USB. Goes
through `pl_uc_request_cfg`, reboots like op 27 (usb_class.c request path,
usb_class.h:79 shape). BLE: allowed, same `pl_uc_ble_switch_refusal` uptime rule
(:356-358), no streaming guard (l838.16 is on main: usb_class_logic.h:333-341).
Op table in host_op.rs:28-38 and "ops 33 and up reserved".

### 5.5 Backup

- Export: key 12 `[on]` always (like key 11). Key 9 never carries 3.
- Restore: key 9 and key 12 combine into **one** candidate and one trial
  (`usb_class_after_restore`, host_op_backup.rs:241 and :481 become a cfg).
  Key 9 = 3 (an old backup) means `{2, hi 1}` unless key 12 is present, which
  wins for the 96 axis. Key 12 on an image without PL_HIRES_USB: no change.
- Older firmware restoring a new backup skips key 12 (unknown keys skipped,
  backup.rs:30). Free.

## 6. Device UI and web

- **Device (screen boards; PL_BOARD_HAS_DISPLAY 0 boards use web/BLE only):**
  USB audio page = the Standard / Compatible picker (the "Hi-res" row at
  core/src/app/usb_class.rs:78 and its screens/usb_audio.rs entry are removed)
  plus one row under it: the 96 kHz toggle, showing On/Off and "pending" while a
  rider is pending. Changing it confirms first (the sound cuts while the dongle
  restarts), then calls the request path. Revert notice: names 96 kHz when
  bit 4 is set, else the class as today. Help/info pages lose "Hi-res".
- **Web UsbModeCard** (web/src/pages/dongle/UsbModeCard.tsx): two-option class
  picker plus a switch, shown when info_ver >= 12 and SUPPORTED. On older
  firmware (info_ver < 12) the card shows Standard / Compatible only, renders
  an active class 3 as Standard with "96 kHz", and offers no Hi-res option
  (the cure is a firmware update; no legacy write path is kept in the web).
  Current sample rate in telemetry (f1rf.11 leftover) rides this bead for the
  Home rate qualifier.
- **The shipped v0.19.0 "Hi-res" pieces:** the device row, help text, revert
  wording and web option are deleted, not renamed; the 0.19.0 changelog entry
  stays as history. The new changelog line says Hi-res became a 96 kHz switch
  under Standard and Compatible and that the setting carries over. All new and
  changed strings go through ux-copy + copy-editor (H0). Drafts only: row
  "96 kHz audio"; help "Lets your computer send 96 kHz audio. Only helps if
  your music is 96 kHz."; revert "96 kHz didn't work after two tries. It's off again."
- Old web build on new firmware sending op 27 = 3: no-op (unknown class). The
  live site deploys from main, so this window is short.

## 7. Memory (custom board, free 11420 release / 8660 debug-remote)

Interpolator 248 B history + ~0.3 KB SRAM code; UAC1 96 descriptor +3 B; RANGE
+12 B stack; PL:S:15 RAM 2 B; GET_INFO +1 B. < 1 KB total; H1 and H2 paste the
stack-check lines for both builds.

## 8. Beads (children of pico-link-f1rf.16, one supervisor each)

| Bead | Work | Deps | Owner |
|---|---|---|---|
| .1 H0 | Copy via ux-copy + copy-editor: toggle row, help, confirm, revert notice (96 kHz vs class), web switch, older-firmware web wording, changelog. | none | Uma + copy-editor |
| .2 H1 | Pipeline: runtime ring-rate switch (debug `RATESW 48/96`), interpolator + path, LDAC from the offered max rate via `pl_usb_hires_offered()`, live-rate audit, host tests. | none | Ruby |
| .8 H2a | Setting plumbing: PL:S:15, pl_uc_* generalised to (class, 96) with rider, migration of 3, crash-revert drops the toggle (boot_health bit 7), op 32 (C + Rust), GET_INFO v12 byte 102, modes 0x06, backup key 12 + key 9 = 3 mapping, Rust model fields, `pl_uac_mode_t` loses HIRES, `pl_usb_hires_offered()`. Host tests for every table row in sec 4-5. | none | Ruby |
| .3 H2 | USB: descriptors and requests take (mode, hi): UAC2 two-rate RANGE/SET_CUR, UAC1 two-rate descriptor + EP requests, latch into H1's switch, bcdDevice bit 6 on both classes, checker variants, `rate_mismatch`. | .2, .8 | Ruby |
| .4 H3 | Device UI: picker + 96 kHz row, confirm, pending state, revert notice, help pages, remove Hi-res row. Strings from H0. | .1, .8 | Ruby |
| .5 H4 | Web: UsbModeCard switch, info_ver 12 parse, older-firmware rendering, remove Hi-res option, current rate in telemetry. Strings from H0. | .1, .8 | Ruby |
| .6 H5 | Hardware proof, Mac: OFF descriptors identical; ON shows 48+96 for both classes; rate switches while streaming (XM3 interp/direct, SBC/aptX decimator), gap per switch, 10 min each; **migration from a board committed to 3 on v0.20.0** (class 2 + ON, no trial, still enumerates); toggle via device, web, BLE op 32; toggle trial revert (force no audio request); crash-revert drops the toggle; custom board without antenna connects ON. | .2-.5, .8 | Tess |

Release gate: H5 green. Changelog says tested on macOS only.

## 9. Risks and debt

- **Cheap and right:** one trial machine over the pair; a rider record instead
  of a PL:S:12 version bump (downgrade stays free).
- **Debt to watch:** the rider's two-record commit relies on the write order in
  sec 4.2; H2a must test the power-cut orderings, not just the happy path.
- Consoles with Compatible + 96 [U]: opt-in, trial revert, screen/web/BLE off switch.
- LDAC 96k for 48 kHz content costs core1 load and weak-link drops for opted-in
  users (f1rf.15 open, not a release blocker).
- Hosts that SET the rate mid-stream: covered by the switch flag, unproven [U].
