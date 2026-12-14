# Mic boost as an effect field: architecture (Ada, 2026-12-08)

Bead: pico-link-1q4u.13. Desk pass on main 6735589. Answers the Ada handoff in
`2026-12-08-mic-boost-fx-ux.md` sec 8. UX of record is that doc; this one owns
the wire, the seam to C, the limiter, and the step split.

## 0. Decisions in one screen

| Question | Decision |
|---|---|
| Where the field lives | Inside the 80 B preset blob. `BLOB_LEN` stays 80: no persist, backup, host-op or FFI length change |
| Which bits | Blob **v3**: v2 layout, but bytes 18-19 become `preamp_mic u16 LE` = 13-bit signed preamp cdB (bits 0-12) + mic boost step (bits 13-15) |
| Version written | **The lowest version that can represent the preset**: boost Off writes v2 byte-identical to today; boost > Off writes v3 |
| Older firmware reading v3 | Degrades to ryw.12's empty/locked/name-kept preset. Only presets that actually use the boost are affected |
| Strict host/backup input | Accept v2 (boost Off) and v3. Reject step > 6 and an out-of-13-bit preamp |
| How it reaches C | A **sibling pull** `pl_ui_take_mic_gain(ui, float *out)`, not a `PlDspProgram` field. Rust sends linear gain; `1.0f` exactly means Off |
| Limiter | In `voice.c mic_out`, float, per-frame, no added latency, ceiling -1 dBFS, release about 30 dB/s. Cost about 0.1% of core0 |
| Off path | Skips the gain loop entirely, so it is bit-exact. This is the A/B arm |
| Steps | 4 beads: A Rust data + FFI, then B (C limiter, hardware) and C (device UI) and D (web) in parallel |

## 1. The blob: no spare bits, so v3 reclaims three

v2 uses all 80 bytes (`1 + name 16 + flags 1 + preamp 2 + 10 x 6`) and the flags
byte is full (crossfeed 2, preamp_explicit 1, eq_locked 1, band_count 4). I
checked every field for slack a v2 reader would ignore. There is none that is
always free:
- Band slots past `band_count` are free only with fewer than 10 bands.
- Name bytes after the NUL are free only for names shorter than 16 bytes.
- freq_half_hz needs 16 bits (39690 max), `q_milli` needs 16 (Q_MAX 65), and
  kind_gain is already 3 kind + 13 gain bits.

Preamp is the slack. It is validated to -30..+6 dB (`validate.rs:23-24`), which
is -3000..+600 cdB and fits in 13 signed bits (±4095). kind_gain already packs
gain this way (`preset.rs:186-190`), so v3 reuses those helpers:

```
v3 bytes 18-19, u16 LE "preamp_mic":
  bits 0-12   preamp cdB, 13-bit two's complement, symmetric ±4095
              (only read when flags.preamp_explicit, as in v2)
  bits 13-15  mic boost step: 0 Off, 1 +3, 2 +6, 3 +9, 4 +12, 5 +15, 6 +18 dB; 7 reserved
```

Everything else is v2 byte for byte. In Rust it is a `MicBoost` enum
(`Off/Db3/Db6/Db9/Db12/Db15/Db18`, with `from_wire` clamping like `CrossfeedLevel`) and a
new `Preset::mic_boost` field. `Preset::new` and every v1/v2 decode default it
to `Off`.

**Store the step, not dB.** The ladder is a UX choice, and the step keeps 3 bits
enough. +15 and +18 were added to it (2026-12-08, after +12 tested clean on
hardware) without a new version.

### 1.1 Write the lowest version (this is the load-bearing choice)

`to_wire` emits v2 when `mic_boost == Off`, and v3 otherwise. Reasons:
- **Downgrade safety where it matters.** An older firmware reads a v3 blob as
  empty and locked. Its locked editor still lets CROSSFEED change, and
  save-on-change would then write an empty v2 over the preset, losing the EQ.
  That cannot be fixed retroactively. With lowest-version writes, the exposure
  is limited to presets that use the boost, which are all created after this
  ships.
- **Every existing golden stays valid.** That covers `library-golden`,
  `backupGoldenImage`, `library.fixture.test.ts` (asserts `blob[0] == 2`) and
  host-op tests. A boost-Off preset is bit-identical on flash, in backups and on
  the web.
