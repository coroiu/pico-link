# HD voice: B toggles the headset microphone (UX)

**Date:** 2026-12-07
**Author:** Uma (ux-designer)
**Bead:** `pico-link-1q4u.2` (epic `pico-link-1q4u`; architecture is `pico-link-1q4u.1`, Ada, in parallel)
**Mocks:** `mocks/2026-12-07-hd-voice/` (generator `voice_mock.py`; Helvetica stands in for u8g2 fonts)
**Status:** Proposed

## 1. Decision summary

| Question | Answer |
|---|---|
| Where | Home **status face**, custom board only. B on the menu face stays "back". |
| What B costs today | Nothing. B is **inert** on the status face (home.rs:582-598, rail draws it blank); nothing moves. |
| Rail label | Names the mode B goes to: `voice` when off, `music` when on. Blank while switching. |
| Mic-live indication | Red filled `MIC` chip in the title bar on **every screen**, plus a `MIC` level bar in Home's meter strip that moves when you talk. |
| Quality drop | Shown, not hidden: codec hero reads `mSBC`, stat line `Voice 16 kHz`, hint `music is mono, lower quality`. |
| Confirm on enable | No. Dedicated button, instantly reversible, loud indication. Guarded against B-mashing instead (section 4). |
| Headset call button | While on: ends voice mode (back to music). While off: unchanged (play/pause). Never turns the mic on. |
| Disconnect / switch / reboot | Voice off. Never resumes on its own. Not persisted. |
| Web | `MIC` pill in the TopBar (all tabs) + a toggle on the Home device card with the quality caveat. |
| Pimoroni | Nothing: no label, no chip, no web toggle. Capability flag, not a greyed control. |

## 2. Assumptions (Ada decides these; the UX below holds either way unless noted)

- A1. **Voice mode = HFP SCO/eSCO with mSBC**: 16 kHz mono both ways. A2DP is suspended while it is on, so
  host playback reaches the headset through the same 16 kHz mono channel. This is true for every BR/EDR
  headset (no LE Audio here), so the quality-drop messaging is load-bearing, not a maybe.
- A2. **The USB microphone is always enumerated** on the custom board and returns silence while voice is off.
  Toggling never re-enumerates USB (that would cut playback and make the host re-pick devices).
  If Ada instead adds/removes the mic interface, the switching state gets longer and the web must expect a
  reconnect; the device UX does not change.
- A3. **CVSD fallback** (8 kHz narrowband) for headsets without mSBC: recommended *allowed*, shown honestly as
  `CVSD` / `Voice 8 kHz`. If Ada forbids it, those headsets fall into "failed" (section 3).
- A4. Switching takes 0.5-2 s with an audible gap; music does not crossfade.
- A5. Whether the AG fakes an active call (+CIEV call=1) to make headsets route SCO is Ada's call. If it does,
  the headset may play a call tone and its button sends AT+CHUP; section 5 maps that.
- A6. Volume: title-bar volume keeps showing whatever Ada maps HFP AT+VGS to (0-15 scaled to %). No new UI.
- A7. Effects/EQ in voice mode: Ada's call. If bypassed, no UI change (FX line can stay; do not add a warning).

## 3. States and flow

```
                   no headset / HFP SLC not up / Pimoroni
                   B inert, rail blank, no chip
                               |
                     SLC up (HFP AG connected)
                               v
   +---------> OFF (music)  rail B "voice" ------------------------------+
   |              | B                                                    |
   |              v                                                      |
   |         STARTING  rail B blank, stat line "Starting mic..."         |
   |           |           \  timeout ~4 s / SCO rejected                |
   |      SCO up            v                                            |
   |           |        FAILED -> back to OFF + fault-strip row          |
   |           v            "Mic didn't start" (X "why?")                |
   |         ON (voice)  rail B "music", MIC chip, MIC meter bar         |
   |           | B / headset call button / host-side nothing             |
   |           v                                                         |
   |        STOPPING  rail B blank, stat line "Back to music..."         |
   +-----------+                                                         |
                                                                         |
   ON + SCO drops (ACL still up) -> OFF + fault row "Mic link dropped"   |
   any state + disconnect / device switch / reboot -> voice off ---------+
```

| State | Rail B | Title bar | Hero (status face) | Meter | Mock |
|---|---|---|---|---|---|
| Unavailable (Pimoroni) | blank (as today) | - | unchanged | unchanged | - |
| No headset | blank | - | existing disconnected hero | - | `voice-none` |
| Connected, HFP not up / headset has no HFP | blank | - | unchanged | unchanged | `voice-nohfp` |
| Off | `voice` | - | LDAC / 990 kbps as today | OUT L/R | `voice-off` |
| Starting | blank (presses ignored) | - | codec dims to TEXT_SECONDARY, stat line `Starting mic...` | OUT L/R | `voice-starting` |
| On | `music` | red `MIC` chip | `mSBC`, `Voice 16 kHz`, hint `music is mono, lower quality` | OUT (mono) + MIC | `voice-on` |
| Stopping | blank | chip stays until SCO is down | `Back to music...` | OUT L/R | `voice-stopping` |
| Failed | `voice` (retry allowed) | - | back to music + fault row `Mic didn't start` | OUT L/R | `voice-failed` |

Notes:
- **No live-looking button that only says "no".** A headset without HFP never shows `voice`; the device page
  gets a line `Microphone  Not supported` (or `Narrowband only` under A3) so the user can find out why.
