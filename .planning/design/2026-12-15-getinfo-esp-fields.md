# GET_INFO v8: ESP32 controller version, one linear layout

Ada, bead pico-link-l9py.3 (folds the remaining scope of pico-link-zj1c.23). Status: Proposed.

## 1. Context

- Shipped: `v0.18.0` speaks **info_ver 5** (57 B). v6 (62 B, USB class state, 53wk.3) and v7
  (65 B, BLE append, l838.3) exist **only on main**, unreleased.
- v7 is the problem: its 3 bytes are `#if PL_BLE_CONTROL`. A BLE-OFF build replies v6/62 B, a
  BLE-ON build v7/65 B. Appending ESP fields after that gives them **two offsets** depending on
  a build flag. The flags overlap in practice: BLE is CYW43-only today and the ESP is
  custom-board-only, but l838.6 (BLE on the ESP board) would break that.
- Source of the data: `pl_esp_version_get(char out[32])` in `firmware/src/bt_transport_esp32.h`
  (l9py.2): `UNKNOWN` (capture running) / `OK` / `NO_BANNER`. The string is printable ASCII, at
  most 31 chars, NUL-terminated. It is compiled only into custom-board builds
  (`bt_transport_esp32.c`, CMakeLists.txt:515).
- Readers of GET_INFO: the web (`web/src/proto/info.ts`, reads wLength 128, decodes by
  `info_ver` + length), python tools (`pl_telemetry.py` 41 B, `backup_tool.py` >= 51,
  `pl_eq_ops.py` 57, `esp_updater_probe.py` byte 53). All of them are prefix readers. The helper
  (`helper/`) does not read GET_INFO. Core (Rust) has no owner of the struct.

## 2. Decision

**info_ver 8: one linear layout, and every build emits every field.** Fields that do not apply
are zero. `#if` is allowed around *values*, never around *fields*. `PL_CFG_INFO_VERSION` becomes
one constant, `8`, with no `#if`.

Why not the alternatives:

- **Append after the conditional v7**: puts the ESP bytes at 62 or 65 depending on a build flag.
  That is a collision, not a design. Rejected.
- **Feature bit + optional trailing block**: offsets depend on bits, which is the same failure
  in another form, and every reader has to compute offsets. Rejected.
- **TLV tail**: would solve conditional fields in general, but every reader and every fixture
  is a fixed-offset prefix decoder (8 versions of it), the reply is at most ~100 B, and the only
  real defect is the `#if`. The rule fixes that for 34 bytes. Rejected as over-engineering. Revisit
  only if GET_INFO approaches the 255 B mark or grows truly per-board data.
