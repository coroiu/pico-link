# Mic boost as an effect setting: UX (Uma, 2026-12-08)

Bead: pico-link-1q4u.13. Desk pass on main 38406ac. Report-only; Ada owns the wire/ABI and C details named here.

Built on: 2026-09-25-dsp-effects-ux.md (effects list/editor/device picker, plus the ryw.7/ryw.12 implementation notes:
save-on-change, locked editor, PREAMP row), 2026-09-25-dsp-effects-stage.md (blob v1, PL:P slots, C never parses the
blob), 2026-12-07-hd-voice-ux.md (B toggle, MIC chip, OUT/MIC meter), and the standing rule "effects are global presets
assigned to devices; forgetting a device never loses one".

Evidence: first hardware test 2026-12-07 measured speech peaks of 7106/32767 (about -13 dBFS) with the Mac input slider
already at max. The fix has to be gain on the device, before the USB mic.

## 0. Recommendation

**Mic boost is a field of the effect, called MIC BOOST.** It has seven steps, Off / +3 / +6 / +9 / +12 / +15 / +18 dB. It defaults
to Off, and a peak limiter always sits behind it. It applies only to the uplink (headset mic -> USB mic) and only in
voice mode.

You get it the same way you get any effect: assign an effect to the headset. There is no new device-page row, no
Settings entry, and no new screen.

Options considered:

| Option | Survives forget | New UI surface | Fits "FX setting" | Verdict |
|---|---|---|---|---|
| A. Field in the effect (preset blob) | yes | one editor row | yes | **Recommended** |
| B. Per-device setting (device page row) | no: lost on forget | device-page row and a device-record schema bump | no | rejected |
| C. One global setting (Settings) | yes | Settings row | no | rejected: mic sensitivity differs per headset, and C is wrong the moment a second headset is paired |

Why A:
- Mic sensitivity belongs to a headset model, and effects are already the per-headset sound profile. Assigning an
  effect is per device, so A acts per device in practice, but it lives in the global store.
- Forgetting and re-pairing a headset is one picker press to restore, exactly like the EQ.
- The canned names already include **Meetings** and **Speech**, which are the natural homes for a boost.

The cost of A: someone who wants a boost but no EQ must create an effect with crossfeed Off and flat bands. That
program is structurally bypassed on playback (0 biquads, crossfeed off, bit-exact), so it costs nothing. The empty-state
note and the voice-mode hint (sec 5) point users to this.

## 1. Values

- Ladder: **Off, +3 dB, +6 dB, +9 dB, +12 dB, +15 dB, +18 dB**, stored as u8 0..6 (or as dB; Ada decides). Every edit takes 6 presses
  or fewer, and there is no key repeat.
- Off means unity gain. The display reads "Off", not "0 dB", which matches CROSSFEED's words.
- **Default Off** for a new effect and for every existing or imported effect. The per-field fallback for a missing
  field is Off.
- Arithmetic for the measured headset: -13 dBFS peaks become about -7 dBFS at +6 and about -1 dBFS at +12, where the
  limiter catches the loudest syllables. A +6 recommendation is a starting point, not a default.
- No negative values. "Too loud" is fixed by the host slider; the problem we measured is the opposite one.
- Cap at +18. The original cap was +12; Andreas tested +12 on hardware (2026-12-08, no distortion) and asked for
  more. The higher steps raise the noise floor with the speech and keep the limiter busier.

## 2. Clipping protection (behaviour spec; Ada/Ruby own the DSP)

- The mic path must **never hard-clip**. The boost is applied as gain followed by a peak limiter, with a ceiling of
  **-1 dBFS**.
- Attack: no sample may exceed the ceiling. mic_out (firmware/src/voice.c:197) already receives a whole decoded frame,
  so the frame peak is known before any output. That gives one frame of lookahead for free. Gain must not step within a
  frame: ramp it.
- Release: about 200 ms back toward the set boost. Speech at +6 should show no audible pumping. Tess listens to a host
  recording at +6 and +12.
- With MIC BOOST Off, the path is **bit-exact** with today's (no multiply). This is the A/B arm, as with the effects
  bypass.
- A gain reduction of 6 dB or more sustained over 1 s sets a "limiting" flag for the UI (sec 4). This is a
  telemetry bool, not an alert.
- The UI MIC meter and the web mic level read **post-boost, post-limiter**, because that is what the host records. This
  is the same principle as the post-DSP playback meter. The console log keeps the pre-boost peak for diagnosis, and adds
  the post-boost peak.

## 3. Device editor: one new value row

```
+------------------------------------------+-----+
| Meetings                                 |  A  |
+------------------------------------------+     |
| CROSSFEED               <  Off       >   |     |
|------------------------------------------+-----+
| BAND                  <  2 . peak  >     |  B  |
| FREQ                  <  250 Hz    >     | back|
| GAIN                  <  0 dB      >     +-----+
| Q                     <  1.4       >     |  X  |
|------------------------------------------+ off |
|>MIC BOOST               <  +6 dB     >   +-----+
| NAME                  <  Meetings  >     |  Y  |
| Mic live - peaks -7 dB                   |     |
+------------------------------------------+-----+
```

- Position: its own section after the band block and before NAME. It is a different signal path from everything
  above it, so it gets its own divider.
- In the **locked (imported) editor**, MIC BOOST stays **editable**. Locking protects the imported EQ curve, and the mic
  is not part of that curve. It sits after PREAMP and the band rows, before NAME.
- It is a value row (Left/Right, chevrons, clamp at both ends, DIVIDER-dim chevron at the end of the range). Saves on
  every change, per the ryw.7 ruling.
