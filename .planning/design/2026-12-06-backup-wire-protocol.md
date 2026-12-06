# Backup/restore wire protocol (iface 6, ops 14-20 + GET_BACKUP 0x09)

Bead pico-link-vu67.4 (S4). Implements sec 5 of
`2026-12-06-device-state-export-import.md`; this file is the contract S5 (C) and
S6 (web) build to. All ops use the existing HOST_OP framing
(`2026-09-27-iface6-eq-management-protocol.md` sec 4: header `op_proto=1, op, seq,
flags`; result via GET_OP_STATUS, 21 B header + payload). `op_proto` stays 1.
Core owns every format; C copies bytes. Real-handler fixtures:
`fixtures/host_op/{request,status}-*restore*|*backup*.bin` (check/regenerate with
`UPDATE_FIXTURES=1 cargo test -p pico-link-core host_op_backup_tests`); op codes and
error ordinals in `fixtures/host_op/op-errors.json`. Image format: `fixtures/backup/`.

## Ops (payload = GET_OP_STATUS payload; all LE)

| op | Name | Request body | Result payload |
|---|---|---|---|
| 14 | BACKUP_PREPARE | - | `u16 len, u32 crc32, u16 backup_seq` |
| 15 | RESTORE_BEGIN | `u16 total_len (1..=4096), u32 crc32` | - |
| 16 | RESTORE_CHUNK | `u16 offset, data[1..=1000]` | - |
| 17 | RESTORE_PLAN | - | see Plan |
| 18 | RESTORE_APPLY | `u16 plan_token` | - |
| 19 | RESTORE_ABORT | - | - |
| 20 | RESTORE_STATUS | - | `u8 state, done, total, failed, failed_kind, failed_index` |

Largest request: 4 + 2 + 1000 = 1006 B (fits the 1 KB mailbox).

### Download (export)
1. BACKUP_PREPARE (NOT_READY until both stores loaded; DEVICE_BUSY while a restore
   is applying). Core encodes the image and keeps it.
2. C: after `pl_ui_host_op`, call `pl_ui_backup_image(ui, buf, cap)` (new, additive
   FFI symbol, `cap >= 1086` = GET_INFO `backup_max_len`). Returns the length once
   per prepare (0 = unchanged / not prepared / cap too small). Copy into the static
   publish buffer (1536 B).
3. **GET_BACKUP, bReq 0x09, IN**: `wValue` = byte offset, reply
   `min(wLength, len - offset)` bytes of the published image (0 bytes at/after the
   end); same SETUP-handler-serves-from-C-buffer shape as GET_LIBRARY. Web reads
   512 B pages, checks `len`/`crc32` (IEEE, whole image) and that `backup_seq` is
   unchanged (a re-prepare mid-download changes it; restart).

### Upload (restore)
BEGIN (replaces any earlier session; DEVICE_BUSY while applying; NOT_READY until
stores loaded) -> CHUNKs in any order, retries allowed (writing the same bytes
again is fine; a chunk after PLAN invalidates the plan) -> PLAN -> APPLY.
`RESTORE_BEGIN.crc32` must equal the CRC of the staged bytes (and the image header's
own crc is checked by the decoder). Chunk errors: INVALID_REQUEST (empty, >1000, or
`offset+len > total_len`), NO_SESSION (no BEGIN, aborted, lease-expired, or already
applying).

### Plan (op 17 payload)
`u8 settings_changed, effects_create, effects_overwrite, devices_new,
devices_update, devices_need_pairing, skipped_unknown, store_full (always 0 on
success), device_count, device_decision[device_count], u16 plan_token`
(decision per image device in image order: 1 new keyless, 2 update bonded here,
3 update keyless). Max 19 B. Writes nothing. Refusals: INVALID_REQUEST (missing
chunk bytes, crc mismatch, malformed/duplicate section, duplicate effect id /
device, dangling effect ref, quality > 4), BLOB_VERSION / BAND_COUNT /
RESERVED_BAND_KIND / NAME_INVALID / NAME_TAKEN (duplicate name in image) /
GAIN_RANGE / FREQ_RANGE / Q_RANGE / PREAMP_RANGE, EDITOR_OPEN, DEVICE_BUSY (wizard
open or any connect attempt in flight), NO_SESSION.
**Per-record rejections** put the section type in the status `effect_id` word
(2 effects, 3 devices), the 0-based record index in `line`, and the band index /
value in `band` / `value` (as SAVE does).
**STORE_FULL** (error 4) carries payload `u8 effects_over, u8 devices_over`: how
many to delete / forget, then retry. Nothing can be applied.
`plan_token` = u16 fold of crc32(image_crc, library_rev), never 0. Any library
change after PLAN (effect or device change, connect-state flip) makes APPLY return
CONFLICT: re-PLAN.

### Apply and progress
APPLY (token must match, plan must exist, else NO_SESSION / CONFLICT; EDITOR_OPEN /
DEVICE_BUSY re-checked; STORE_FULL re-checked against live state) queues the
ordinary commands (`SavePreset` effects first, then `ImportDevice` oldest-mru first)
and feeds changed settings through the existing latches (display apply+save,
cushion, ABR floor, now-playing save). Staging buffer is freed. Merge is
non-destructive and idempotent (applying the same image twice queues nothing).

RESTORE_STATUS `state`: 0 idle, 1 receiving, 2 planned, 3 applying, 4 complete.
`total` = changed settings + effect writes + device writes; settings count as done
when queued; an effect write is done on its `PresetLoaded` echo, a device write on
its `PairedDeviceUpserted` echo. A `PresetDeleted` echo for a pending effect, or no
echo within 5 s of APPLY, counts as failed: `failed` = count, `failed_kind`
1 effect / 2 device, `failed_index` = image index of the FIRST failure. state 4 with
`failed > 0` = partial restore (re-run the same file; it is idempotent). The result
stays readable until BEGIN or ABORT. While state is 3, SAVE/DELETE/ASSIGN/FORGET/
SET_DEVICE_QUALITY, BACKUP_PREPARE, BEGIN, APPLY and ABORT return DEVICE_BUSY.

ABORT drops the staging buffer and any finished result. `pl_ui_host_lease_expired`
(2 s of no iface-6 traffic; C should also call it on configd reset) drops staging
and plan in states 1-2 but never the progress of a committed apply.

## Errors
Appended: `NO_SESSION = 24`. All others reuse the existing flat vocabulary
(INVALID_REQUEST 1, NOT_READY 3, STORE_FULL 4, CONFLICT 6, EDITOR_OPEN 7,
DEVICE_BUSY 20, ...).

## ABI / GET_INFO (for S5)
- Additive only: ops 14-20 need no new FFI entry (they ride `pl_ui_host_op`); one new
  symbol `pl_ui_backup_image`; one `PlUi` field (opaque to C). No `PlEvent` /
  `PlCommand` change (`ImportDevice` landed in S2/S3). `MAX_OP_STATUS_LEN` unchanged
  (plan payload 19 B < the PARSE_APO bound).
- S5: set op_mask bits 14-20, bump GET_INFO `info_ver` appending `u16
  backup_max_len` (= 1086), add GET_BACKUP 0x09 to the SETUP handler.