- **No migration pass.** v2 on flash is already a valid "boost Off" encoding.

Cost: two writer branches. They differ only in the version byte and whether
bits 13-15 are set. The preamp field must be clamped to ±4095 in both branches,
which the validated range already guarantees. Accepted.

Rejected alternatives:
- **Always write v3.** This is simpler by a few lines, but it exposes every
  preset to the downgrade hole and churns every fixture.
- **Grow `BLOB_LEN` to 96.** This touches the persist record (version bump +
  migration), backup `EFFECT_REC_LEN`, host-op SAVE/PARSE_APO lengths and the
  web. It is the right move for the *next* field, not this 3-bit one.
- **A sidecar beside the blob** (the C record header or a `PL:M` record keyed by
  preset id). This puts a Rust-owned field outside the Rust-owned blob, so C
  starts carrying effect semantics. It also creates a second store to keep
  consistent in backup. Rejected as seam-blurring.

**Named debt:** after v3 the blob has **no slack left** (only the reserved
boost step 7). The next effect field means `BLOB_LEN` growth across
persist, backup, host-op and web. Record that in the INDEX entry so nobody tries
another bit-steal.

### 1.2 Readers

- **Tolerant `from_wire` (flash/echo):** v1, v2 and v3 dispatch. Step 7 clamps
  to `Db18`. Unknown versions still go to `from_wire_unknown`.
- **Strict `from_wire_checked` (host SAVE/PREVIEW, backup import, web):** accept
  **v2 and v3**. v2 must stay accepted, for two reasons:
  - backup images taken before this ships are all v2;
  - a cached older web app sends v2.
  Add two errors:
  - `MicBoostOutOfRange { step }` for a v3 step > 6;
  - `PreampOutOfRange { cdb }` for a v2 explicit preamp outside ±4095.

  The second one stops a v2 blob from being silently truncated when it is
  re-written as v3. Map both to the existing `OpError` for invalid values.
  Ruby picks the nearest existing code and adds none if one fits.

### 1.3 Harden the unknown-version fallback (cheap, forward-looking)

The ryw.12 doc comment says the fallback means "an older firmware ... can never
overwrite it through the editor". That is false today: the locked editor keeps
CROSSFEED editable and saves. Fix it from this firmware forward:
- Add a non-wire `Preset::foreign: bool`, set only by `from_wire_unknown`.
- The device editor renders every row read-only for a foreign preset and never
  emits `SavePreset`.
- Delete and assignment are still allowed.

This does not help a pre-v3 firmware reading v3, which is what 1.1 is for. It
does stop the same hole reopening for v4.

### 1.4 Backup / restore and migration (vu67 S8)

- Export copies flash blobs verbatim, so an image may hold a mix of v2 and v3.
  New firmware restores both.
- **Restore on older firmware fails whole** (`BlobVersion`) when any effect is
  v3. That is the existing strict contract and it is correct: no silent loss.
  S8 rule: flash both boards to the same main before migrating.
- Pimoroni preserves the field automatically: it lives in `Preset`, and
  `to_wire` writes it. The Pimoroni editor never shows the row, never touches
  the field, and save-on-change re-emits v3. Test: a v3 blob with Db6 is decoded,
  crossfeed is changed in the Pimoroni editor, the blob is re-encoded, and Db6
  survives.

### 1.5 Web import / library

- `library.ts` decodes v3 and encodes by the same lowest-version rule.
- The device must say it accepts v3. **Bump `PL_CFG_LIB_PROTO_VERSION` 1 -> 2**
  (`usb_config_itf.h:308`, already in GET_INFO v2) in bead A, together with the
  strict-reader change. The web writes v3 only when `libProto >= 2`. Against
  lib_proto 1 it hides the control and writes v2. Old firmware cannot apply a
  boost anyway.
- **Voice capability.** The web has no board/voice signal today. Bead D appends
  a `features u8` to GET_INFO (bit 0 = voice, from the same `PL_BOARD_HAS_CYW43`
  split that compiles voice.c), using the existing append discipline. The web
  row is absent when bit 0 is clear (Uma sec 6).