- **Append in place into v7** (the bead's "append in place" option): it would work (unreleased),
  but `info_ver 7` would then mean 65 B on some dev builds and 99 B on others, and `info-v7.bin`
  would turn wrong. A new number costs nothing. Rejected in favour of 8.

OFF builds go 6 -> 8 and BLE builds 7 -> 8. That is fine: every reader gates on `>=`.

**Drop `esp_caps`.** zj1c.23 never defined its bits. "This board has an ESP32 the firmware can
update" is already `features` bit 1 (`PL_CFG_FEATURE_ESP_UPDATER`). Reserved bytes with no
meaning are debt. A future capability gets a feature bit or its own append.

**Drop `no-HCI` from esp_state.** Controller liveness is already a telemetry fault
(`home-controller-down` fixture, the "Bluetooth chip not responding" screen). esp_state reports
the version's *provenance* only. Do not merge the two concepts.

## 3. Byte layout (info_ver 8, 99 bytes, packed, little-endian)

Bytes 0..61 are unchanged from v6.

| Off | Size | Field | Value |
|---|---|---|---|
| 62 | u8 | `transport` | 0 USB, 1 BLE. Always present now; a non-BLE build always writes 0 (truthful) |
| 63 | u8 | `ble_proto` | `PL_BLE_PROTO` when `PL_BLE_CONTROL`, else **0** (= not built, as the v7 comment already defines it) |
| 64 | u8 | `phone_max` | `PL_BLE_PHONE_MAX` when BLE, else 0 |
| 65 | u8 | `esp_state` | see below |
| 66 | u8 | `esp_version_len` | 0..31; 0 unless `esp_state == 2` |
| 67..98 | u8[32] | `esp_version` | ASCII, zero-padded past `esp_version_len` (same pattern as `version_len`/`version` at 8/9) |

`esp_state` wire values. These are wire values, not the C enum, so zero means "not applicable":

| Value | Meaning | Source |
|---|---|---|
| 0 | No ESP32 on this board (CYW43 boards, Pico 2 W) | `PL_BOARD_HAS_CYW43` |
| 1 | Reading (the boot-log capture is still running, about 1.5 s after boot) | `PL_ESP_VER_UNKNOWN` |
| 2 | Version valid | `PL_ESP_VER_OK` |
| 3 | Not reported (the capture window ended without an "App version:" line) | `PL_ESP_VER_NO_BANNER` |
| 4, 5 | **Reserved** for zj1c.23's remainder (update in progress / last update failed, from the record sector). Must not be emitted until that bead defines its source | — |
| other | Readers treat as 3 | — |

Size checks in `usb_config_itf.h`: one unconditional `_Static_assert(sizeof == 99)`, plus
`offsetof` asserts for `transport` (62), `esp_state` (65) and `esp_version` (67), so a field
that moves is caught at compile time in every board/flag combination.

## 4. Firmware changes (all in firmware/src)

1. `usb_config_itf.h`: remove `#if PL_BLE_CONTROL` around the struct fields and the version
   constant. Append the three ESP fields and set `PL_CFG_INFO_VERSION 8`. Update the
   size-history comment: v6 and v7 never shipped, and the fields are unconditional from v8.
2. `board.h`: add `PL_BOARD_HAS_ESP32 (!PL_BOARD_HAS_CYW43)` and use it both for the
   `ESP_UPDATER` feature bit in `cfg_router.c` and for the esp fields, so there is one predicate.
3. `cfg_router_logic.h` (host-testable, no SDK): a pure function
   `pl_cfg_info_esp_fields(bool has_esp, int ver_state, const char ver[32], uint8_t *state, uint8_t *len, uint8_t out[32])`
   that maps to the wire values, takes the length from `strnlen(ver, 31)`, and zero-pads.
4. `cfg_router.c` GET_INFO: always fill `transport`. Fill `ble_proto`/`phone_max` under
   `#if PL_BLE_CONTROL` (zero otherwise, from the memset). Under `#if PL_BOARD_HAS_ESP32`, call
   `pl_esp_version_get` and then the logic function. Otherwise call the logic function with
   `has_esp = false`. Not filtered per transport: read-only, safe over BLE.
5. `usb_class_logic.h` `pl_uc_info_reply_carries_result`: compare against
   `offsetof(pl_cfg_info_wire_t, usb_class_last_result) + 1`, not `sizeof(info)`. Today every
   append silently raises the threshold, so an older reader asking 62 B would stop consuming the
   one-shot. Small, contained, fix it while there.

## 5. Compatibility rules

- **Prefix rule (kept):** bytes 0..61 are byte-identical across v6, v7 and v8. A reply is always
  `min(wLength, 99)`.
- **Live web (deploys from main):** the current decoder reads 128 B and decodes by length. A
  99 B v8 reply decodes every existing field identically, and the new bytes are ignored. Web and
  firmware can merge **in either order**.
- **Old firmware with the new web:** `infoVer < 8` or `length < 99` means `esp` is `undefined`.
  The web then behaves as today (identify through the updater).
- **Python tools:** prefix readers, so no change is needed. One stale assertion is out of scope:
  `test_pl_radio.py` pins `info_ver == 5` against `info-v5.bin`, which is still correct for that
  fixture.
- **BLE:** 99 B instead of 65 B is about 2 more ATT fragments at MTU 23. It fits `s_reply` (1536).
  Over EP0 it is still 2 packets.

## 6. Web (decode + display)

`info.ts`: `INFO_WIRE_LEN_V8 = 99`. Decode `ble?: {transport, bleProto, phoneMax}` and
`esp?: {state, version}` only when `infoVer >= 8 && length >= 99`. `encodeDeviceInfoForTest`
learns the v8 length. `FakeTransport` gets an `espVersion`/`espState` option and an
`envScenarios` entry.

Display rules (ControllerCard, l9py.4). All copy goes through the copy gate (ux-copy, then
copy-editor):

- `esp` undefined (old firmware): no change from today.
- `state 0`, or `features` without `ESP_UPDATER`: **hide** the row and the card. Pimoroni and
  Pico 2 W show nothing ESP-related.
- `state 1`: show a pending line, re-read GET_INFO **once** after about 2 s, and if it is still
  1, show the state-3 line.
- `state 2`: show `esp_version` verbatim (e.g. `pl-ctrl 1.1.0 b3000000 sco1`).
- `state 3` or unknown: one plain line saying the chip did not report its version. The card and
  the update path stay available.
- **Dependency for wizard S5 "skip the updater restart when current":** `approved.sha256` holds
  hashes, not version strings. l9py.4 needs the release manifest to carry the approved image's
  version string so it can compare against `esp_version`. Without that, S5 cannot decide and must
  keep restarting.

## 7. Fixtures and goldens (fixtures/telemetry, hand-written as before)

- **Add** `info-v8.bin` + `.json`: a custom-board build, 99 B. Features `VOICE|ESP_UPDATER`
  (0x03), the op_mask of that build, transport 0, ble_proto 0, phone_max 0, esp_state 2,
  esp_version `pl-ctrl 1.1.0 b3000000 sco1` (len 27).
- **Add** `info-v8-ble.bin` + `.json`: a Pimoroni BLE build, 99 B. Features 0x10, transport 0,
  ble_proto 1, phone_max 4, esp_state 0, esp_version_len 0, all esp_version bytes 0.
- **Keep** `info-v6.*` and `info-v7.*` unchanged. Mark them dev-only in their `_comment`
  (never shipped) and keep their decode tests as prefix-compat tests.

## 8. Tests

Firmware (host, `firmware/tests/test_cfg_router_logic.c`):
- the ESP mapping for no-ESP gives 0/0/all zeros; UNKNOWN gives 1 with len 0; OK gives 2 with
  the right len and zero padding; NO_BANNER gives 3 with len 0
- a 31-char version is copied whole; bytes after the NUL in the source buffer are not copied
- `carries_result`: true at 61 and 99, false at 60.

Firmware (build):
- cross-compile Pimoroni (BLE OFF), Pimoroni with `-DPL_BLE_CONTROL=ON`, `pico_link_hw` and
  `pico2_w`. The static and offsetof asserts must hold in all four.

Web (`info.test.ts`, `info.fixture.test.ts`):
- both v8 fixtures decode against their json
- v5, v6 and v7 fixtures still decode with `esp` undefined
- a 98 B truncation of v8 gives `esp` undefined
- an unknown state (e.g. 9) is surfaced as "not reported"
- the encode/decode round trip
- ControllerCard: hidden for state 0 and for non-custom boards, version shown for 2, one re-read
  for 1.

Hardware (one check, seconds): on the custom board, GET_INFO from `esp_updater_probe.py` (extend
it to print bytes 65..98) shows state 2 and the banner string. On the Pimoroni it shows state 0.

## 9. Implementation beads

1. **l9py.3 (firmware, Ruby):** sections 4, 7 and the firmware tests in 8. This doc is its spec.
   Fixtures ride with it because C owns the struct.
2. **l9py.4 (web, Ruby; already exists, depends on .3 only for the hardware check):** step 1 is
   the `info.ts` decode, the fake and the fixture tests. Step 2 is the ControllerCard display
   rules (copy gate). Step 3 is wizard S5 skip-restart, **blocked** on a new small bead: "release
   manifest carries the approved ESP version string".
3. **New bead (release/tools):** an approved ESP version string in the release manifest, next to
   `approved.sha256` (section 6).
4. **zj1c.23 (rescope):** only `esp_state` 4/5 from the record sector, plus e4dy. It uses the
   reserved values and adds no new GET_INFO bytes.
