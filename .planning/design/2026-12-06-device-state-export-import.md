# Device state export / import (backup and restore via the web companion)

Ada, 2026-12-06, bead pico-link-vu67.1 (epic pico-link-vu67). Main use case:
move a Pimoroni Pico Plus 2 W setup to the custom board (pico-link-hw).
Builds on the iface-6 protocol (`2026-09-27-iface6-eq-management-protocol.md`)
and keeps every invariant in its sec 1: CLASS requests on iface 6, the SETUP
handler never calls Rust, core owns every wire format, C copies opaque bytes,
JS decodes only against core-emitted fixtures.

**Ruling (Andreas, 2026-12-06): no Bluetooth address adoption.** He does not
want two devices sharing one BD_ADDR. Bonds (link keys) are therefore never
exported. The backup carries everything else, and remembered devices travel
WITHOUT keys so their names and per-device settings re-attach when the same
headphones are re-paired on the destination.

## 1. Inventory: what is persisted today, and what travels

All storage is one `btstack_tlv_flash_bank` (8 KB, two 4 KB banks at
`0x00FFD000`, `firmware/CMakeLists.txt:594`). Same offset on both boards
(both 16 MB flash). Tag = `'P','L',kind,index`; BTstack's own tags are
`BTL`/`BTD`/`BTC` in the same bank.

| Record | Tag | Content (persist.c) | Core holds it? | Exported |
|---|---|---|---|---|
| Schema marker | PL:M:0 | schema_version 1 | - | no (board-local) |
| Device x8 | PL:D:0..7 | addr, name[32], name_len, codec_id, ldac_quality, volume, flags, mru_seq, preset_id, crc (persist.c:95-106) | `PairedDevice` {addr, name, mru_seq, ldac_quality, preset_id} (model.rs:580) | yes, the core fields |
| Preset x8 | PL:P:0..7 | id, blob_len, blob[80] = `Preset::to_wire` v2 | `PresetStore` | yes |
| Display | PL:S:0 | screensaver mode, timeout_s | `DisplaySettingsState` | yes |
| Cushion | PL:S:1 | policy u8 | `CushionPolicyState` | yes |
| ABR floor | PL:S:2 | floor u8 | `AbrFloorState` | yes |
| Preset next-id | PL:S:3 | high-water u16 | allocator | no (board-local allocator; ids never travel, sec 4.3) |
| Now-playing | PL:S:4 | packed u8 (np_settings.rs:166) | `NowPlayingSettings` | yes |
| Link keys | BTL* | BTstack link-key DB | no | **no** (sec 3) |

Not exported, deliberately: `codec_id`, `volume`, `flags` (no producer
writes them; `FIELD_CODEC_ID` has no Command, events.rs has no codec pin),
panic records, fault state, now-playing data (ephemeral).

Consequence: **everything exportable is already in core.** The export image is
encoded entirely by core from its own model; C contributes only two
informational facts it alone knows (board id, local BD_ADDR), pushed once at
boot (sec 4.1).

## 2. Board differences

Values are semantic (a quality pick, a floor, a view style), never
panel-geometry or radio-specific. **Rule: import stores the backup's value
verbatim; the destination clamps at use, never at import.** Examples: an
LDAC 990 pick on a board whose build caps LDAC lower stays `1` on flash and
the runtime cap applies (so migrating back keeps the intent); Split vs Cover
on the 320x240 face is a layout choice the two-face renderer already
resolves. No per-board settings exist today. If one ever appears, it gets
its own settings key (sec 4.2) carrying a board scope, rather than special
cases in the importer.

## 3. Bonds: why they cannot travel