- AutoEQ/APO import never sets the boost. "Replace an imported effect" copies
  the old preset's `mic_boost` onto the new one, alongside crossfeed. This is in
  core's replace path, so the device and web agree.
- **Deferred:** a live mic level and "Limiting" on the web. Telemetry page 0 has
  no mic data today, so this is a separate telemetry append, filed as a
  follow-up. The web control ships without it.

## 2. How the boost reaches C

**Sibling pull, not a `PlDspProgram` field.** The playback program is the wrong
carrier, for three reasons:
- It goes to core1's DSP engine through the submit/ack handshake, while the mic
  path runs on core0 in voice.c.
- X-bypass turns the program Off, and Uma says the mic boost must ignore bypass.
- Putting a mic field in it would make voice.c read dsp.c's program state, which
  couples two independent signal paths.

Rust:
- Add `App::mic_boost() -> MicBoost`. It has the same resolution order as
  `App::dsp_program` (`core/src/app/mod.rs:778`), minus bypass:
  1. editor preview draft;
  2. host preview draft;
  3. the connected device's assigned preset;
  4. otherwise `Off`.
  The debug override yields `Off`.
- Live preview in the editor and from the web therefore works on the mic with no
  extra code.
- `MicBoost::linear()` comes from a 7-entry const table:
  `1.0, 1.4125375, 1.9952623, 2.8183829, 3.9810717, 5.623413, 7.943282`.
  It is not `powf`, and `Off` is exactly `1.0`.

ui-ffi:
- `bool pl_ui_take_mic_gain(PlUi *ui, float *out_gain)`, newest-wins, with the
  same `last_*: Option` change detection as `pl_ui_take_dsp_program`
  (`ui-ffi/src/lib.rs:411-418`).
- The first call always returns true, so C learns `1.0`.
- This is a new export. No event or command ABI bump.

C:
- `firmware/src/main.c:878` already polls the DSP take. Add the mic take beside
  it under `#if !PL_BOARD_HAS_CYW43` (or the voice build guard Ruby finds), and
  call `pl_voice_set_mic_gain(float)`.
- voice.c stores the gain in a `static volatile float`. The writer is
  thread-context core0; `mic_out` runs from the BTstack run loop on core0. An
  aligned 32-bit store is atomic either way.
- C never sees dB or steps. This keeps dsp.h's "linear gain, Rust's job to
  convert" rule.

