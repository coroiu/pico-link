# Whole-package firmware update from the web companion

Bead `pico-link-zj1c`. Ada, 2026-12-07. Status: design, not built.
Items marked **[verify]** are desk-derived and must be proven on the bench in the
bead that first depends on them.

## 1. Decision

**The browser drives the RP2350 ROM's PICOBOOT interface over WebUSB.** The firmware
never receives its own image.

1. Web claims **iface 4** (the frozen picotool reset interface) on the running
   device (`2e8a:000c`) and sends `RESET_REQUEST_BOOTSEL` (bReq 0x01,
   wIndex 4, wValue 0x01 = disable MSC, keep PICOBOOT). The device resets, so the
   transfer errors. Treat error + disconnect as success.
2. Web opens the bootrom device (`2e8a:000f`) and claims its PICOBOOT vendor
   interface. Then: `EXCLUSIVE_ACCESS`, read the old image's binary-info (board
   name), erase and write **only the image's sectors** with sector 0 written last,
   read back to verify, `REBOOT2` to flash.
3. Web reconnects to `2e8a:000c` and confirms the new version via GET_INFO.

On the custom board the same PICOBOOT session also writes the **ESP32 image into a
staging region of RP flash** (sec 4). The new RP firmware then flashes the ESP32
over uart1 through the ESP32 ROM bootloader on its next boot. There is one
transport and one session, and it covers both "update" and "factory new".

**Fallback:** UF2 drag-and-drop onto the `RP2350` drive. It has the same effect on
flash (the bootrom erases only the sectors the UF2 touches) and it works in any
browser and OS. The web offers the UF2 as a download, with instructions, whenever
WebUSB or PICOBOOT is unavailable.

### Rejected

- **In-firmware staged receiver with A/B and rollback.** RP2350 A/B needs a
  bootrom partition table. That would move the image away from `0x10000000` on
  every deployed board (a layout migration done by the very update it enables),
  or it would need our own second-stage loader. The device is always USB-tethered
  to the host doing the update, and the ROM is an unbrickable receiver. Sec 5
  shows that sector-0-last plus a bootrom hash gives the protection that matters
  (a power cut never leaves a bootable half-image), at about a tenth of the cost.
  Reconsider only if an untethered (Bluetooth) update path is ever wanted.
- **New iface-6 "reboot to BOOTSEL" op.** iface 4 already does this on every
  firmware since 2026-08-29, and old boards have no iface 6. A second path is
  duplication. iface 4 stays the one reboot path and stays FROZEN at index 4.
- **UF2 drag-and-drop as primary.** Chrome blocks MSC in WebUSB, so this is
  manual file handling. On macOS the Finder "not ejected" dialog appears. It
  cannot write the ESP32 staging region as a separate step without a second file.
  It stays as the fallback only.
- **Web flashes the ESP32 directly (Web Serial + esptool-js through a bridge).**
  The custom board has no bridge in release firmware, and the RP must own
  EN/IO0 anyway. Rejected.

## 2. Bootstrap: which deployed firmware can be web-updated with no button press

Verified from git (VID/PID `2e8a:000c` unchanged since `92fe3f9`, 2026-08-28;
`ITF_NUM_RESET` = 4 throughout):

| Firmware on the board | Reset over iface 4 | Web-only update? |
|---|---|---|
| before `723a437` (2026-08-29) | descriptor present, but the handler compiled out and EP0 stalls (`usb_reset.h` doc) | **No.** Physical BOOTSEL once. No user data exists (persistence starts 2026-09-01). |
| `723a437` exactly | handler present, `pl_log` deadlocks in IRQ | No (treat as above) |
| **`0b913c3` (2026-08-29) and later** | works. Handler ignores bmRequestType and matches wIndex==4, bReq==1 | **Yes on macOS / Linux** (Linux needs the udev rule the web companion already needs) |
| before `edc0cdb` (2026-10-19), on **Windows** | no BOS / MS OS 2.0, so WinUSB never binds iface 4 | No on Windows: physical BOOTSEL once (or run the update from a Mac/Linux host) |
| `edc0cdb` and later | WinUSB on iface 4/6 | Yes everywhere |

So **Andreas's old Pimoroni board updates press-free from Chrome on the Mac** as
long as it runs anything from `0b913c3` (2026-08-29) on. In practice that is every
build that ever held user data.

Old firmware may lack iface 6, GET_INFO or a real version string (the default is
`"dev"`; only CI release tags set `PL_FW_VERSION_STRING`). The updater therefore
must not depend on iface 6. It claims only iface 4 and shows the board as
"Pico Link (legacy firmware, version unknown)" when GET_INFO is missing or reads
"dev".

