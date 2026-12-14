# Software volume for sinks without AVRCP absolute volume (bead pico-link-31ej)

Implementer: Sonnet (Ruby). Advisory design by Ada, 2026-12-14. Extends
.planning/design/2026-09-02-volume-sync.md sec 5 ("do not attenuate PCM locally"),
which stays true for sinks that hold the volume themselves.

## 0. Safety invariant (governs every choice below)

Let g(L) be the gain the user asked for at canonical level L. The firmware must never
make (sink gain) x (dongle gain) exceed g(L). Too quiet for a moment is fine. Too loud
is not.

Consequences:
- Until the sink has CONFIRMED that it holds the volume, the dongle attenuates.
- Dongle gain goes DOWN at once (a one-block ramp). It goes UP only at a limited slew
  rate.
- The mode only moves toward software volume once it is decided. It never moves from
  software volume back to unity within a connection.

## 1. Detection: what BTstack actually gives us (pico-sdk 2.1.1 source, verified)

- s_avrcp_volume_notify_support (a2dp.c:1320) tracks VOLUME_CHANGED NOTIFICATION
  support. That is a different capability from accepting SET_ABSOLUTE_VOLUME. Do not
  use it to decide the mode. It is also unreliable: in avrcp_controller.c:795-850, a
  NOT_IMPLEMENTED reply to REGISTER_NOTIFICATION hits `default: return`, so no event
  is emitted and the flag stays UNKNOWN forever.
- BTstack does NOT parse the remote's SDP SupportedFeatures (0x0311, the Category-2
  bit). avrcp.c stores only the PSM, the AVCTP version and browsing. There is no
  capability bit to read.
- THE AUTHORITATIVE SIGNAL: AVRCP_SUBEVENT_SET_ABSOLUTE_VOLUME_RESPONSE carries the
  response ctype (avrcp_controller.c:1100-1110, byte 5), read with
  avrcp_subevent_set_absolute_volume_response_get_command_type(). ACCEPTED (0x09)
  means the sink holds the volume. REJECTED (0x0A) or NOT_IMPLEMENTED (0x08) means it
  does not.
  - EXISTING BUG to fix as part of this work: a2dp.c:1477-1483 ignores the ctype.
    pl_avrcp_vol_response() treats every reply as success. On REJECTED, the "applied"
    byte is an error code, not a volume.
  - A reply shorter than the vendor header is dropped at avrcp_controller.c:973
    without any event. Silence is therefore a real outcome. Today it ends in
    PL_AVRCP_VOL_GIVE_UP after 3 x 1.5 s.
- NOTHING IS SENT AT CONNECT TODAY. volume.c emits only on a change. An abs-vol sink
  whose interim level equals s_level is never probed. Add an explicit probe.

### Mode machine: new firmware/src/swvol_logic.h, host-testable, pure

    UNKNOWN --(SET response ctype == ACCEPTED)-------------------------> ABS
    UNKNOWN --(REJECTED | NOT_IMPLEMENTED | GIVE_UP with no response
               | no AVRCP cid 5 s after A2DP stream open
               | AVRCP released while A2DP stays up)-------------------> SW
    ABS     --(AVRCP released while A2DP stays up)---------------------> SW
    any     --(A2DP disconnect / device switch)------------------------> UNKNOWN

- SW is sticky until disconnect. ABS ignores later REJECTED or timeout replies; those
  are transient link trouble, not a capability change.
- PROBE: after AVRCP connects, send one SET_ABSOLUTE_VOLUME at the first of these two
  points: (a) the interim VOLUME_CHANGED arrives, or (b) 1 s passes.
  - Value with a known sink level: the level the sink reported (no audible change).
  - Value with an unknown sink level: min(s_level, PL_SWVOL_PROBE_CAP=64).
    1. If that lowers the level, route the lower value through volume.c as a
       DEVICE-source change first, so the host slider and the Home VOL number agree.
    2. Send it through the existing s_avrcp_vol path. Do not add a second sender.
    3. Reason: if the sink accepts, it jumps to this value. Cap it.
- In SW mode, stop sending SETs from pl_a2dp_avrcp_volume_service: drain and discard
  the latch. This avoids AVCTP chatter on a link with a crackle history.
- Mode lives in 0xFF (BTstack IRQ) context, like s_avrcp_cid. It is one byte, read by
  thread context.

## 2. Gain derivation (core 0, thread context)

Compute in the superloop right after pl_volume_service():

    target_q16 = (mode == ABS)                                   ? 65536
               : (muted || level == 0 || pl_usb_audio_fu_mute(0)) ? 0
               : PL_SWVOL_Q16[level_or_default]

- Publish it as one aligned volatile uint32_t, which is atomic on the M33. Core 1
  reads it once per block. No lock is needed.
- READ pl_volume_level() DIRECTLY, NOT THE AVRCP LATCH. voice.c consumes that latch
  during calls (pl_voice_volume_service).