A BR/EDR link key is bound to the address pair. SSP derives it with f2
over both BD_ADDRs; authentication (E1) takes the claimant's BD_ADDR as an
input; and the headphones store the key indexed by OUR address. The
Pimoroni board's address is the CYW43 Wi-Fi MAC + 1 (pico-sdk
`btstack_hci_transport_cyw43.c:80-86`, written with vendor opcode 0xFC01
every boot); the custom board's is the ESP32 eFuse BT MAC
(`48:af:f3:6b:da:0a`). Imported keys would be looked up by the headphones
under an address they have never seen, so authentication fails and BTstack
drops the key. Exporting keys therefore buys nothing and adds a secret to
the file; they stay out. (For the record, adoption WAS possible on both
controllers: CYW43 via 0xFC01 through `hci_set_bd_addr`, ESP32 only by
calling `esp_iface_mac_addr_set(ESP_MAC_BT)` in our controller app before
`esp_bt_controller_init`; libbtdm_app in ESP-IDF v5.4 has no BR/EDR
write-BD_ADDR vendor command. Dropped by the ruling above.)

**Non-goal / future option, re-keying without address cloning:** not
possible, by protocol rather than by implementation. The only way the
headphones gain a key for a new address is a pairing they accept, and an
unbonded headset only accepts while in pairing mode, which is a user action
on the headphones. Nothing a backup carries can substitute for it. The best
achievable is what this design does: make re-pairing a one-step action that
restores everything else.

Security consequence: with no keys, the file holds device names, headphone
addresses and EQ settings. Low sensitivity (addresses are identifiers, so the
web says "contains your headphones' names and addresses"); no encryption, no
passphrase.

## 4. Format

### 4.1 Image (core-owned binary, backup_proto 1)

Binary, LE, encoded by core, fixture-tested, same as every other iface-6
payload. Not CBOR (a second codec in no_std core and in JS for no gain);
not JSON from core (serde in the firmware). Human readability lives in the
envelope (4.4).