Telemetry back:
- `PlMicLevelPayload` gains `limiting: u8` (appended field; the union does not
  grow, which is the precedent for "purely additive, no `PL_EVENT_ABI_VERSION`
  bump" at `lib.rs:2046`).
- `pl_voice_take_mic_peak` gains a `bool *limiting` out-param.
- `voice_ui.c:55` fills it.
- Core stores it in the model's voice state for the footer.

## 3. The limiter in `mic_out` (voice.c:197)

Every call is one whole frame: mSBC delivers 120 samples at 16 kHz, and CVSD
delivers the upsampled `wide` chunk. So the frame peak is known before any
sample is written. Algorithm, with `C = 29205` (-1 dBFS) and `t` = the target
gain from Rust:

```
peak = max |x|                      // the existing scan; keep s_pcm_peak = pre-boost
if t == 1.0f && g == 1.0f:          // Off and settled: untouched pointer, bit-exact
    write pcm as-is; s_ui_peak from peak; return
gmax = peak ? C / peak : +inf
if t == 1.0f: gmax = +inf           // Off never attenuates below unity
g0 = min(g, gmax)                   // instant attack, applied at the frame boundary
g1 = min(g * rel(n), t, gmax)       // release about 30 dB/s; follows t down too
y[i] = sat16(lrintf(x[i] * lerp(g0, g1, i/n)))   // into a local int16 buffer
g = g1; if t == 1.0f && g1 <= 1.0f: g = 1.0f      // snap: Off becomes bit-exact again
s_ui_peak = max |y|                 // UI and web meter read post-limiter
```

- **No overshoot, by construction.** g0 and g1 are both at most C/peak, and every
  |x[i]| is at most peak, so every output is at most C. `sat16` is defensive
  only.
- **No added latency.** The cost is that the attack is a gain step at a frame
  boundary (7.5 ms), not a ramp across the previous frame. With speech at +6/+12
  that should be inaudible.
  - If Tess hears clicks on plosives at +12, the sustainable upgrade is a
    one-frame delay line: 7.5 ms more uplink latency and a 240 B buffer, which
    gives true lookahead so the attack can ramp across the held frame.
  - Do not "fix" clicks by clipping samples.
- `rel(n) = exp2f(RELEASE_DB_PER_S * n / (fs * 6.0206f))`. Precompute it per
  frame length (only 2 lengths occur), and use 30 dB/s to give Uma's ~200 ms for
  6 dB.
- **Limiting flag:** set while `g1 <= 0.5f * t` (6 dB of reduction) has held for
  at least 1 s of consecutive audio; clear it on the first frame above that.
- **Reset:** reset `g = 1.0f` and the flag state wherever voice start already
  zeroes `s_ui_peak` (voice.c:335).
- **Buffer:** a local `int16_t out[max frame]` on the stack, which is at most
  `2*CVSD_FS` samples (CVSD) or 120 (mSBC). `pl_usb_mic_write` already takes a
  const pointer.
- **Log:** the `voice: up` line prints `peak=pre/post`, plus a limited-frame
  count for the window.
- **Cost:** per sample, one fmul, one lerp step, `lrintf` and a saturate, at 16
  kHz mono. That is roughly 100-200k cycles/s, about 0.1% of a 150 MHz core.
  No measurement is needed before building.

## 4. Steps (4 beads, one supervisor each)

One agent would have to cover core, ui-ffi, C, device UI and web, which is
past the size that hit about 300k context before. Split by verification mode:

**A. Rust data + seam (Ruby; host tests)**
- `MicBoost` and `Preset::mic_boost`, v3 reader/writer with lowest-version
  writes, strict reader errors.
- `Preset::foreign` hardening (1.3) and preserve-on-replace.
- `App::mic_boost` and the `MicBoost::linear` table.
- `pl_ui_take_mic_gain` and the `PlMicLevelPayload.limiting` field, plus a model
  field for limiting.
- Bump `PL_CFG_LIB_PROTO_VERSION` to 2.
- Tests:
  - v2 golden byte-identical when boost is Off;
  - v3 round trip;
  - an older-reader simulation: v3 through `from_wire_unknown` is locked and
    foreign with its name kept;
  - strict accepts v2/v3 and rejects step 5 and preamp out of range;
  - Pimoroni-style preserve (1.4);
  - resolution order, including bypass not zeroing the boost.

**B. C limiter + wiring (Ruby; hardware; depends on A)**
- voice.c limiter (sec 3), `pl_voice_set_mic_gain`, the main.c take, the
  `take_mic_peak` limiting out-param and voice_ui.c.
- It is set from the debug remote or a hand-saved preset until C lands.
- Tess:
  - a host recording at Off, checked bit-exact against main by WAV hash on the
    same input if one can be had, otherwise sample-identical peaks;
  - at +6 and +12, peak at or below -1 dBFS;
  - listen for pumping and clicks.

**C. Device UI (Ruby; headless screenshots; depends on A, parallel with B)**
- The editor MIC BOOST row (unlocked and locked, absent for foreign) and Y
  reset.
- The focused-row footer in 3 states, the Home `mic +N` suffix in voice mode,
  the empty-state sentence, board gating and the height-budget test.

**D. Web (Ruby; vitest; depends on A, parallel with B/C)**
- `library.ts` v3 decode and lowest-version encode, gated on `libProto >= 2`.
- The GET_INFO `features` append (C + `info.ts`), the segmented control and
  caption, and the replace caption at `EffectsTab.tsx:729`.
- A follow-up bead covers the web live mic level and Limiting (the telemetry
  append).

## 5. Risks

- An older firmware or an older cached web app editing a boost-using preset
  loses its EQ. This is bounded by 1.1 and cannot be closed retroactively.
- The attack step clicks at +12. Section 3 gives the upgrade path, and it is
  decided by ear, not in advance.
- The blob is now full. The next field pays for `BLOB_LEN` growth (1.1).