- UNSET LEVEL: s_level boots at 0, but the FU reports 0 dB (fu_volume[] is
  zero-initialised, usb_audio.c:36). If no host SET, sink report or device step has
  happened since boot, level 0 would mean silence in SW mode, and the device would
  look broken.
  - Add pl_volume_is_set() (volume.c sets it on any accepted edge).
  - Until it is set, use PL_SWVOL_DEFAULT_LEVEL = 96 (-12.1 dB).
  - Do not change s_level's boot value. voice.c:379 relies on "0 = nobody set".
  - Gate T0: log whether macOS SETs FU volume on attach. If it does, the default is
    only a fallback.

## 3. Curve

- Use the dB the host already believes it is setting: the declared UAC2 RANGE
  (usb_audio.c:178) is -127..0 dB in 0.39 dB steps. So
  gain_dB(L) = (L - 127) * 100 / 256, and L = 0 means mute.
- PL_SWVOL_Q16[128]: a const table with [127] = 65536 and [0] = 0. Level 1 is about
  -49.6 dB.
- The macOS slider curve is honoured as it is. Do not invent a second curve.

## 4. Where the gain goes in the PCM path

In pl_a2dp_fill (a2dp.c ~1938-1966), on CORE 1, which is the encoder core by default:

    pl_pcm_read -> pl_dsp_rt_process -> pl_a2dp_accumulate_levels (meter)
                -> pl_dsp_rt_apply_volume (NEW) -> codec->encode

- AFTER THE DSP. EQ and crossfeed work on the full-scale signal with their own
  preamp. The volume stage only attenuates (at most unity), so it adds no clipping
  after the DSP saturator.
- AFTER THE METER. The meter stays pre-gain in both modes. In ABS mode the sink
  applies the gain, so the meter is pre-gain there by construction. Measuring
  post-gain only in SW mode would make the Home meter behave differently per
  headphone. This matches the existing "volume in the title bar, the meter reads
  pre-gain" decision.
- PUT IT IN dsp.c WITH THE pl_dsp_rt_ PREFIX AND __not_in_flash_func. Then
  cmake/check_dsp_not_in_flash.cmake covers it for free; core 1 code in XIP flash is
  this project's known render and encoder tax. It is a separate function, not folded
  into the DSP program's preamp: Rust owns that program and its crossfade, and volume
  must not cause a program resubmit.
- KERNEL:
  - Exact bypass when the current and target gain are both 65536.
  - Otherwise, per sample, ((int32)s * g + 0x8000) >> 16 (round to nearest).
    -32768 x 65536 fits in int32.
  - Linear per-sample interpolation from the previous block's gain to this block's
    gain, which removes zipper noise.
  - Slew per block (128 frames, 2.67 ms): decreases jump to the target in one block.
    Increases rise by at most one level-step equivalent per block, about 340 ms full
    range.
- COST: 256 MACs per block, a few us at 150 MHz. LDAC encode and DSP (<=300 us
  budgeted) dwarf it. Add PL_SWVOL_WORST_CASE_US (10) to the quiesce _Static_assert
  sum next to PL_DSP_WORST_CASE_US. Codec-agnostic: SBC, aptX and LDAC share this
  loop.
- NO DITHER. Round to nearest only. The LDAC, aptX and SBC quantisation noise is far
  above the 16-bit LSB. Digital attenuation lowers SNR by the attenuation amount in
  any design. Widening the pipeline to 24-bit for this alone would be gold-plating.

## 5. Mute

AVRCP-mode mute is unbuilt (volume.c s_muted is never set; FU mute is stored but
unused). SW mode honours FU mute (pl_usb_audio_fu_mute(0)) and pl_volume_muted() for
free, through target_q16 = 0.

Wiring host mute in ABS mode (mute = send level 0, keep pre_mute, per volume-sync sec
5) is a SEPARATE BEAD. Do not grow this one.

## 6. Headphone buttons in SW mode

- If the sink changes its own local volume, it multiplies with ours. There is nothing
  to do, and it cannot be observed.
- If it sends AVRCP passthrough VOLUME_UP/DOWN (0x41/0x42) to our target, those land
  at a2dp.c:1426 "not mapped" today. IN SW MODE ONLY, map press events to
  pl_volume_device_step(+/-PL_VOLUME_STEP_PERCENT) via the existing thread-context
  command path. Push into a ring from the 0xFF IRQ; never call volume.c's thread API
  from the IRQ.
- That moves the canonical level, the PCM gain, the host slider (FU report) and the
  Home number together.
- In ABS mode, keep ignoring them. Those sinks change their volume and notify us.
- The existing PASSTHROUGH log line shows on hardware whether a given sink sends them.

## 7. HFP voice (custom board, PL_BOARD_HAS_VOICE)

- Voice audio does not go through pl_a2dp_fill, so no gain stage acts during a call.
  Call volume stays AT+VGS as today.