**[verify] in slice 1:**
- Chrome on macOS can `claimInterface(4)` while audio, CDC and HID hold their
  interfaces. Expected yes: iface 4 is vendor class with no kernel driver, and the
  web already claims iface 6 the same way. pyusb `ctrl_transfer` on iface 4 is
  hardware-proven (errno 5 = success).
- The `2e8a:000f` PICOBOOT interface is claimable from Chrome. On Windows the
  RP2350 bootrom is believed to ship MS OS 2.0 descriptors; if it does not, Windows
  gets the UF2 fallback.
- Web pages cannot open a device without permission. The first BOOTSEL device
  needs one extra chooser click, and that click needs a user gesture, so the UI
  shows a "Continue" button after the reboot. Later runs use `getDevices()` plus
  the `connect` event and need no chooser.

## 3. Flash map and the write guard

| Range (XIP addr) | Owner | Written by the updater? |
|---|---|---|
| `0x10000000`-`0x10400000` | RP app image (today ~0.84 MB; cap 4 MB) | yes, only sectors the image covers |
| `0x10C00000`-`0x10C01000` | ESP32 staging header (custom board only) | yes |
| `0x10C01000`-`0x10C02000` | ESP32 apply-status (written by RP firmware) | **never** |
| `0x10C02000`-`0x10E00000` | ESP32 staged payload (<= 2 MB) | yes |
| `0x10FFD000`-`0x10FFF000` | **persist TLV store: link keys, devices, presets, settings** (`PL_FLASH_BANK_STORAGE_OFFSET` = 16 MB - 12 KB, unchanged since `0322a42`) | **never, hard refuse** |
| `0x10FFF000`-`0x11000000` | sector holding the UF2 absolute block (`0x10FFFF00`) | no. The web skips absolute-family UF2 blocks; they are a drag-and-drop artefact |

The web PICOBOOT client refuses any erase or write outside the "yes" rows. This
is an allow-list, not a deny-list, and it is unit-tested. The RP build also gets a
link-time assert that `__flash_binary_end` < `0x10400000`. `persist.c` already has
a runtime collision check against the store.

## 4. ESP32 controller update (custom board only)

- **Staging header** (web-written, one sector): `magic "PLE1"`, `hdr_ver`, then
  `n` segments of `{esp_flash_offset, len, sha256}` (normal update: app at
  `0x10000` only; factory: bootloader `0x1000`, partition table `0x8000`, app
  `0x10000`), `hci_baud`, `version[32]`, and a header CRC.
- **Reconcile at boot (RP firmware):**
  1. Valid header, and its sha256 differs from the apply-status record: flash.
  2. Otherwise, HCI fails to come up (blank ESP32 or baud mismatch): probe the ROM
     loader (IO0 low, pulse EN, SYNC) to tell "blank/bad app" from "baud
     mismatch". Flash if the staged image is valid.
  3. Otherwise boot normally.

  Flashing drives IO0 (GPIO21) low, pulses EN (GPIO20), and runs SYNC,
  SPI_ATTACH, FLASH_BEGIN, FLASH_DATA (or DEFL, [verify] in ROM) and FLASH_END at
  115200. It verifies each segment with ROM `SPI_FLASH_MD5` [verify on ESP32 ROM]
  against an md5 the RP computes from staging, writes apply-status
  (sha256 + result), releases IO0, resets the ESP32, and brings up HCI.
- **Size and time:** app expected < 1 MB [measure]. At 115200 that is about 1 min
  for 600 KB. Optional `CHANGE_BAUDRATE` to 460800 later, not in the first cut.
  Bluetooth is down for the duration. USB audio stays enumerated.
- **Resumability:** the staged image lives in RP flash, so a web disconnect after
  the PICOBOOT session does not matter. A power cut during the ESP32 write just
  re-runs step 1 on the next boot, because apply-status is not yet written.
- **Floor:** the ESP32 mask ROM loader is always reachable through IO0/EN, which
  the RP owns, so the ESP32 cannot be bricked while RP firmware runs. In the field
  only the app at `0x10000` is rewritten. The bootloader and partition table are
  written only when step 2 finds a blank ESP32.
- **Version reporting without an ESP32 app change:** the controller-only app owns
  the HCI UART inside a closed library, so a vendor HCI command is not available.
  The RP instead reports the staged version plus apply-status (sha256, ok/failed)
  in GET_INFO v4, and "unknown" on a board whose ESP32 was flashed out-of-band.