- Y (reset) on MIC BOOST sets it to Off. Unlabelled when already Off.
- X (bypass) is unchanged and affects **playback only**. Bypassing the mic is not useful: you cannot hear yourself,
  because there is no sidetone.
- Height: the unlocked editor was budgeted at about 224 px for 6 rows. A 7th row (+28 px) probably does not fit without
  scrolling. Ruby measures with the existing budget test. If it overflows, the editor scrolls (FieldList already scrolls
  in the locked editor); do NOT drop the section gaps or shrink the row height to force a fit. Initial focus stays on
  CROSSFEED.
- Live preview (rule 1 of the effects design) applies to the boost too: while the editor is open, the edited boost is
  live on the mic if voice is on.

Footer when MIC BOOST is focused. This replaces the playback footer for this row only, because the playback footer
says nothing true about the mic:

| State | Footer (helvR08) | Colour |
|---|---|---|
| Voice on, not limiting | `Mic live - peaks -7 dB` (post-boost peak over the last ~1 s, whole dB) | TEXT_SECONDARY |
| Voice on, limiting flag set | `Limiting - try less boost` | STATUS_WARNING |
| Voice off, custom board | `For the mic in voice mode (B on Home)` | TEXT_SECONDARY |

- The peak readout is the only live element on this screen. Update it at the meter cadence and fold only the drawn
  string into the paint key, per the damage-key rule.

## 4. Other surfaces

- **Device page:** no change. The EFFECT row already names the effect, and that is the one place to choose it.
- **Effects list:** no change. The trailing "N devices" count remains the useful number.
- **Home, voice mode:** when the connected device's effect has a boost above Off, the FX stat line reads
  `FX Meetings . mic +6`. It is clipped before the meter column, with the name ellipsised first and the `mic +N`
  suffix kept. Outside voice mode the line is unchanged (`FX Meetings`), because the boost is not doing anything then.
- **Home, voice mode, limiting:** no banner and no fault key. The amber footer in the editor is where it can be fixed.
  A fault strip for "your voice is loud" would be noise during a call.
- **Hint for users with no boost:** in voice mode, if the effect is Off or the boost is Off, AND the post-boost peak
  stays below -18 dBFS over 10 s of speech-level activity, show nothing on Home. This is deferred (sec 7). The
  editor's voice-off footer and the empty-state note carry discoverability for now.
- **Effects empty-state note** gains a second sentence: "Mic boost lifts a quiet headset mic in voice mode." Custom
  board only.

## 5. Web companion

- In the Effects tab editor, a **Mic boost** segmented control (Off / +3 / +6 / +9 / +12 / +15 / +18) sits in its own section
  below the bands. It uses the same control pattern as Crossfeed and the same save path, because it is part of the
  preset.
- Caption: `Raises a quiet headset mic in voice mode. A limiter prevents clipping.` When voice is on: a small live mic
  level bar next to it (the same telemetry as the MIC pill and card), plus `Limiting` in the warning colour when the
  flag is set.
- It stays editable on imported or locked effects, matching the device.
- Import (AutoEQ, etc.) never sets it. It stays Off. "Replace an imported effect with this name" **keeps** the existing
  boost, like it keeps crossfeed and assignments (the caption at EffectsTab.tsx:729 gains "its mic boost").

## 6. Pimoroni (no voice: CYW43439 SCO is dead)

- The row is **absent** on the device and on the web, driven by the same capability flag that hides the B toggle and
  the MIC pill. It is never greyed out.
- The field is still **stored and round-tripped**, because it is part of the blob. A backup taken on the custom board
  and restored on a Pimoroni, then migrated back (vu67 S8), keeps the boost. The Pimoroni editor must preserve a
  nonzero boost it cannot show; save-on-change rewrites the whole blob.
- The editor height budget on Pimoroni is unchanged, because the row is absent.

## 7. Deferred

- A "your mic is quiet" hint on Home (sec 4) with an auto-suggested boost.
- An auto-gain (AGC) mode in place of fixed steps. Not now: AGC pumps on silence and fights the host's own processing
  (macOS voice isolation, Teams, Zoom).
- HFP +VGM (headset-side mic gain). BTstack's AG can send it, but headset support is spotty and unmeasured. Worth one
  hardware probe on the test headset. If it works, it is better than digital gain (less noise), and MIC BOOST could map
  to it first and fall back to digital gain. Not a UX change.
- A noise gate or high-pass filter on the mic. These are separate effects fields if ever wanted.

## 8. Handoff

- **Ada:**
  - Blob wire change for the field. The ryw.12 fallback locks an unrecognised blob version, so check that a v2 blob
    read by older firmware degrades acceptably.
  - How the resolved boost reaches C. C never parses the blob, so the boost travels in the resolved program, or in a
    sibling take, the way preamp does today, at the matching ABI bump.
  - Limiter placement in voice.c mic_out, and the limiting flag in telemetry.
  - Confirm the Off path stays bit-exact.
- **Fern:** nothing new. It is an existing value row, plus a row-specific footer: a footer chosen by focused row, which
  the editor may already do for "Too much boost".
- **Ruby:**
  - The editor row (unlocked and locked), Y reset, the focused-row footer, and the Home FX suffix in voice mode.
  - Capability gating.
  - The web segmented control and caption.
  - Preserve-on-replace for imports.
  - Height budget test.
- **Tess:**
  - Zoomed screenshots of the editor with MIC BOOST focused, in all three footer states, on 240 and 320.
  - Pimoroni editor without the row.
  - Host recording at Off (bit-exact against main), +6 and +12: peak at or below -1 dBFS, no audible pumping at +6.
  - A round-trip test proving the Pimoroni editor keeps a nonzero boost.