- After the call, the SW target follows whatever level voice.c fed back through
  pl_volume_notify_sink (voice.c:586). That is consistent behaviour: the canonical
  level moved.
- An HF without remote volume control has the same problem on the voice path. File it
  as a separate follow-up; it is out of scope here.

## 8. UI

- The Home VOL number already shows the canonical s_level and is correct in both
  modes. NO UI CHANGE IS REQUIRED FOR THE MVP.
- Expose the mode through the debug-remote stat line, e.g. a VOLMODE command or an
  added field in the existing "vol" prio slot: unknown|abs|sw. That makes it provable
  on hardware.
- Follow-up bead (Uma): a headphone-detail row reading "Volume: Headphones / Dongle".
  It needs a new event field across the FFI, so keep it out of this bead.
- Follow-up bead: a per-device override Auto / Dongle, persisted per BD_ADDR. It
  covers sinks that ACCEPT the SET and then ignore it. Android ships a "Disable
  absolute volume" developer option for exactly that class of broken sink. It has not
  been measured here, so do not build it until such a sink appears.

## 9. Tests

HOST (C, alongside tests/test_avrcp_volume_logic.c):
- Mode machine:
  - Only ACCEPTED leads to ABS.
  - Each of REJECTED, NOT_IMPLEMENTED, GIVE_UP-with-no-response, the no-AVRCP timeout
    and an AVRCP release leads to SW.
  - SW is sticky. A disconnect resets to UNKNOWN.
  - A late REJECTED in ABS changes nothing.
- SAFETY PROPERTY TEST:
  - Model the sink: it applies g(L) only after it has ACCEPTED, otherwise unity.
  - Over random event sequences (connect, probe outcomes, level changes, release,
    switch), assert sink x dongle <= g(L) + 1 LSB at every block, including during
    slew.
- avrcp_volume_logic: pl_avrcp_vol_response now takes the ctype. Add cases for
  non-ACCEPTED replies.
- Table: monotonic, [127] = 65536, [0] = 0, each entry within +/-1 of
  round(65536 * 10^((L-127)*100/256/20)).
- Kernel:
  - Unity bypass is bit-exact.
  - Round-to-nearest is symmetric.
  - No overflow at -32768.
  - The ramp is continuous across blocks.
  - Decreases land within one block; increases are slew-limited.
- Unset level falls back to PL_SWVOL_DEFAULT_LEVEL.

HARDWARE (one agent on the board; short rounds):
1. Abs-vol headphones (94:DB:56:54:7C:F2):
   - The mode reaches "abs" within 2 s of connect.
   - Host slider behaviour is unchanged from main.
   - Dongle gain is 65536 after the ramp. Check with a debug readout of the applied
     gain; the meter is pre-gain, so it cannot show this.
   - A/B against main for LDAC drops/resync in the same RF environment.
2. SW path:
   - Add a debug-only "SWVOL FORCE sw|auto" command, compiled under PL_DEBUG_REMOTE
     only, to drive SW mode on the same headphones.
   - Check that the host slider changes loudness and that the abs-vol SETs stop.
   - Check by ear for zipper noise on slider drags.
3. Real non-abs sink: needs one from Andreas (typically a cheap speaker). This is the
   acceptance proof; the forced mode is not.
4. Bench: pl_dsp_rt_apply_volume us/block appears in the DSP timing report.

## 10. Which headphones this affects

Not verified. I could not confirm specific models from primary sources, so this design
names none. Absolute volume is AVRCP 1.4+ Category 2. Modern ANC headphones generally
have it, and our test headphones do (volume sync works on them today). The realistic
candidates are cheap speakers, older or budget headsets, and sinks that report
AVRCP 1.3. Treat the population as unknown until a real sink shows up in the logs.

## Task breakdown

One bead (Ruby), in this order:
1. Gate T0: log the first host FU SET after attach.
2. swvol_logic.h with its host tests.
3. ctype plumbing and the probe.
4. Kernel, wiring and the static-assert budget.
5. Passthrough mapping.
6. Debug readout and force command.

Then Tess runs hardware steps 1-2 and 4. Step 3 waits for a non-abs sink.

Follow-ups to file: ABS-mode host mute; HFP without remote volume; the UI mode row;
the per-device override.

## 11. Implementation notes (where the code is stricter than the above)

- A sink's VOLUME_CHANGED is held until the verdict and ignored in SW mode. It is
  remembered with its address across session resets, because BTstack reports the
  initial volume only once per AVRCP connection.
- ABS needs an ACCEPTED answer to the SET in flight, with no newer change pending
  and the sink holding no more than was asked.
- Core 1 selects unity from the mode, not from a published gain.
- The probe lowers the canonical level only if it is unset or higher, decided
  when volume.c applies it.
- Entering SW with the level unset sets it to PL_SWVOL_DEFAULT_LEVEL.
- Outside ABS, host changes skip the circuit breaker, and an HFP speaker-gain
  report may only lower the canonical level (sec 7 said it follows both ways).
