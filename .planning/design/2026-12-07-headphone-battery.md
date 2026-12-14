# Headphone battery level: channel choice and integration seam

Bead `pico-link-6cd0.1` (epic `pico-link-6cd0`). Desk pass, 2026-12-07, Ada.
Status: design proposal, not hardware-verified.

## Answer

| Board | Channel | Verdict |
|---|---|---|
| `pico_link_hw` (ESP32 HCI controller) | HFP **AG, service-level connection only, never SCO**. Battery from `AT+BIEV` (HF indicator 2, HFP 1.7) or Apple `AT+XAPL` / `AT+IPHONEACCEV` | **GO (desk)**, needs one hardware proof |
| Pimoroni (CYW43439) | none | **No battery.** HFP is settled impossible there (blc7, 2026-09-25, not reopened). Show nothing. |

## Why it works on the custom board

- **Battery reporting does not need SCO.** `+BIEV` and `+IPHONEACCEV` are AT
  commands on the HFP service-level connection (SLC), which is RFCOMM over the
  existing ACL link. The controller only carries ACL for it, and ACL already
  works at 3 Mbaud (A2DP LDAC 990). The controller's SCO path is irrelevant.
- **BTstack 1.6.2 (our tree, `~/.pico-sdk/sdk/2.1.1/lib/btstack`) already does both on the AG side:**
  - `hfp_ag.c:2457-2477` parses `AT+BIEV` for UUID `0x0002` (battery) and emits
    `HFP_SUBEVENT_HF_INDICATOR` (uuid, value 0-100). This needs
    `HFP_AGSF_HF_INDICATORS` in our AG features and `hfp_ag_init_hf_indicators()`
    listing the battery indicator.
  - `hfp_ag.c:2613-2631` handles `AT+XAPL` / `AT+IPHONEACCEV` and emits
    `HFP_SUBEVENT_APPLE_BATTERY_LEVEL` (`hfp_ag.c:916`). This needs
    `hfp_ag_apple_device` set (via the AG's Apple-accessory setter); otherwise
    BTstack answers ERROR. IPHONEACCEV is 0-9, so scale it to percent.
- **SCO stays impossible, and that is safe here.** Our ESP32 build has
  `CONFIG_BTDM_CTRL_BR_EDR_MAX_SYNC_CONN=0` (controller recipe). If anything
  attempts SCO, the controller refuses it with an HCI error. Unlike the
  CYW43439, it does not crash. BTstack's `hfp.c:894` auto-accepts a
  headset-initiated SCO request, but with 0 sync slots the accept fails
  cleanly. Do not change the ESP32 image.

## SLC-only AG profile (the anti-SCO configuration)

Advertise the minimum, so a conforming headset has no reason to request audio:
- AG features: `HFP_AGSF_HF_INDICATORS` only. Leave out codec negotiation (so
  there is no `AT+BCC`), voice recognition (`AT+BVRA` gets ERROR), in-band ring,
  three-way calling and ECNR.
- Never call `hfp_ag_establish_audio_connection`, and never drive the GSM model
  (no calls, so nothing triggers `hfp_ag.c:1110/1366/1416`).
- Indicators: the mandatory service/call/callsetup set, held static at "no call".
- Treat `HFP_SUBEVENT_AUDIO_CONNECTION_ESTABLISHED` with an error status as
  expected. Log it once and do nothing else.

## What we do not use, and why

- **AVRCP battery:** the only AVRCP battery notification is
  `AVRCP_NOTIFICATION_EVENT_BATT_STATUS_CHANGED`, a 5-state enum about the
  *target's* battery (normal/warning/critical/external/full). There are no
  percentages. Headphones as TG rarely implement it. `InformBatteryStatusOfCT`
  has no handler in our BTstack's target. It is not worth a primary path. It is
  an optional one-line probe later: enable the notification next to the volume
  one in `a2dp.c:1331`, where a rejection costs nothing.
- **BLE Battery Service 0x180F:** the ESP32 build is BR/EDR-only and
  `MAX_NR_HCI_CONNECTIONS=1`. It would need a dual-mode controller rebuild, a
  second (LE) link and SM bonding. Not worth it for the MVP.
- **Sony vendor RFCOMM** (the protocol behind the Headphones Connect app,
  reverse-engineered by Gadgetbridge, which is AGPL: read it, do not copy it).
  It gives exact percentages, including per-earbud and case, but only for Sony.
  Keep it as the fallback if hardware shows our Sonys send neither `+BIEV` nor
  `+IPHONEACCEV`.

## Integration seam (follows the volume path)

1. **New C module `firmware/src/hfp_batt.c`**, built only when
   `!PL_BOARD_HAS_CYW43` (CMake, next to the H4 transport block at
   `CMakeLists.txt:411`). It holds `hfp_ag_init` (SLC-only profile above), the
   SDP AG record, and an HFP packet handler. The Pimoroni build does not compile
   it at all, so the CYW43 path stays untouched.
2. **Connection policy:** after `A2DP_SUBEVENT_SIGNALING_CONNECTION_ESTABLISHED`,
   call `hfp_ag_establish_service_level_connection(addr)`, and also accept an
   inbound HF connection. Failure is silent.
3. **Event:** `pl_bt_push_battery_changed(uint8_t percent /*0..100, 0xFF=unknown*/, uint8_t source /*biev|apple*/)`.
   It has the same shape as `pl_bt_push_volume_changed` (`bt.c:507`). The new
   `PL_EVENT_TAG_BATTERY_CHANGED` is versioned like the other ring events.
   Push 0xFF on SLC release and on ACL disconnect.
4. **Core model:** `battery: Option<u8>` on the connected-device state. It is
   cleared on disconnect and on any 0xFF. It is not persisted, because battery
   level is live state.
5. **Telemetry/web:** append the field to the existing status telemetry the
   way volume is exposed, as a new trailing byte with 0xFF meaning absent, so
   older web builds ignore it. Details are in `6cd0.3`.
6. **Config:** `btstack_config.h` needs `MAX_NR_RFCOMM_MULTIPLEXERS 1`,
   `MAX_NR_RFCOMM_SERVICES 1`, `MAX_NR_RFCOMM_CHANNELS 1` and
   `MAX_NR_HFP_CONNECTIONS 1` (no `HAVE_MALLOC`). Raise
   `MAX_NR_L2CAP_CHANNELS` from 6 to 8, because A2DP sig+media, AVRCP and SDP
   already use most of 6. Guard these by board.

## Degrade-to-nothing

`battery == None` means the title-bar and web element are not drawn at all. No
placeholder or "?" is shown. You get None on the Pimoroni, when the headset
refuses the SLC, when the SLC comes up with no indicator, and after a
disconnect. The first `+BIEV` or `+IPHONEACCEV` makes it Some.

## Risks

- **A2DP regressions from an extra profile.** Some headsets re-route or pause
  A2DP when HFP comes up, or prefer to treat us as a phone (CoD). Gate this on
  hardware: LDAC 990 must still stream cleanly with the SLC up.
- **What our headphones actually send is unknown.** 94:DB:56:54:7C:F2 is a Sony
  OUI (WH-1000XM3 per blc7 notes), and there is also an XM4. iOS and Android
  show their battery, which implies `+IPHONEACCEV` and/or `+BIEV`, but that is
  unverified for our AG. If neither arrives, fall back to Sony vendor RFCOMM.
- **Headset-initiated SCO (call button, voice assistant):** the controller
  rejects it, so the expected result is an error event. Verify that A2DP
  survives it.

## Hardware test (custom board, one short round)

1. Pair or reconnect the XM3: the HCI dump shows RFCOMM SLC up, AT+BRSF/CIND/CMER, and then `AT+BIEV=2,<n>` or `AT+IPHONEACCEV`.
2. Check the battery value on the screen against the phone app, within ±10%.
3. LDAC 990 streams clean by ear for 1 minute with the SLC up.
4. Press the headset's call/assistant button: there is no crash, A2DP continues, and the log shows the SCO reject.
5. Power the headset off: the battery element disappears.
6. Repeat steps 1-2 with the XM4.