Header 24 B: `magic "PLBK"`, u8 backup_proto=1, u8 flags (0), u16 total_len,
u32 crc32 (IEEE, over the whole image with this field zeroed), u8
source_board (0 unknown, 1 pimoroni_pico_plus2_w, 2 pico_link_hw), u8
section_count, bd_addr[6] source_local_addr (informational: "bonds were with
this address"), u16 reserved, u16 fw_build (0 if unknown).

Sections, each `u8 type, u8 reserved, u16 len, payload`. An unknown type is
skipped by length and counted (forward compatibility). A section never
changes meaning within backup_proto 1; records grow by appending (rec_len).

- **1 SETTINGS**: list of `u8 key, u8 len, value`; unknown keys skipped.
  Keys: 1 display {u8 mode, u16 timeout_s}, 2 cushion u8, 3 abr_floor u8,
  4 np_settings u8 (`NowPlayingSettings::to_wire`). Each value is decoded with
  the type's own strict decoder; an invalid value is a validation error, not
  a silent default (the `from_wire` fallbacks are for flash, not input; same
  lesson as iface-6 sec 4).
- **2 EFFECTS**: u8 count, u8 rec_len (82), records {u16 source_id, blob[80]}.
  source_id is only a reference target for DEVICES in this image.
- **3 DEVICES**: u8 count, u8 rec_len (47), records {addr[6], u8 name_len,
  name[32], u32 mru_seq, u8 ldac_quality, u16 preset_source_id (0 = Off),
  u8 flags (bit0 bonded_on_source)}.

Max size: 24 + 4+14 + 4+2+8x82 + 4+2+8x47 = 1086 B (the device record's listed fields sum to 47: 6+1+32+4+1+2+1).

### 4.2 Versioning rules

- backup_proto bumps only on an incompatible header change. Section, key and
  record growth is append-only.
- Newer image into older firmware: unknown sections/keys/record tails are
  skipped; the plan (5.2) reports `skipped_unknown > 0` and the page says
  "this backup is from newer firmware; N items were not restored".
- Older image into newer firmware: missing keys leave destination values
  untouched.
- Effect blobs carry their own version (`Preset::to_wire` v2) and go through
  the strict `validate` used by SAVE (dsp/validate.rs); an unknown blob
  version rejects the whole import before anything is written.

### 4.3 Identity rules (the merge keys)

- Devices: headphone BD_ADDR. The only stable identity there is.
- Effects: exact name (byte-exact, same as NAME_TAKEN). Ids are board-local
  allocator output (ryw.14) and never travel; core allocates fresh ids on the
  destination and rewrites device references through a source_id -> new_id
  map.
- Settings: the key.

### 4.4 File envelope (web-owned JSON)

```
{ "format": "pico-link-backup", "version": 1,
  "created": "<ISO8601>", "firmware": "<GET_INFO version string>",
  "contents": { "board": "...", "devices": [{"name","addr","effect"}],
                "effects": ["..."], "settings": {...} },
  "image": "<base64>", "sha256": "<hex of image bytes>" }
```

`contents` is informational, decoded by JS from the image against fixtures,
and **never trusted on import**: only `image` is uploaded. sha256 (WebCrypto)
catches a hand-edited or truncated file before upload; core's crc32 catches
transport corruption. Filename `pico-link-backup-<board>-<YYYYMMDD>.json`.

## 5. Transport and ops

All on iface 6. Appended HOST_OP codes (op_proto stays 1, each gated by an
op_mask bit, GET_INFO info_ver bumps by one with `u16 backup_max_len`
appended) plus one IN request. The 1 KB HOST_OP mailbox
(`PL_CONFIG_MAILBOX_LEN`) is smaller than an image, so upload is chunked;
download pages by offset.

| op / bReq | Name | Body | Result |
|---|---|---|---|
| op 14 | BACKUP_PREPARE | - | payload: u16 len, u32 crc32, u16 backup_seq |
| bReq 0x09 IN | GET_BACKUP | wValue = byte offset | min(wLength, len - offset) bytes of the published image |
| op 15 | RESTORE_BEGIN | u16 total_len, u32 crc32 | - |
| op 16 | RESTORE_CHUNK | u16 offset, bytes (<= 1000) | - |
| op 17 | RESTORE_PLAN | - | payload: plan (5.2), u16 plan_token |
| op 18 | RESTORE_APPLY | u16 plan_token | - |
| op 19 | RESTORE_ABORT | - | - |
| op 20 | RESTORE_STATUS | - | payload: u8 state, u8 done, u8 total, u8 failed, u8 failed_kind, u8 failed_index |

### 5.1 Export

BACKUP_PREPARE makes core encode the image from its model into a heap buffer
and return len + crc. The next `pl_config_itf_poll` copies it into a C
publish buffer (static, 1536 B; place it in PSRAM if SRAM is tight, both
boards have it), and GET_BACKUP serves it by offset from the SETUP handler
exactly like GET_LIBRARY (no deferred data stage). The page reads in 512 B
pages until len, checks crc32, wraps the envelope, downloads. Read-only:
no flash, no command, safe while streaming. Refused with NOT_READY until
`StoreLoaded` and `presets_ready` have folded (an export from a half-loaded
model would silently omit devices).

### 5.2 Import

1. RESTORE_BEGIN allocates a core heap buffer of total_len (cap 4096,
   INVALID_REQUEST above), RESTORE_CHUNKs fill it (out-of-range or
   overlapping-past-end chunks reject). The staging buffer is dropped on
   RESTORE_ABORT, on the host lease expiry (iface-6 sec 7 / 13.6, 2 s), and on
   configd reset.
2. RESTORE_PLAN: crc32, header, then a full strict decode of every section.
   **Nothing is written in this step.** Errors: BLOB_VERSION, the
   validate() range errors (reported with section + index), INVALID_REQUEST
   for a malformed section. On success core computes the plan against its
   live model and returns:
   `u8 settings_changed, u8 effects_create, u8 effects_overwrite,
   u8 devices_new, u8 devices_update, u8 devices_need_pairing,
   u8 skipped_unknown, u8 store_full (bit0 effects, bit1 devices),
   u8 device_count, u8 device_decision[device_count]`
   (decision per image device, in image order: 1 new, keyless; 2 update,
   already bonded here; 3 update, keyless). The page already holds the
   decoded names, so the payload stays under 32 B. plan_token = a hash of the
   staged image + library_rev; APPLY with a stale token (anything changed
   since PLAN) rejects with CONFLICT.
3. Capacity is checked in PLAN, not discovered mid-apply: if (destination
   effects not in the backup + backup effects) > 8, or the device union > 8,
   PLAN returns STORE_FULL with the counts and nothing can be applied. The
   page says "delete N effects / forget N devices on this board, then try
   again". No partial imports, no eviction.
4. RESTORE_APPLY queues ordinary commands (5.3). RESTORE_STATUS reports
   progress by counting echoes.

### 5.3 Apply semantics: non-destructive merge, backup wins on conflict

Restore never deletes anything on the destination.

- **Settings:** each present key overwrites via the existing commands
  (SetDisplaySettings, SetCushionPolicy, SetAbrFloor, the NP settings
  command), so the live UI updates through the normal latches.
- **Effects:** same name exists -> SavePreset over that id (id kept, so
  destination-only devices that already reference it keep their EQ);
  otherwise `PresetStore::create` + SavePreset. The backup blob is restored
  verbatim, INCLUDING its `eq_locked` bit: this is a restore, not an edit,
  so the SAVE lock rule (iface-6 sec 4) does not apply.
- **Devices:** addr already remembered -> update name, ldac_quality and
  preset_id (remapped; a source_id not in the image maps to Off); mru_seq
  and the bond untouched. New addr -> **new Command::ImportDevice**{addr,
  name, ldac_quality, preset_id}: C creates a PL:D slot with no link key.
  Image devices are sent oldest-mru first; C assigns mru_seq from its own
  counter (core never writes a C sequence number).
- Destination-only devices and effects: untouched.

ImportDevice is the one deliberate exception to persist.h:464-470 ("no
legitimate path creates a slot without pairing"). The exception is named in
that doc comment when it lands. It goes through the same RMW core and the
same "just write, user-initiated, not stream-gated" path as the other
settings writes (Andreas: never defer a user-initiated write; audio may skip
during the restore and that is accepted). Worst case about 24 record writes
plus one bank migration; the page warns "audio may drop out briefly".

**Atomicity, stated honestly:** the TLV store has no transactions, so apply
is not atomic and has no rollback. What makes that acceptable: (a) every
validation runs in PLAN before the first write, so the only remaining
failure modes are power loss, unplug, or a refused echo; (b) merge-by-key
is idempotent, so the recovery for an interrupted restore is to run the
same file again, and the page says exactly that; (c) the page offers
"download a backup of this board first" (default on) before APPLY, which is
the manual rollback. A "restore in progress" flash marker was considered and
rejected for now: idempotent re-run already covers it.

Concurrency, same rule as iface-6 sec 7 / 13.7 (the person holding the device
wins): PLAN and APPLY return EDITOR_OPEN if the device effects editor is open,
DEVICE_BUSY if the pairing wizard is open or a connect attempt is in flight.
While applying, other mutating host ops return DEVICE_BUSY. The device panel
is never navigated by a restore.

Completion: core expects one PresetLoaded per effect write and one
PairedDeviceUpserted per device write. A refused echo (a PresetDeleted for a
create, or no upsert within 5 s) is counted as failed and named in
RESTORE_STATUS by kind and image index. Settings commands count as done when
queued (they have no echo today, the same as the device UI).

## 6. Keyless remembered devices (the re-pair path)

A keyless PL:D record already exists as an edge case today (a lost link key),
and the inbound filter already treats it as unknown (bt.c:928-948: requires
record AND key). This design makes it a first-class state instead of a row
that says Paired and cannot connect.

- **Bonded is derived, never stored.** C computes
  `gap_get_link_key_for_bd_addr(addr)` whenever it pushes
  PairedDeviceUpserted (boot replay and every write echo) and appends
  `bonded: u8` to the payload (ABI append). No flags-byte state to drift from
  the key DB. Known staleness: if BTstack drops a key after an auth failure,
  the flag updates on the next echo for that device. Acceptable; noted as a
  risk.
- **core:** `PairedDevice.bonded`. Auto-reconnect target becomes
  `paired.iter().filter(bonded).max_by_key(mru_seq)` (an imported device must
  never be paged at boot: the headphones do not know us). Devices list and
  device page show keyless rows as "Needs pairing"; the device page's action
  is "Pair (put headphones in pairing mode)". Uma owns the copy and placement.
- **Re-pair is the existing Connect.** Connect to a keyless address is an
  outbound connect with no key, so BTstack runs SSP exactly as it does for a
  fresh device from the wizard. On success, `pl_persist_save_device_now` finds
  the slot by addr (`pl_persist_find_slot_for_addr`, persist.c:984) and its RMW
  keeps name, quality and preset_id. So the EQ assignment and settings
  re-attach with no new merge code. The upsert echo now reports bonded=1.
  **Hardware assumption to prove** (step R5): an outbound Connect to a
  remembered keyless address pairs on the custom board with headphones in
  pairing mode.
- Pairing from the wizard (scan list) to an address that matches a keyless
  record takes the same path; the scan list marks it with a "settings saved"
  hint via the existing `already_paired` flag (GET_RADIO).
- GET_LIBRARY device record: flags bit1 = bonded (append-only flag bit,
  lib_proto stays 1), so the web Devices view shows the same state.

## 7. Web UX (Uma to refine)

One "Backup" area in the companion (settings or a footer action), shown only
when op_mask has bits 14-20.

- **Back up:** button -> short progress -> download. Summary line: "6 effects,
  4 devices, settings. Pairings are not included: you will re-pair your
  headphones on the new board."
- **Restore:** choose file -> envelope + sha256 check in JS -> upload ->
  PLAN -> confirmation sheet: what changes (counts), the device list with
  "needs pairing" against each keyless one, newer-firmware warning if
  skipped_unknown, "audio may drop out briefly", the "back up this board
  first" checkbox (default on). Confirm -> APPLY -> progress (done/total) ->
  result: "Restored. 3 headphones need pairing: <names>. On the device:
  Devices > <name> > Pair, with the headphones in pairing mode."
- Errors, each with one plain sentence: firmware too old (no op_mask bits) ->
  "update firmware on this board"; not a backup / corrupt (sha or crc) ;
  invalid content (with section + item); store full (with counts and what to
  remove); busy on the device; disconnected or interrupted -> "run the
  restore again with the same file, it is safe to repeat".

ADR 2026-09-26 ("a device feature only the web exposes is a bug") is not
violated: backup/restore needs host file storage, which the device does not
have, the same reason AutoEQ search is web-only. Everything restore produces
(keyless devices, re-pair) is reachable and actionable from the buttons.

## 8. Testing

- **core unit (headless, host cargo test):** export encode is deterministic;
  fixtures `fixtures/backup/*.bin` (empty, full 8+8, keyless devices, unknown
  section, unknown settings key, newer record tail); round trip
  App A -> image -> App B plan + apply -> commands, then fold the echoes a
  fake C would produce (test_support) and assert B's model equals A's on every
  exported field, effect references remapped correctly, destination-only
  items untouched, idempotent second apply produces no change in the model;
  STORE_FULL, CONFLICT on stale token, EDITOR_OPEN, every strict-validation
  rejection writes nothing; auto-reconnect skips keyless devices.
- **ui-ffi:** event ABI test for the appended `bonded` field; the
  out-of-range-tag test derives from the highest legal tag (3b6fd45).
- **web (vitest):** proto/backup.ts against the fixtures, envelope + sha256,
  chunked upload/download, plan rendering, every error state, against
  FakeTransport with a backup model.
- **emulator round trip:** the emulator's simulated platform must answer
  ImportDevice and echo bonded=0, so the Devices list and device page can be
  screenshotted headless with keyless rows (zoomed inspection, per the
  rendering discipline).
- **hardware (Tess):** export from the Pimoroni board, import to the custom
  board, reboot the custom board and prove the reboot happened (memory:
  prove the reboot before trusting persistence), check effects, settings,
  device names and assignments; re-pair one headphone with it in pairing
  mode and confirm its EQ re-attached and it auto-reconnects after a second
  reboot; run the same restore twice (idempotence); restore while streaming
  (audio may skip, must recover without unplug).

## 9. Rejected

- Exporting link keys (with or without encryption): useless without address
  adoption, which is ruled out; would add a secret to the file.
- BD_ADDR adoption on the destination: Andreas's ruling (two devices, one
  address).
- Replaying the web's existing ops (SAVE_EFFECT, ASSIGN...) from JS as the
  restore: puts merge logic and id remapping in JS, cannot create keyless
  devices, no up-front plan.
- Replace-mode restore (wipe destination first): destroys bonds on the
  destination for no benefit in the migration case. Merge covers it; a user
  who wants a clean slate forgets devices first.
- A raw TLV-bank dump: carries BTstack's keys and board-local ids and
  allocator state, and couples the file to persist.c's record layout.
- Bigger mailbox instead of chunking: 1086 B today fits a 2 KB mailbox, but
  the image grows with slot counts; offset chunking is a few lines and
  removes the ceiling.

## 10. Bead split (ordered, one Ruby-sized bead each)

1. **core: export image.** backup encoder (header, SETTINGS, EFFECTS,
   DEVICES), crc32, `PlatformInfo` event {board, local_addr} folded into the
   model, fixtures. No hardware. -> Ruby.
2. **core: import plan + apply.** strict decode, plan computation, plan_token,
   merge/apply emitting commands incl. new `Command::ImportDevice`, echo-count
   progress, idempotence tests (dep 1). No hardware. -> Ruby.
3. **core + ui-ffi: keyless devices.** `bonded` appended to
   PairedDeviceUpserted, `PairedDevice.bonded`, auto-reconnect filter,
   GET_LIBRARY flags bit1, Devices/device-page rendering per Uma, emulator
   echo, headless screenshots. Independent of 1-2 (can run in parallel).
   Needs Uma's copy first (small). -> Uma, then Ruby.
4. **core + ui-ffi: ops 14-20.** host-op handlers over 1-2, staging buffer
   lifecycle (abort, lease, reset), op_mask bits, info fixture, header regen
   (dep 2). No hardware. -> Ruby.
5. **C: firmware side.** ImportDevice handler in persist.c (slot create, no
   key, mru from C's counter, named exception in persist.h), `bonded` computed
   from the link-key DB at every upsert push, PlatformInfo push at
   HCI_STATE_WORKING, GET_BACKUP 0x09 + publish buffer, GET_INFO bump +
   static assert (dep 3, 4). **Hardware:** Tess proves export/import/reboot on
   one board, keyless Connect pairs with headphones in pairing mode, restore
   while streaming. -> Ruby, then Tess.
6. **web: proto + session.** proto/backup.ts vs fixtures, envelope, sha256,
   chunked transfer, plan/progress/error model, FakeTransport backup model
   (dep 1, 2, 4 fixtures; parallel with 5). -> Ruby.
7. **web: Backup UI.** Uma's screens, then implementation (dep 6). -> Uma,
   then Ruby.
8. **Migration acceptance on hardware:** Pimoroni -> custom board end to end
   per sec 8 (dep 5, 7). Both boards flashed with the new firmware first. ->
   Tess.

## 11. Risks

- The keyless-Connect-pairs assumption (sec 6) is unverified on the ESP32
  controller; step 5 proves it before the web is built on it.
- `bonded` staleness after a BTstack key drop until the next echo.
- Bank migration during a restore while streaming: a longer blackout than a
  single record write; user-initiated and accepted, but Tess should time it.
- Firmware skew: both boards need the export/import firmware. The source
  board must be updated before it can export.