- **Baud coupling:** the RP build's `PL_ESP32_HCI_BAUD` must equal the ESP32
  image's baud. The manifest pins the pair (sec 6). Order is always RP first, then
  ESP32, so the RP that boots is the one that knows the target baud and carries
  the flasher.
- **Licence:** ESP-IDF is Apache-2.0. The controller blob
  (`components/bt/controller/lib_esp32`, closed `libbtdm_app.a`) is believed to be
  Apache-2.0 like its sibling wifi-lib. This is **unverified here**: read its
  LICENSE at v5.4.5 before the bundle ships it, and include NOTICE text either way.
  If it does not permit redistribution, the manifest's ESP32 entry becomes "user
  supplies the image" (built with the recipe + `2026-12-06-esp32-hci-3mbaud.patch`,
  then dropped into the web page). The staging format is identical, so nothing
  else changes.

## 5. Safety / failure matrix (power or cable loss)

| Stage | State left behind | Recovery | User data |
|---|---|---|---|
| Before reset (checks, backup) | old fw running | retry | intact |
| In BOOTSEL, before first erase | old image intact | power-cycle boots old fw | intact |
| Mid image write (sector 0 erased first, written last) | no IMAGE_DEF in first 4 KB, so the bootrom finds nothing bootable and re-enters BOOTSEL by itself [verify] | web reconnects to `000f` and resumes | intact |
| After sector 0, before verify | full image; bootrom checks the SHA-256 from `pico_hash_binary` [verify: checked without secure boot] | bad hash goes to BOOTSEL; good hash boots | intact |
| Mid ESP32 staging write | RP image already complete; header written last, so its CRC/sha fails | RP ignores staging and boots with the old ESP32 app (maybe baud mismatch, so no BT); web re-runs | intact |
| Mid ESP32 flash (RP-driven) | ESP32 app partial | next boot re-flashes from staging | intact |
| Mismatched pair (new RP, old ESP32 baud) | BT down | reconcile step 2 flashes from staging; with no staging, the web flags "controller update required" | intact |
| Wrong board image | refused before erase: board read from old image's binary-info, plus manifest | - | intact |

The worst case without a physical button is a board stuck in BOOTSEL, which the
web can always finish. Physical BOOTSEL is needed only if a *valid-hash but
broken* image boots and wedges: a firmware bug, not an update fault.

## 6. Data preservation

| Path | RP store (link keys, devices, presets, settings) | ESP32 |
|---|---|---|
| Web update (PICOBOOT), any board | **preserved**: never erased, allow-list guard | app rewritten; holds no user data (keys live on the RP) |
| UF2 drag-and-drop fallback | **preserved**: the bootrom erases only the UF2's sectors | not touched |
| `picotool load` (dev) | preserved | - |
| `flash_nuke.uf2` / `picotool erase` | **ERASED**: not offered by the web | - |
| Factory-new board | nothing to preserve; first boot logs "no PL:M:0 marker" and starts empty | flashed from scratch |
| Downgrade | preserved on the flash. Older fw ignores unknown tags; the marker is still v1 | - |
| Future `PL_PERSIST_SCHEMA_VERSION` bump, then downgrade | preserved: firmware with FWU-9 neither loads nor writes an unknown schema (empty device/preset list until upgraded). Releases before FWU-9 **drop** device and preset records; link-key tags survive | - |

**Remaining rule:** only schema 1 exists, so FWU-9 ships no migration. The first
schema bump must add one (a `_Static_assert` in `persist.c` enforces the stop).

**Web warnings:**
- The update never erases data, so the normal flow shows no destructive warning.
- With GET_INFO `info_ver >= 3` (backup ops present), the web takes an automatic
  backup and saves the file before rebooting (opt-out link, not opt-in).
- On legacy firmware: "This firmware cannot export a backup. The update keeps your
  pairings and presets; they are stored outside the area being written." Single
  confirm.
- On a manifest flagged `wipes_devices` with no backup possible: a typed-confirm
  dialog.
- Destructive operations (factory reset) are a separate, later feature and never
  part of update.

## 7. Bundle, versions, integrity

- **Manifest** (`firmware-manifest.json`, published by CI with each `v*` release
  and served by the web origin): `{bundle_ver, release, boards: {pimoroni_plus2w |
  pico_link_hw: {rp: {file, sha256, size, version, persist_schema, info_ver,
  hci_baud?}, esp32?: {segments[...], sha256, version, hci_baud, idf_ver,
  source: "bundled"|"user"}}}, backup_image_ver, wipes_devices}`.