- The chip stays up through STOPPING: the chip means "the mic could be hearing you", so it clears only when
  that is no longer true.
- FAILED and "SCO dropped" reuse the **fault strip** (new FaultKeys, same retire rules, X "why?"). The why
  page says: "The headphones refused the microphone link. Some headphones only allow it during a call from a
  phone. Music is unaffected." No new popup machinery.

## 4. Input details

- Toggle fires on **press edge**, no auto-repeat, ignored in STARTING/STOPPING.
- **Back-mash guard.** B is "back" everywhere else, so a user hammering B to get home would land on the status
  face and switch the mic on. Rule: a B press within **800 ms** of a Back that *landed on* the status face
  (navigator pop to Home, or menu face -> status face) is swallowed. One quiet press after arriving works.
  This is the only reason I do not ask for long-press; if the guard proves fiddly, long-press B (600 ms) is
  the fallback.
- Menu face: B stays "back to status face" (unchanged). This is face-dependent, unlike the `hr30` Y ruling,
  but it is the same rule B follows everywhere: back when there is somewhere to go back to, and the rail
  always says which.
- Encoder and A/X/Y on Home are unchanged.

## 5. Headset call button

- **ON:** call/multifunction press (AT+CHUP, or the AVRCP play/pause the headset sends) = leave voice mode.
  The universal meaning of that button mid-call is "hang up", and that is what users will try.
- **OFF:** unchanged; play/pause via AVRCP. It **never** enters voice mode. An accidental pocket press must
  never open a hot mic.
- Long-press voice assistant (AT+BVRA): ignore for now. A possible later opt-in setting "Headset button
  starts voice" is the only way it should ever enter voice mode.

## 6. Visual spec

- **Title chip:** filled STATUS_ERROR rounded rect (r=3), 30x12, centred on title mid-y. Content: mic glyph
  (open_iconic_all 1x `microphone`; Ruby to verify the codepoint renders, `_tf` fonts drop unknown glyphs
  silently; text-only `MIC` is the fallback) + `MIC` in the label font, BACKGROUND colour.
  Position: **inboard-most** of the right cluster (left of battery), 6 px gap, so its arrival moves nothing.
  Width budget at 320: ~218 px title clip minus 36 = ~182; "Pico Link" needs ~60. At 240 it is never drawn.
- Red is shared with faults, but the shape differs (filled chip vs text/glyph), and red "on air" is the most
  widely understood mic convention there is. Not amber: amber here means "worth a look", not "you are live".
- **On every screen**, not only Home: a user in Settings or the pairing wizard must still see the mic is live.
- **Meter:** in voice mode the two bars become `OUT` (host mix, mono) and `MIC` (headset mic level, peak of
  decoded mSBC). `MIC` label in STATUS_ERROR. A moving mic bar is the proof users trust most.
- **Hero:** codec hero `mSBC` (or `CVSD`), stat line `Voice 16 kHz` (value font), hint line in label/hint
  font TEXT_SECONDARY. `AUTO` badge is dropped in voice mode (no ABR).
- **Screensaver / dim tiers:** if any blank tier exists on the device, voice mode must either inhibit
  blanking or keep the chip drawn. A dark screen with a live mic is the one state this design must not allow.

## 7. Web companion

- **TopBar:** red `MIC` pill (dot + text), leftmost of the right cluster (inboard of battery), all tabs,
  `aria-label="Microphone live"`, `data-testid="chrome-mic"`. Absent when off.
- **Home device card:** row `Microphone (HD voice)` with a switch (red when on).
  Captions: off `Turn on for calls. Music drops to mono, lower quality, while on.`; on
  `Mic is live. Music plays in mono at lower quality.`; starting `Starting mic...` (switch disabled);
  failed `Mic didn't start. This headset may not support it.` (warning colour).
  Row hidden when no headset, when HFP is not up, and on Pimoroni (capability absent from telemetry).
- Codec line on the card follows the device: `mSBC  Voice 16 kHz`.
- The switch needs a host op (set voice on/off) and telemetry fields (state enum, codec). That is a protocol
  decision for Ada; if it is deferred, ship the pill and a read-only status line first.
- Mock: `voice-web.png`.

## 8. Follow-ups (not this bead)

- Host opens the mic while voice is off: show `Host wants mic - B` hint on Home (needs the device to see the
  USB mic stream start). Better than auto-switching, which would surprise.
- Headset-button-starts-voice opt-in (section 5).

## 9. Handoff

- **Fern:** (a) a chrome fact visible on every screen (mic chip) — today title-bar extras come from the focused
  widget's ChromeContribution, so this needs an app/navigator-level source; (b) meter strip relabel + MIC bar
  without breaking damage keys (fold only what is drawn); (c) the back-mash guard needs "last Back landed on
  status face at t" somewhere Home can read.
- **Ada:** confirm or overturn A1-A7; state enum Off/Starting/On/Stopping + failure reason; capability flag
  (compile-time on custom board, runtime per headset: hfp_slc_up, msbc_supported); mic level; host op + telemetry.
- **Ruby:** status-face B binding + rail labels, hero voice rendering, two FaultKeys + why text, device-page
  `Microphone` line, web pill + card row. Verify on the 320x240 emulator face; screenshots of every row of the
  state table.