- **Compatibility rules:** `rp.hci_baud == esp32.hci_baud`. Restore needs
  `backup_image_ver` <= the device's supported version (already enforced by
  RESTORE_PLAN `BLOB_VERSION`).
- **Board id:**
  - GET_INFO v4 appends `u8 board_id`, `u8 persist_schema`, `u8 esp_state`,
    `esp_version[16]`, `git_sha[8]`.
  - Legacy boards: the web reads `pico_board` from the existing image's
    binary-info over PICOBOOT `READ` before erasing. All pre-December boards are
    Pimoroni.
  - Blank board: the user picks the board in the UI.
- **Integrity (minimum honest story):**
  - HTTPS from the project origin plus sha256 per file in the manifest, checked by
    the web before writing and by read-back after.
  - `pico_hash_binary` so the bootrom refuses a corrupted image.
  - The RP verifies the ESP32 staging sha256 before flashing.
- **No signing yet.** RP2350 secure boot burns OTP irreversibly and would lock out
  dev builds. Detached manifest signing protects only against a compromised web
  origin, which already serves the updater code itself. Revisit if third-party
  hosting or untethered updates appear.

## 8. Web flow (outline for Uma)

1. Firmware panel shows current vs available version (or "legacy / unknown").
2. Click Update:
   - backup if possible;
   - read board;
   - "Your board will restart into update mode".
3. Board reboots. On first run the user picks "RP2350 Boot" in the chooser
   (Continue button).
4. Progress bars: write RP, write controller staging (custom), verify, restart.
5. Reconnect, then "Updating Bluetooth controller... (about 1 min, Bluetooth
   off)", polling GET_INFO `esp_state` (custom).
6. Done: new versions shown. On failure: "Resume" while the board sits in
   BOOTSEL. Fallback: "Download .uf2" with drag-and-drop steps.

Factory-new board: the user holds BOOTSEL (Pimoroni) or the encoder knob (custom)
while plugging in. The web finds `000f` directly, the user picks the board, and
step 4 writes the RP image plus (custom) the full ESP32 staging (bootloader +
partition table + app). The ESP32 is flashed at first boot by reconcile step 2.

## 9. Bead breakdown (cheapest useful slice first)

1. **FWU-1 Web-only RP update of an existing board (Pimoroni first).** Web: iface-4
   reboot, PICOBOOT TS client (port the command set from picotool, BSD-3), UF2
   parser that skips absolute blocks, allow-list guard, binary-info board read,
   sector-0-last write, read-back verify, REBOOT2, reconnect. The image comes from
   the CI release (no manifest yet: a hard-coded per-board URL plus sha256).
   Includes the sec 2 [verify] items on Chrome/macOS against Andreas's old board.
   **No firmware change.** Acceptance: old Pimoroni board updated from the browser
   with zero button presses, and pairings/presets survive, proven by reconnect
   without re-pairing.
2. **FWU-2 Firmware: integrity + identity** (deps 1): `pico_hash_binary`,
   link-time image-cap assert, GET_INFO v4 fields, and release CI always setting
   `PL_FW_VERSION_STRING`. Bench-verify the bootrom hash check and the
   blank-sector-0 to BOOTSEL fallback.
3. **FWU-3 Manifest + CI publishing** (deps 2): per-board manifest, sha256, compat
   fields. Web switches from hard-coded to manifest and shows current vs available.
4. **FWU-4 Backup-before-update + warnings** (deps 1; parallel with 2/3): auto
   backup on `info_ver >= 3`, legacy copy, `wipes_devices` gate. Uma refines copy.
5. **FWU-5 ESP32 controller licence check** (desk, no deps): read
   `lib_esp32` LICENSE at v5.4.5 and decide bundled vs user-supplied.
6. **FWU-6 RP-side ESP32 ROM-loader client + boot reconcile** (deps 2): uart1
   SYNC/ATTACH/BEGIN/DATA/END/MD5, EN/IO0 control, staging header + apply-status,
   GET_INFO `esp_state`. Bench: flash the 3 Mbaud controller from a staged image.
7. **FWU-7 Web stages the ESP32 image in the same PICOBOOT session** (deps 3, 5,
   6) plus manifest ESP32 entries and progress polling.
8. **FWU-8 Factory-new flow** (deps 7): blank RP and blank ESP32 detection (full
   segment set), board picker. Acceptance on a fresh custom board.
9. **FWU-9 (debt, before any persist schema bump)**: a migration path in
   `persist.c` instead of drop-on-mismatch.
