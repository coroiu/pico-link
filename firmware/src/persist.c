// Pico Link firmware -- M5 persistence (bead pico-link-cz0.6). See
// persist.h's module doc for the design summary; full design of record is
// pico-link-cz0.6.1's closed-bead comment.
#include "persist.h"

#include <stddef.h>
#include <string.h>

#include "hardware/flash.h"
#include "hardware/sync.h"
#include "pico/btstack_flash_bank.h"
#include "pico/time.h"

#include "btstack.h"
#include "btstack_tlv.h"
#include "btstack_tlv_flash_bank.h"
#include "classic/btstack_link_key_db_tlv.h"
#ifdef ENABLE_BLE
#include "ble/le_device_db_tlv.h"
#endif

#include "a2dp.h"
#include "persist_bank_logic.h"
#include "bt.h"
#include "usb_audio.h"
#include "usb_class.h"
#include "usb_pump.h"

// This project's schema version for the PL:M:0 marker's stored value --
// bumped only when pl_persist_device_record_t's on-flash shape changes in a
// way old readers can't tolerate. A marker this build doesn't know (e.g. a
// downgrade after a bump) deletes NOTHING: the PL:M/D/P records are neither
// loaded nor written (s_store_frozen), so the firmware that wrote them finds
// them intact. BTstack's BTL/BTD/BTC link-key tags are a separate namespace.
#define PL_PERSIST_SCHEMA_VERSION 1u
// Only schema 1 has ever existed, so there is nothing to migrate from. A bump
// must add the migration to pl_persist_init before relaxing this: without
// one, the new firmware freezes (and shows none of) every v1 store.
_Static_assert(PL_PERSIST_SCHEMA_VERSION == 1u, "write the persist schema migration first");

// Settle + rate-limit timers (design point 4): a save staged by a fresh
// ConnectSucceeded waits 2s before it's eligible to actually write (in case
// a second event supersedes it almost immediately -- e.g. a fast
// reconnect-to-a-different-device churn), and no more than one write happens
// per 10s regardless of how many saves get staged in between.
#define PL_PERSIST_SETTLE_US (2ull * 1000ull * 1000ull)
#define PL_PERSIST_MIN_INTERVAL_US (10ull * 1000ull * 1000ull)

// PL_PERSIST_DEVICE_SLOTS (persist.h) is the slot count -- widened from a
// single slot (index 0 only) to 8 by bead pico-link-4vb.6 (T1), per design
// `.planning/design/2026-09-01-remembered-devices.md` section 6. The record
// shape (pl_persist_device_record_t below) is unchanged -- it already
// carried every field this needed; only how many slots get used, and which
// fields a write actually populates, changed.

static inline uint32_t pl_persist_tag(uint8_t kind, uint8_t index) {
    return ((uint32_t)'P' << 24) | ((uint32_t)'L' << 16) | ((uint32_t)kind << 8) | (uint32_t)index;
}

// --- On-flash record shapes ---

typedef struct __attribute__((packed)) {
    uint8_t schema_version;
} pl_persist_marker_t;

// ~52 bytes -- design point 4's "a 52-byte record write is up to 3
// blackouts of ~3ms" figure. `preset_id` is a REFERENCE into the PL:P
// global preset store (design point 2, Andreas's pico-link-ryw constraint:
// "if I forget a device then the EQ will not be lost"; bead pico-link-ryw.6
// wires the read/write side -- see PL_PERSIST_DEVICE_FIELD_PRESET_ID in
// persist.h) -- 0 (PL_PERSIST_PRESET_ID_NONE) means "no preset assigned",
// and so does any id the PL:P store no longer holds (a dangling reference
// after a delete, design `.planning/design/2026-09-25-dsp-effects-
// stage.md` sec 2.4) -- `core` resolves both cases as Off, this module
// never does.
//
// `codec_id` and `ldac_quality` (design findings 1.1/1.2,
// .planning/design/2026-09-02-device-page-seam.md, bead pico-link-ay0.1),
// confirmed against the existing (pre-this-bead) shape: PL_PERSIST_SCHEMA_VERSION
// stays 1 -- both fields already existed and already rode through
// pl_persist_rmw's read-modify-write untouched before this bead populated
// them, so an existing record's zero bytes are already exactly the
// sentinels these encodings want. Neither is written by anything before
// this bead lands, so every record in the field today reads back 0 for
// both.
//
//   codec_id: codec_table.h's PL_CODEC_ID_* -- a PINNED per-row identity,
//   NEVER the PL_CODECS array index (index order is the negotiation
//   preference order and is designed to change). 0 (PL_CODEC_ID_AUTOMATIC)
//   means "no pin, follow the normal preference walk" and is also the
//   correct reading of an old/never-written record.
//
//   ldac_quality: 1-BASED, NOT a raw LDACBT_EQMID_* value --
//   LDACBT_EQMID_HQ is literally 0 (ldacBT.h:129), so storing the raw
//   EQMID would make "never chosen" and "explicitly chose 990 kbps" the
//   same byte forever. 0 = unset (use whatever codec_ldac.c's init()
//   configures by default), 1 = 990 kbps (LDACBT_EQMID_HQ), 2 = 660 kbps
//   (LDACBT_EQMID_SQ), 3 = 330 kbps (LDACBT_EQMID_MQ), 4 = Adaptive --
//   IMPLEMENTED, bead pico-link-7jol.3, see .planning/design/2026-09-07-
//   ldac-abr-control-loop.md sec 0.1: the reachable ladder is 5 rungs, not
//   3, and the controller walks it with ldacBT_alter_eqmid_priority. The
//   EQMID mapping itself lives in exactly one place, codec_ldac.c -- this
//   module stores and moves the byte, never interprets it.
typedef struct __attribute__((packed)) {
    uint8_t addr[6];
    uint8_t name[32];
    uint8_t name_len;
    uint8_t codec_id;
    uint8_t ldac_quality;
    uint8_t volume;
    uint8_t flags; // PL_PERSIST_DEVICE_FLAG_*
    uint32_t mru_seq;
    uint16_t preset_id;
    uint16_t crc16;
} pl_persist_device_record_t;
_Static_assert(sizeof(pl_persist_device_record_t) == 51u, "on-flash device record changed: schema bump + migration");

// flags bit 0: this device has negotiated LDAC at least once. Set by a
// pairing/reconnect write, never cleared (Forget deletes the whole record).
// Every record written before it existed has flags == 0, so no schema bump.
#define PL_PERSIST_DEVICE_FLAG_LDAC_SEEN 0x01u
// flags bits 1-6: the codecs this device offered that this board supports,
// bit n = PL_CODEC_ID n (ids 1..4 exist; 5 and 6 are headroom). 0 on older
// records: not known yet.
#define PL_PERSIST_DEVICE_FLAG_CODECS 0x7Eu
// flags bit 7 (bead pico-link-f1rf.6): the headphones advertised LDAC at 96 kHz
// (LDAC capability byte 6 & 0x04) the last time LDAC was negotiated, in any USB
// mode. Only ever set together with bit 0; never cleared (Forget deletes the
// record). The design note said "bit 1", but bits 1-4 already hold the codec set.
// Downgrade: an older firmware masked bits 1-7 as codecs and would read bit 7 as
// "codec id 7" (harmless, not a PL_CODEC_ID) and drop it on its next write.
#define PL_PERSIST_DEVICE_FLAG_LDAC_96K_SEEN 0x80u

// Bead pico-link-qivj.5 (S11): PL:S:0, the global display-settings record.
// Self-versioned SEPARATELY from PL_PERSIST_SCHEMA_VERSION (the device/
// marker schema) -- design point D10: a device-schema mismatch must not
// wipe display prefs, and this record's own version byte must not force a
// device-schema bump either. `screensaver_mode`/`screensaver_timeout_s` are
// the raw wire bytes core's `DisplaySettings::to_wire`/`from_wire` already
// define (1=Off, 2=Dim; timeout_s 0=Never/30/60/120/300) -- this module
// stores and moves the bytes, never interprets them (same discipline as
// ldac_quality above).
#define PL_PERSIST_SETTINGS_VERSION 1u
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t screensaver_mode;
    uint16_t screensaver_timeout_s;
    uint16_t crc16;
} pl_persist_display_settings_record_t;

// Bead pico-link-sube.9 (Aurora S5): PL:S:9 = [saver_bright, saver_scope] (v1/v2),
// the two screensaver extras PL:S:0 has no room for. Own version byte, same
// independent-versioning discipline as every PL:S:<i>. Raw wire bytes core's
// `SaverBright`/`SaverScope` define (0 = Auto / Always); stored, never parsed.
// Absent is NORMAL (every board that predates Aurora): loads as (0, 0, 0).
//
// Bead pico-link-sube.15: version 2 adds `saver_speed` (core's `SaverSpeed`
// wire: 0 = Normal, so absent is the default). Version 1 records (5 bytes,
// no speed) are still READ, as speed 0, so a board that saved extras before
// Speed existed keeps them; every write is version 2.
//
// Bead pico-link-sube.17: version 3 keeps the v2 layout but the byte that was
// `saver_scope` is now `saver_connected`, the screensaver type (core's
// ScreensaverMode wire, 1 Black / 2 Dim / 3 Aurora) used while the headphones
// are CONNECTED; PL:S:0's mode byte is the type while DISCONNECTED (and stays
// a valid single type for old readers). v1 and v2 records are still READ and
// migrated from (type, scope) at load (pl_persist_migrate_scope); an absent
// record migrates as scope 0 (connected = mode). Every write is version 3, and
// the first display-settings write after a legacy/absent load always writes
// it (the migration lives only in RAM until then).
#define PL_PERSIST_SAVER_EXTRAS_VERSION 3u
#define PL_PERSIST_SAVER_EXTRAS_VERSION_V2 2u
#define PL_PERSIST_SAVER_EXTRAS_VERSION_V1 1u
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t saver_bright;
    uint8_t saver_connected; // v2: saver_scope
    uint8_t saver_speed;
    uint16_t crc16;
} pl_persist_saver_extras_record_t;
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t saver_bright;
    uint8_t saver_scope;
    uint16_t crc16;
} pl_persist_saver_extras_record_v1_t;

// Bead pico-link-8pp1.4 (S3): PL:S:1, the global congestion-cushion-policy
// record -- design `.planning/design/2026-09-24-congestion-cushion.md`
// sec 4. Own version byte, SEPARATE from PL_PERSIST_SETTINGS_VERSION (see
// PL_PERSIST_INDEX_CUSHION_POLICY's doc comment in persist.h for why).
// `policy` is the raw wire byte `pico_link_core::audio::CushionPolicy::
// to_wire`/`from_wire` already define (0=unset, 1=Low, 2=Stable, 3
// reserved for a possible future Super-stable mode) -- this module stores
// and moves the byte, never interprets it (same discipline as
// screensaver_mode above / ldac_quality in the device record).
#define PL_PERSIST_CUSHION_POLICY_VERSION 1u
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t policy;
    uint16_t crc16;
} pl_persist_cushion_policy_record_t;

// Bead pico-link-d42g.3 (F3): PL:S:2, the global LDAC Adaptive-floor
// record -- design `.planning/design/2026-09-25-adaptive-floor.md` sec 2.
// Own version byte, SEPARATE from PL_PERSIST_SETTINGS_VERSION/
// PL_PERSIST_CUSHION_POLICY_VERSION, same reasoning as PL:S:1 above.
// `floor` is the raw wire byte `pico_link_core::audio::AbrFloor::
// to_wire`/`from_wire` already define (0=unset->330, 1=330, 2=246, 3=198)
// -- this module stores and moves the byte, never interprets it (same
// discipline as `policy` above). Uses the shared
// pl_persist_load_u8_setting/pl_persist_store_u8_setting helpers below
// rather than its own bespoke read/write pair.
#define PL_PERSIST_ABR_FLOOR_VERSION 1u

// Bead pico-link-24wp.23: PL:S:4, the NOW PLAYING settings group (HOME
// BLOCK, IDLE VIEW delay, VIEW STYLE, VIEW BRIGHT, ALBUM ART) packed into
// ONE byte by pico_link_core::NowPlayingSettings::to_wire -- this module
// stores and moves the byte, never interprets it. Own version byte, same
// independent-versioning discipline as PL:S:1/PL:S:2.
#define PL_PERSIST_NP_SETTINGS_VERSION 1u
#define PL_PERSIST_NP_VIEW_PERCENT_VERSION 1u
#define PL_PERSIST_NP_LEVEL_METER_VERSION 1u
#define PL_PERSIST_NP_STATUS_BAR_VERSION 1u
// No record for a PL:S:7/8 flag; core keeps its default. Never stored.
#define PL_PERSIST_NP_FLAG_ABSENT 0xFFu
#define PL_PERSIST_BRIGHTNESS_VERSION 1u
#define PL_PERSIST_AUDIO_WARNINGS_VERSION 1u
#define PL_PERSIST_USB_HIDE_VERSION 1u
#define PL_PERSIST_PHONE_CONTROL_VERSION 1u
#define PL_PERSIST_BUTTON_MAP_VERSION 1u
#define PL_PERSIST_USB_CLASS_VERSION 1u
#define PL_PERSIST_USB_HIRES_VERSION 1u
#define PL_PERSIST_BLE_APPROVAL_MIGRATED_VERSION 1u
#define PL_PERSIST_BLE_PHONE_LRU_VERSION 1u
#define PL_PERSIST_BLE_PHONE_LRU_MAX 6u
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t n;
    uint8_t order[PL_PERSIST_BLE_PHONE_LRU_MAX];
    uint16_t crc16;
} pl_persist_ble_phone_lru_record_t;

// Bead pico-link-ryw.15: PL:S:3, the durable preset-id high-water mark.
// Own version byte, SEPARATE from every other PL:S:<i> version above, same
// independent-versioning discipline. Unlike the 1-byte PL:S:<i> records
// above, this is a u16 (`next_id` can legitimately exceed 255 once more
// than 255 presets have ever been created, even though only
// PL_PERSIST_PRESET_SLOTS can be occupied at once) -- see
// pl_persist_preset_next_id_record_t below.
#define PL_PERSIST_PRESET_NEXT_ID_VERSION 1u

// Bead pico-link-ryw.6, design `.planning/design/2026-09-25-dsp-effects-
// stage.md` sec 2.2: PL:P:<slot>, one DSP-preset record. `blob` is entirely
// OPAQUE to C -- Rust owns the wire format (to_wire/from_wire, its own
// per-field-fallback version byte inside the blob itself); this module
// only ever stores and moves the `blob_len`-byte prefix, exactly the same
// "C never parses" discipline `pl_persist_display_settings_record_t`'s
// `screensaver_mode` etc. apply to a single byte, just extended to a whole
// buffer. `preset_id` is never 0 in a valid record (0 is
// PL_PERSIST_PRESET_ID_NONE, reserved) and is never reused across the
// store's lifetime (design sec 2.2's monotonic id allocator, s_next_preset_id
// below).
#define PL_PERSIST_PRESET_VERSION 1u
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint16_t preset_id;
    uint8_t blob_len;
    uint8_t blob[PL_PERSIST_PRESET_BLOB_LEN];
    uint16_t crc16;
} pl_persist_preset_record_t;

// CRC16/CCITT-FALSE (poly 0x1021, init 0xFFFF) over every field of
// pl_persist_device_record_t EXCEPT crc16 itself. A bit-loop, not a table --
// records are tiny (50 bytes) and written at most once per ~10s, so table
// memory isn't worth spending on a bare-metal build.
static uint16_t pl_persist_crc16(const uint8_t *data, size_t len) {
    uint16_t crc = 0xFFFF;
    for (size_t i = 0; i < len; i++) {
        crc ^= (uint16_t)data[i] << 8;
        for (int bit = 0; bit < 8; bit++) {
            crc = (crc & 0x8000) ? (uint16_t)((crc << 1) ^ 0x1021) : (uint16_t)(crc << 1);
        }
    }
    return crc;
}

static btstack_tlv_flash_bank_t s_tlv_context;
static const btstack_tlv_t *s_tlv_impl;

// Bead pico-link-d42g.3 (F3), design `.planning/design/2026-09-25-
// adaptive-floor.md` sec 2: shared load/store helpers for the growing
// family of one-byte PL:S:<i> settings records (PL:S:1 cushion policy,
// PL:S:2 Adaptive floor) -- named as debt in that design ("this is the
// third copy of the 1-byte settings-record boilerplate"). Same wire shape
// as pl_persist_cushion_policy_record_t: {u8 version; u8 value; u16
// crc16}. `name` is a short label for the pl_log lines only (e.g. "abr
// floor") -- it is never written to flash. PL:S:0 (display settings) is
// NOT moved onto this: its layout has an extra u16 field, so it isn't a
// one-byte setting.
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t value;
    uint16_t crc16;
} pl_persist_u8_setting_record_t;

// Returns false, leaving `*out_value` untouched, on any of: absent record,
// wrong length, wrong version, bad CRC -- same "no migration, just fall
// back to the caller's default" contract every PL:S:<i> loader in this
// file already follows (see pl_persist_init's PL:S:0/PL:S:1 blocks).
static bool pl_persist_load_u8_setting(uint8_t index, uint8_t version, const char *name, uint8_t *out_value) {
    pl_persist_u8_setting_record_t rec;
    int rec_len = s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, index), (uint8_t *)&rec, sizeof(rec));
    if (rec_len != (int)sizeof(rec)) {
        pl_log("persist: no PL:S:%u %s record -- using default\r\n", (unsigned)index, name);
        return false;
    }
    if (rec.version != version) {
        pl_log(
            "persist: PL:S:%u %s version mismatch (got %u, expected %u) -- using default\r\n", (unsigned)index, name,
            (unsigned)rec.version, (unsigned)version
        );
        return false;
    }
    uint16_t crc = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_u8_setting_record_t, crc16));
    if (crc != rec.crc16) {
        pl_log(
            "persist: PL:S:%u %s CRC mismatch (got 0x%04x, computed 0x%04x) -- using default\r\n", (unsigned)index, name, rec.crc16,
            crc
        );
        return false;
    }
    *out_value = rec.value;
    pl_log("persist: loaded PL:S:%u %s=%u\r\n", (unsigned)index, name, (unsigned)rec.value);
    return true;
}

static void pl_persist_store_u8_setting(uint8_t index, uint8_t version, uint8_t value) {
    pl_persist_u8_setting_record_t rec = {.version = version, .value = value, .crc16 = 0};
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_u8_setting_record_t, crc16));
    s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, index), (const uint8_t *)&rec, sizeof(rec));
}

// Bead pico-link-ryw.15: PL:S:3 wire shape -- {u8 version; u16 next_id; u16
// crc16}, a widened sibling of pl_persist_u8_setting_record_t above (this
// value needs more than a byte, see PL_PERSIST_PRESET_NEXT_ID_VERSION's doc
// comment).
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint16_t next_id;
    uint16_t crc16;
} pl_persist_preset_next_id_record_t;

// Returns false, leaving `*out_next_id` untouched, on any of: absent
// record, wrong length, wrong version, bad CRC -- same "no migration, just
// fall back to the caller's default" contract as pl_persist_load_u8_setting
// above. Callers treat false as "no durable high-water mark yet -- trust
// the slot-derived computation" (see pl_persist_init's preset-loading
// block).
static bool pl_persist_load_preset_next_id(uint16_t *out_next_id) {
    pl_persist_preset_next_id_record_t rec;
    int rec_len = s_tlv_impl->get_tag(
        &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PRESET_NEXT_ID), (uint8_t *)&rec, sizeof(rec)
    );
    if (rec_len != (int)sizeof(rec)) {
        pl_log("persist: no PL:S:%u preset_next_id record -- trusting slot-derived value\r\n", (unsigned)PL_PERSIST_INDEX_PRESET_NEXT_ID);
        return false;
    }
    if (rec.version != PL_PERSIST_PRESET_NEXT_ID_VERSION) {
        pl_log(
            "persist: PL:S:%u preset_next_id version mismatch (got %u, expected %u) -- trusting slot-derived value\r\n",
            (unsigned)PL_PERSIST_INDEX_PRESET_NEXT_ID, (unsigned)rec.version, (unsigned)PL_PERSIST_PRESET_NEXT_ID_VERSION
        );
        return false;
    }
    uint16_t crc = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_preset_next_id_record_t, crc16));
    if (crc != rec.crc16) {
        pl_log(
            "persist: PL:S:%u preset_next_id CRC mismatch (got 0x%04x, computed 0x%04x) -- trusting slot-derived value\r\n",
            (unsigned)PL_PERSIST_INDEX_PRESET_NEXT_ID, rec.crc16, crc
        );
        return false;
    }
    *out_next_id = rec.next_id;
    pl_log("persist: loaded PL:S:%u preset_next_id=%u\r\n", (unsigned)PL_PERSIST_INDEX_PRESET_NEXT_ID, (unsigned)rec.next_id);
    return true;
}

// Persists the current high-water mark. Called synchronously from
// pl_persist_drain_preset_stage_head's rule (b) branch, in the same
// async_context call that already performs a flash write for the newly
// claimed preset slot -- see persist.h's PL_PERSIST_INDEX_PRESET_NEXT_ID
// doc comment for why this record must exist at all.
static void pl_persist_store_preset_next_id(uint16_t next_id) {
    pl_persist_preset_next_id_record_t rec = {.version = PL_PERSIST_PRESET_NEXT_ID_VERSION, .next_id = next_id, .crc16 = 0};
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_preset_next_id_record_t, crc16));
    s_tlv_impl->store_tag(
        &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PRESET_NEXT_ID), (const uint8_t *)&rec, sizeof(rec)
    );
}

static pl_persist_status_t s_boot_status = PL_PERSIST_STATUS_FIRST_BOOT;

// Every path that writes a PL:D or PL:P record calls this first.
static void pl_persist_store_marker(void) {
    pl_persist_marker_t marker = {.schema_version = PL_PERSIST_SCHEMA_VERSION};
    s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_MARKER, 0), (const uint8_t *)&marker, sizeof(marker));
}

// Design finding 1.4 (.planning/design/2026-09-02-device-page-seam.md sec
// 1.4, bead pico-link-ay0.1): the LIVE in-RAM mirror of every occupied slot
// -- supersedes two things that used to be separate and, critically, went
// stale after boot: the old s_boot_devices snapshot (bead pico-link-4vb.7,
// filled ONLY by pl_persist_init()'s load loop and never touched again) and
// the old s_slot_occupied/s_slot_addr slot-selection cache (bead
// pico-link-4vb.6, which WAS kept live by every write but only carried
// occupancy + address, not settings). This struct is now the one place
// that answers "what does slot N currently hold" for every purpose --
// pl_persist_find_slot_for_addr/find_free_slot's slot selection,
// pl_persist_boot_device_count/at's boot snapshot (computed live from this,
// see those functions below), and pl_persist_get_device_settings's reader.
//
// Populated by pl_persist_init()'s load loop AND updated by the shared RMW
// core (pl_persist_rmw) on every successful write, in the same
// cyw43/BTstack async_context critical section that performs the flash
// write itself -- so codec_id/ldac_quality here can never lag what was
// actually written. Never itself written to flash; a stale read here can
// only ever be corrected by the next get_tag inside pl_persist_rmw's own
// read-modify-write, exactly as the old occupancy cache's doc comment
// argued.
typedef struct {
    bool occupied;
    uint8_t addr[6];
    uint8_t name[32];
    uint8_t name_len;
    uint32_t mru_seq;
    // Design findings 1.1/1.2: codec_id is codec_table.h's PL_CODEC_ID_*
    // (0 = Automatic), ldac_quality is 1-based (0 = unset; NOT a raw
    // LDACBT_EQMID_* value -- see persist.h's doc comment on
    // pl_persist_request_device_settings).
    uint8_t codec_id;
    uint8_t ldac_quality;
    // Bead pico-link-ryw.6: the PL:P preset id this device references (0 =
    // PL_PERSIST_PRESET_ID_NONE = Off). Same "kept live by every write,
    // never just a boot-time snapshot" discipline as codec_id/ldac_quality
    // above.
    uint16_t preset_id;
    bool ldac_seen; // PL_PERSIST_DEVICE_FLAG_LDAC_SEEN
    bool ldac_96k;  // PL_PERSIST_DEVICE_FLAG_LDAC_96K_SEEN
    uint8_t codecs; // PL_PERSIST_DEVICE_FLAG_CODECS
} pl_persist_slot_t;
static pl_persist_slot_t s_slots[PL_PERSIST_DEVICE_SLOTS];

// pl_persist_note_codecs() sets, held until that device has a record. One
// entry per device: a single shared slot let device B's note overwrite
// device A's before A's deferred write ran (pico-link-2tc2.14). Sized to the
// device slots; the oldest entry is recycled when full (round-robin).
typedef struct {
    uint8_t addr[6];
    uint8_t codecs; // 0 = entry unused
} pl_persist_noted_codecs_t;
static pl_persist_noted_codecs_t s_noted[PL_PERSIST_DEVICE_SLOTS];
// pl_persist_note_ldac_96k(): set just before a pairing/reconnect write for the
// same address (a2dp.c, one async_context call), consumed by that write.
static uint8_t s_noted_96k_addr[6];
static bool s_noted_96k;
static uint8_t s_noted_next;

static const pl_persist_noted_codecs_t *pl_persist_noted_find(const uint8_t addr[6]) {
    for (uint8_t i = 0; i < PL_PERSIST_DEVICE_SLOTS; i++) {
        if (s_noted[i].codecs != 0 && memcmp(s_noted[i].addr, addr, 6) == 0) {
            return &s_noted[i];
        }
    }
    return NULL;
}

// Next mru_seq to stamp on a save -- seeded from whatever was loaded at
// boot (if anything) so a fresh save's mru_seq is monotonic across a
// reflash, not just within one power-on session. Bead pico-link-4vb.6 (T1):
// now the max mru_seq loaded across ALL PL_PERSIST_DEVICE_SLOTS slots, plus
// one (design section 6) -- not just slot 0's.
static uint32_t s_next_mru_seq = 1;

// Bead pico-link-ryw.6, design sec 2.2: the LIVE in-RAM mirror of every
// occupied PL:P preset slot -- same role as s_slots above, just for
// presets. Populated by pl_persist_init()'s preset load loop and kept live
// by pl_persist_execute_pending_save_preset_write/pl_persist_execute_
// pending_delete_preset_write, in the same async_context call that
// performs the flash write/delete itself.
typedef struct {
    bool occupied;
    // The flash record has a version this build doesn't know: not loaded,
    // never overwritten.
    bool reserved;
    uint16_t id;
    uint8_t blob_len;
    uint8_t blob[PL_PERSIST_PRESET_BLOB_LEN];
} pl_persist_preset_slot_t;
static pl_persist_preset_slot_t s_preset_slots[PL_PERSIST_PRESET_SLOTS];

// Next preset id to allocate -- seeded from the max id loaded at boot, plus
// one (same discipline as s_next_mru_seq above). Design sec 2.2: "ids are
// monotonic and never reused... at boot, next_id = max(stored) + 1". 0
// (PL_PERSIST_PRESET_ID_NONE) is reserved and never allocated, so this
// always starts at least at 1.
static uint16_t s_next_preset_id = 1;

static pl_persist_status_t s_preset_boot_status = PL_PERSIST_STATUS_FIRST_BOOT;

// Set at boot when the PL:M:0 schema is not ours: no PL:M/D/P write happens.
static bool s_store_frozen;

// Staged-save state (design point 4's "staged, gated, flushed" split).
static bool s_pending;
static uint8_t s_pending_addr[6];
// Optional name for the staged save. s_pending_name_len == 0 means "no name
// staged, leave whatever is on record" (pl_persist_do_write's convention).
static uint8_t s_pending_name[32];
static uint8_t s_pending_name_len;
// Sticky for the staged address: a later request for the same device (core's
// PersistDevice, which knows nothing about codecs) must not drop it.
static bool s_pending_ldac_seen;
static uint64_t s_pending_since_us;
static uint64_t s_last_write_us;
static bool s_have_last_write;
// Set by pl_persist_request_urgent_flush() (IRQ-context-safe: a plain
// monotonic bool write, no read-modify-write hazard -- see that function's
// doc comment), cleared only by pl_persist_execute_pending_write() after it
// actually writes. Lets a "flush on stream stop"/"flush before arming a
// stream" call site skip the settle/rate-limit gates without itself
// touching flash.
static volatile bool s_urgent;
// Code-review finding 1 (2026-09-01, on bd-pico-link-cz0.6): set the moment
// pl_persist_service() enqueues a write request onto bt.c's pending queue,
// cleared by pl_persist_execute_pending_write() once that write actually
// runs (or bails). Without this, pl_persist_service() -- called every
// superloop iteration while s_pending stays true -- would re-enqueue a
// PL_BT_PENDING_PERSIST_WRITE entry on every single iteration until the
// heartbeat (up to 100ms later) finally drains one, flooding bt.c's 8-slot
// pending queue and potentially crowding out a real scan/connect request.
static volatile bool s_write_enqueued;

// Bead pico-link-7jol.5, generalized by pico-link-ryw.6: a SECOND,
// independent staging slot for per-device SETTINGS writes (codec_id,
// ldac_quality, preset_id) -- see persist.h's doc comment on
// pl_persist_request_device_settings for why this is not folded into
// s_pending/s_pending_addr above, and for the field-mask coalescing
// contract. `s_device_settings_pending_mask` is an OR of every field a
// not-yet-drained call has staged for the CURRENT `s_device_settings_
// pending_addr` -- a call for a different address resets it (see
// pl_persist_request_device_settings's body).
static bool s_device_settings_pending;
static uint8_t s_device_settings_pending_addr[6];
static uint8_t s_device_settings_pending_mask;
static uint8_t s_device_settings_pending_codec_id;
static uint8_t s_device_settings_pending_ldac_quality;
static uint16_t s_device_settings_pending_preset_id;
static volatile bool s_device_settings_write_enqueued;

// Bead pico-link-vu67.7 (backup restore): ImportDevice ring. Unlike every
// staging slot above, a restore queues up to PL_PERSIST_DEVICE_SLOTS device
// writes back to back (one per superloop iteration), and the single-slot
// "freshest wins" staging would silently drop all but the last. So this is a
// real FIFO. Producer: thread context only (pl_persist_request_import_device,
// under save_and_disable_interrupts); consumer: the cyw43/BTstack
// async_context only (pl_persist_execute_pending_import_write), one entry per
// pending-queue drain. A full ring drops the request (logged): core never
// queues more than MAX_PAIRED_DEVICES and refuses a second apply while the
// first is in flight, and a dropped write surfaces as a missing echo, which
// core reports as a failed device after 5 s.
typedef struct {
    uint8_t addr[6];
    uint8_t name[32];
    uint8_t name_len;
    uint8_t codec_id;
    uint8_t ldac_quality;
    uint16_t preset_id;
} pl_persist_import_entry_t;
// Core never queues more than MAX_PAIRED_DEVICES (== PL_PERSIST_DEVICE_SLOTS,
// 8) ImportDevice per apply, one per superloop pass, while the drain is one per
// 100 ms heartbeat. A full/empty-distinguishing FIFO holds len-1 entries, so
// the length is 16 (15 usable) for generous headroom.
#define PL_PERSIST_IMPORT_FIFO_LEN 16u
_Static_assert(PL_PERSIST_IMPORT_FIFO_LEN >= PL_PERSIST_DEVICE_SLOTS + 1u, "import FIFO must hold a full device-count burst");
static pl_persist_import_entry_t s_import_ring[PL_PERSIST_IMPORT_FIFO_LEN];
static volatile uint8_t s_import_head; // producer (thread context)
static volatile uint8_t s_import_tail; // consumer (async_context)
static volatile bool s_import_write_enqueued;

// Bead pico-link-ryw.14, Ada's preset-id-allocation contract: an ORDERED,
// per-id staging table for PL:P preset saves/deletes -- replaces the old
// single-slot s_preset_save_pending_id/s_preset_delete_pending_id (which
// silently lost whichever request wasn't staged when two different ids
// landed before the drain, code-review finding on pico-link-ryw.14).
// `core` is now the sole allocator of preset ids, so C's job on a save is
// an UPSERT, not an allocate-or-overwrite decision -- see
// pl_persist_request_save_preset's doc comment for the full contract.
typedef enum {
    PL_PERSIST_PRESET_OP_SAVE,
    PL_PERSIST_PRESET_OP_DELETE,
} pl_persist_preset_op_t;

typedef struct {
    uint16_t id;
    pl_persist_preset_op_t op;
    uint8_t blob_len; // meaningful for PL_PERSIST_PRESET_OP_SAVE only
    uint8_t blob[PL_PERSIST_PRESET_BLOB_LEN];
} pl_persist_preset_stage_entry_t;

// `PL_PERSIST_PRESET_SLOTS * 2`: generous headroom over the flash slot
// budget itself (design comment's own sizing) -- a burst of edits to
// DIFFERENT presets between heartbeat drains is the only way this fills,
// and each drain only ever removes at most one edit's worth of headroom
// per preset actually being edited.
#define PL_PERSIST_PRESET_STAGE_SLOTS (PL_PERSIST_PRESET_SLOTS * 2u)

// Dense array: occupied entries live at indices [0, s_preset_stage_len),
// in FIFO (insertion) order -- draining the head and shifting the rest
// down by one is cheap at this size (at most 16 entries of ~86 bytes
// each), and keeping FIFO order matters because `core` allocates
// monotonically and its SavePreset commands arrive FIFO, so two distinct
// new ids reach the executor's upsert rule (b) in ascending order (see
// pl_persist_execute_pending_save_preset_write's doc comment).
static pl_persist_preset_stage_entry_t s_preset_stage[PL_PERSIST_PRESET_STAGE_SLOTS];
static uint8_t s_preset_stage_len;
static volatile bool s_preset_op_write_enqueued;

// Bead pico-link-qivj.5 (S11): a THIRD, independent staging slot -- global
// display settings (screensaver mode + idle timeout), not per-device, so it
// shares neither the pairing-write slot above nor the per-device-settings
// slot above it. Same short-critical-section RAM-only staging idiom; no
// addr, since this is a singleton record (PL:S:0).
static bool s_display_pending;
static uint8_t s_display_pending_mode;
static uint16_t s_display_pending_timeout_s;
static volatile bool s_display_write_enqueued;

// Bead pico-link-qivj.5 (S11): the PL:S:0 record loaded at boot (see
// pl_persist_init's load, which runs before the PL:M:0 marker check) --
// mirrors s_boot_status's role for the device store, but independent of it.
static bool s_display_settings_loaded;
static uint8_t s_display_settings_mode;
static uint16_t s_display_settings_timeout_s;
// Bead pico-link-sube.9: PL:S:9 extras (live mirror of what is on flash; 0,0 when absent).
static bool s_saver_extras_stored; // a VERSION-3 PL:S:9 record exists / was written
static uint8_t s_saver_legacy_scope; // scope from a v1/v2 record (0 when absent); only used while !s_saver_extras_stored
static uint8_t s_saver_bright;
static uint8_t s_saver_connected;
static uint8_t s_saver_speed;
static uint8_t s_display_pending_bright;
static uint8_t s_display_pending_connected;
static uint8_t s_display_pending_speed;

// Bead pico-link-8pp1.4 (S3): a FOURTH, independent staging slot -- the
// global cushion policy (PL:S:1), same shape as s_display_pending/
// s_display_settings_loaded above, just one field instead of two.
static bool s_cushion_pending;
static uint8_t s_cushion_pending_policy;
static volatile bool s_cushion_write_enqueued;
static bool s_cushion_policy_loaded;
static uint8_t s_cushion_policy;

// Bead pico-link-d42g.3 (F3): a FIFTH, independent staging slot -- the
// global LDAC Adaptive floor (PL:S:2), same shape as s_cushion_pending/
// s_cushion_policy_loaded above.
static bool s_abr_floor_pending;
static uint8_t s_abr_floor_pending_floor;
static volatile bool s_abr_floor_write_enqueued;
static bool s_abr_floor_loaded;
static uint8_t s_abr_floor;

// Bead pico-link-24wp.23: a SIXTH, independent staging slot -- the NOW
// PLAYING settings (PL:S:4), same shape as s_abr_floor_pending above.
static bool s_np_settings_pending;
static uint8_t s_np_settings_pending_packed;
static volatile bool s_np_settings_write_enqueued;
static bool s_np_settings_loaded;
static uint8_t s_np_settings;
static uint8_t s_np_view_percent_pending;
static uint8_t s_np_view_percent; // 0 = no PL:S:6 record
static uint8_t s_np_level_meter_pending;
static uint8_t s_np_level_meter = PL_PERSIST_NP_FLAG_ABSENT; // until a PL:S:7 record loads
static uint8_t s_np_status_bar_pending;
static uint8_t s_np_status_bar = PL_PERSIST_NP_FLAG_ABSENT; // until a PL:S:8 record loads
static bool s_brightness_pending;
static uint8_t s_brightness_pending_percent;
static volatile bool s_brightness_write_enqueued;
static bool s_brightness_loaded;
static uint8_t s_brightness;
static bool s_audio_warnings_pending;
static uint8_t s_audio_warnings_pending_on;
static volatile bool s_audio_warnings_write_enqueued;
static uint8_t s_audio_warnings; // 0 = Off or no PL:S:10 record
static bool s_usb_hide_pending;
static uint8_t s_usb_hide_pending_on;
static volatile bool s_usb_hide_write_enqueued;
static uint8_t s_usb_hide; // 0 = Off or no PL:S:13 record
static bool s_phone_control_pending;
static uint8_t s_phone_control_pending_on;
static volatile bool s_phone_control_write_enqueued;
static uint8_t s_phone_control = 1; // 1 = On (default, no PL:S:14 record)

// Bead pico-link-g40i.4: PL:S:11. The whole record, [version, single, double,
// hold]; version 0 = no record.
static bool s_button_map_pending;
static uint8_t s_button_map_pending_ids[3];
static volatile bool s_button_map_write_enqueued;
static uint8_t s_button_map[4];

// Bead pico-link-53wk.2: PL:S:12. RAM state is authoritative; thread context
// mutates it and sets dirty, the async-context drain stores whatever is current.
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t committed;
    uint8_t trial;
    uint8_t trial_attempts;
    uint8_t last_result;
    uint16_t crc16;
} pl_persist_usb_class_record_t;
static pl_uc_state_t s_uc_state = {.committed = PL_UC_CLASS_UAC2};
static volatile bool s_uc_dirty;
static volatile bool s_uc_write_enqueued;
// Bead pico-link-f1rf.16.8: PL:S:15, the 96 kHz toggle [version, on, pending] (+CRC).
// Same RAM-authoritative scheme as PL:S:12. ALWAYS stored before PL:S:12
// (usb_class_logic.h, WRITE ORDER).
typedef struct __attribute__((packed)) {
    uint8_t version;
    uint8_t on;
    uint8_t pending;
    uint16_t crc16;
} pl_persist_usb_hires_record_t;
static pl_uh_state_t s_uh_state;
static volatile bool s_uh_dirty;
static bool s_uh_boot_offered; // this boot's enumeration offered 96 kHz (toggle on and this image has it)

// Unconditional (NOT #ifndef NDEBUG-gated) firmware/storage-region collision
// check -- replaces btstack_flash_bank.c:53-58's assert, which pico-sdk's
// forced-Release build (CMAKE_BUILD_TYPE unset -> NDEBUG defined) silently
// elides. Checks against PICO_FLASH_BANK_STORAGE_OFFSET as OVERRIDDEN by
// firmware/CMakeLists.txt (one sector earlier than pico_flash_bank's own
// default -- see that override's comment for the picotool/RP2350 UF2
// metadata-block collision it avoids). A collision here means the .uf2
// itself would overwrite the store on every reflash, defeating the entire
// point of this bead (the reflash requirement, not just power-cycle) -- so
// this halts loudly rather than letting persistence quietly corrupt itself.
static void pl_persist_check_no_firmware_collision(void) {
    extern char __flash_binary_end;
    uint32_t flash_binary_end_offset = (uint32_t)((uintptr_t)&__flash_binary_end - XIP_BASE);
    uint32_t storage_offset = PICO_FLASH_BANK_STORAGE_OFFSET;
    if (flash_binary_end_offset > storage_offset) {
        pl_log(
            "persist: FATAL firmware image ends at flash offset 0x%lx, past the storage region start "
            "0x%lx -- halting (see persist.c's collision check)\r\n",
            (unsigned long)flash_binary_end_offset, (unsigned long)storage_offset
        );
        while (true) {
            tight_loop_contents();
        }
    }
}

// Loads every PL:P record and the PL:S:3 high-water mark, with the same
// per-record isolation as the device loop. Runs when the PL:M:0 schema is
// ours or the marker is absent, never for a schema we don't know.
static void pl_persist_load_presets(void) {
    bool any_preset_loaded = false;
    bool any_preset_corrupt = false;
    bool any_preset_foreign = false;
    uint16_t max_preset_id = 0;
    for (uint8_t slot = 0; slot < PL_PERSIST_PRESET_SLOTS; slot++) {
        pl_persist_preset_record_t rec;
        int rec_len = s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_PRESET, slot), (uint8_t *)&rec, sizeof(rec));
        if (rec_len <= 0) {
            // Slot never written -- not an error, just unoccupied.
            continue;
        }
        // Version before length: another version may well be another size.
        if (rec.version != PL_PERSIST_PRESET_VERSION) {
            pl_log(
                "persist: preset record version mismatch in slot %u (got %u, expected %u) -- keeping it, slot "
                "reserved\r\n",
                slot, rec.version, PL_PERSIST_PRESET_VERSION
            );
            s_preset_slots[slot].reserved = true;
            any_preset_foreign = true;
            continue;
        }
        if (rec_len != (int)sizeof(rec)) {
            continue;
        }
        uint16_t crc = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_preset_record_t, crc16));
        if (crc != rec.crc16) {
            pl_log(
                "persist: preset record CRC mismatch in slot %u (got 0x%04x, computed 0x%04x) -- dropping this "
                "record only\r\n",
                slot, rec.crc16, crc
            );
            s_tlv_impl->delete_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_PRESET, slot));
            any_preset_corrupt = true;
            continue;
        }
        if (rec.preset_id == PL_PERSIST_PRESET_ID_NONE) {
            // Should never happen (only pl_persist_execute_pending_save_
            // preset_write ever writes this tag, and it never allocates
            // id 0) -- treat as corrupt rather than trusting a sentinel
            // value as a real id.
            pl_log("persist: preset record in slot %u has id=0 (reserved) -- dropping this record only\r\n", slot);
            s_tlv_impl->delete_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_PRESET, slot));
            any_preset_corrupt = true;
            continue;
        }

        pl_persist_preset_slot_t *psl = &s_preset_slots[slot];
        psl->occupied = true;
        psl->id = rec.preset_id;
        psl->blob_len = rec.blob_len > (uint8_t)sizeof(psl->blob) ? (uint8_t)sizeof(psl->blob) : rec.blob_len;
        memcpy(psl->blob, rec.blob, sizeof(psl->blob));
        any_preset_loaded = true;
        if (rec.preset_id > max_preset_id) {
            max_preset_id = rec.preset_id;
        }
        pl_log("persist: loaded preset slot=%u id=%u blob_len=%u\r\n", slot, rec.preset_id, rec.blob_len);
    }
    s_next_preset_id = (uint16_t)(max_preset_id + 1);
    // Bead pico-link-ryw.15: take the max of the slot-derived value above
    // and PL:S:3's durable high-water mark. The durable mark can exceed
    // the slot-derived one whenever the highest-id preset was since
    // deleted -- without this, its id would be handed out again. An
    // absent/corrupt PL:S:3 record (e.g. a pre-ryw.15 flash image) simply
    // leaves the slot-derived value in place, same as before this bead.
    uint16_t persisted_next_id;
    if (pl_persist_load_preset_next_id(&persisted_next_id) && persisted_next_id > s_next_preset_id) {
        s_next_preset_id = persisted_next_id;
    }
    s_preset_boot_status = any_preset_foreign   ? PL_PERSIST_STATUS_VERSION_MISMATCH
                           : any_preset_corrupt ? PL_PERSIST_STATUS_RECORD_CORRUPT
                                                : PL_PERSIST_STATUS_LOADED;
    if (!any_preset_loaded) {
        pl_log("persist: no preset records\r\n");
    }
}

// Calls s_tlv_impl's get_tag/delete_tag directly (thread context -- called
// from pl_bt_init, itself called synchronously from main() before the
// superloop even starts) -- the ONE place in this file that's exempt from
// pl_persist_execute_pending_write's "async_context only" rule (code-review
// finding 1). Safe by construction, not by convention: this function's own
// caller (pl_bt_init) calls it BEFORE hci_power_control(HCI_POWER_ON), so
// no HCI event has fired yet and BTstack cannot have dispatched anything --
// including a put_link_key call -- through the cyw43/BTstack background
// async_context. There is nothing yet running on that queue for this call
// to race with. Every write after this point (pl_persist_execute_pending_write)
// goes through the deferred queue; this function does not, because at the
// moment it runs there is no concurrent writer to serialize against.
static int pl_persist_find_slot_for_addr(const uint8_t addr[6]);
static void pl_persist_merge_duplicate_slot(uint8_t keep, uint8_t dup_slot, const pl_persist_device_record_t *dup);

// --- Bead pico-link-l838.14 --------------------------------------------
// Reads both bank headers straight off the hal_flash_bank_t, logs them, and
// breaks the latched state persist_bank_logic.h describes by erasing bank 1.
// Runs BEFORE btstack_tlv_flash_bank_init_instance(), which is the code that
// would otherwise erase bank 0 and rewrite epoch 0 for the Nth time.
//
// Bank 1, not bank 0: in the latched state upstream has been erasing and
// rewriting bank 0 on every boot already, so whatever the current image put
// there is the newest thing in the store, while bank 1 is an orphan from an
// old migration. Erasing bank 1 leaves valid0 && !valid1, which
// get_latest_bank() resolves to bank 0 unconditionally.
//
// Diagnostic + self-heal, not a substitute for the fix in pl_persist_init():
// a single live TLV instance is what stops the state recurring.
static void pl_persist_bank_probe(void) {
    const hal_flash_bank_t *hal = pico_flash_bank_instance();
    uint8_t hdr[2][8];
    bool valid[2];
    int epoch[2];
    for (int bank = 0; bank < 2; bank++) {
        hal->read(NULL, bank, 0, hdr[bank], sizeof(hdr[bank]));
        valid[bank] = memcmp(hdr[bank], "BTstack", 7) == 0;
        epoch[bank] = hdr[bank][7] & 0x03;
    }
    const bool latched = pl_persist_bank_epochs_latched(valid[0], epoch[0], valid[1], epoch[1]);
    pl_log(
        "persist: bank0 %s epoch=%d, bank1 %s epoch=%d%s\r\n", valid[0] ? "valid" : "blank", epoch[0],
        valid[1] ? "valid" : "blank", epoch[1],
        latched ? " -- NON-ADJACENT EPOCHS (the store was wiping itself every boot), erasing bank1" : ""
    );
    if (latched) {
        hal->erase(NULL, 1);
    }
}

void pl_persist_open(void) {
    if (s_tlv_impl != NULL) {
        return;
    }
    pl_persist_check_no_firmware_collision();
    pl_persist_bank_probe();

    s_tlv_impl = btstack_tlv_flash_bank_init_instance(&s_tlv_context, pico_flash_bank_instance(), NULL);
    btstack_tlv_set_instance(s_tlv_impl, &s_tlv_context);
}

void pl_persist_init(void) {
    pl_persist_open();

    // --- Bead pico-link-l838.14: TAKE THE BANK BACK FROM pico-sdk. ---------
    // pl_persist_open() above ran from main() BEFORE cyw43_arch_init(), which
    // calls btstack_cyw43_init() -> setup_tlv()
    // (pico-sdk/src/rp2_common/pico_cyw43_driver/btstack_cyw43.c:28-46). That
    // function declares its OWN `static btstack_tlv_flash_bank_t
    // btstack_tlv_flash_bank_context`, runs a second
    // btstack_tlv_flash_bank_init_instance() over the SAME
    // pico_flash_bank_instance() window, and repoints the global TLV
    // singleton, the classic link-key DB and the LE device DB at it. Both
    // structs exist in the binary (nm: btstack_tlv_flash_bank_context.0 and
    // s_tlv_context) and each carries its own write_offset and current_bank,
    // so two independent append cursors write into one 4KB bank: each
    // overwrites the other's entries at non-erased offsets (programming only
    // ANDs bits down), each can migrate or erase without the other noticing,
    // and the end state is a corrupt chain plus two valid headers with
    // non-adjacent epochs -- the latch pl_persist_bank_probe() reports.
    // Measured on the Pico 2 W 2026-12-16 (t_pair1.txt, one boot, no migrate
    // logged): LE bonds appended at 0x38 -> 0x8c -> 0xd0 -> 0xe0 through
    // pico-sdk's context while the headphone link key went to 0x17 -- the
    // cursor OUR context still had from main()'s USB-class write -- straight
    // on top of them.
    // pl_persist_init() runs after cyw43_arch_init() (main.c:937-955 ->
    // bt.c:2365), so this is the first point where our context can be made
    // the only one. Re-init rather than merely repoint: pico-sdk's own init
    // may already have written (delete-older-tag, migrate), which would leave
    // our cached write_offset/current_bank stale.
    s_tlv_impl = btstack_tlv_flash_bank_init_instance(&s_tlv_context, pico_flash_bank_instance(), NULL);
    btstack_tlv_set_instance(s_tlv_impl, &s_tlv_context);

    // Shares this same TLV instance with BTstack's own link-key DB, per
    // design point 1 -- distinct tag namespace (BTL/BTD/BTC vs our
    // 'P','L',kind,index), so no collision is possible.
    hci_set_link_key_db(btstack_link_key_db_tlv_get_instance(s_tlv_impl, &s_tlv_context));

#ifdef ENABLE_BLE
    // setup_tlv() also pointed the LE device DB at its own context. On a
    // PL_BLE_CONTROL build pl_ble_control_init() re-reads the singleton
    // (which the line above has now put right), but a build without it would
    // otherwise leave LE bonds writing through pico-sdk's cursor.
    le_device_db_tlv_configure(s_tlv_impl, &s_tlv_context);
#endif

    // --- Bead pico-link-qivj.5 (S11), design D10: load PL:S:0 (display
    // settings) HERE -- BEFORE the PL:M:0 marker check below, and
    // unconditionally (not gated on that check's outcome) -- so neither a
    // first-boot early-return nor a device-schema version-mismatch
    // early-return (both a few lines down) can ever skip it. Self-versioned
    // independently of PL_PERSIST_SCHEMA_VERSION; a bad length, wrong
    // version or failed CRC just leaves s_display_settings_loaded false
    // (pl_persist_boot_display_settings returns false, main.c falls back to
    // core's own default) -- this record is never deleted here even when
    // invalid, unlike a CRC-bad device record, since a truncated/
    // corrupt PL:S:0 isn't evidence the whole store needs resetting.
    {
        pl_persist_display_settings_record_t rec;
        int rec_len = s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, 0), (uint8_t *)&rec, sizeof(rec));
        if (rec_len != (int)sizeof(rec)) {
            pl_log("persist: no PL:S:0 display-settings record -- using core defaults\r\n");
        } else if (rec.version != PL_PERSIST_SETTINGS_VERSION) {
            pl_log(
                "persist: PL:S:0 version mismatch (got %u, expected %u) -- using core defaults\r\n", rec.version,
                PL_PERSIST_SETTINGS_VERSION
            );
        } else {
            uint16_t crc = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_display_settings_record_t, crc16));
            if (crc != rec.crc16) {
                pl_log(
                    "persist: PL:S:0 CRC mismatch (got 0x%04x, computed 0x%04x) -- using core defaults\r\n", rec.crc16, crc
                );
            } else {
                s_display_settings_loaded = true;
                s_display_settings_mode = rec.screensaver_mode;
                s_display_settings_timeout_s = rec.screensaver_timeout_s;
                pl_log(
                    "persist: loaded display settings mode=%u timeout_s=%u\r\n", (unsigned)rec.screensaver_mode,
                    (unsigned)rec.screensaver_timeout_s
                );
            }
        }
    }

    // --- Bead pico-link-sube.9: PL:S:9 (screensaver extras), same placement.
    // Absent is normal (pre-Aurora flash): extras stay (0, 0) = Auto / Always.
    {
        pl_persist_saver_extras_record_t rec;
        s_saver_extras_stored = false;
        s_saver_legacy_scope = 0;
        s_saver_bright = s_saver_connected = s_saver_speed = 0; // defaults unless a valid record loads
        int rec_len = s_tlv_impl->get_tag(
            &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_SAVER_EXTRAS), (uint8_t *)&rec, sizeof(rec)
        );
        if (rec_len == (int)sizeof(pl_persist_saver_extras_record_v1_t)) {
            // Legacy v1 (no speed): same leading bytes, CRC in the v1 position.
            pl_persist_saver_extras_record_v1_t v1;
            memcpy(&v1, &rec, sizeof(v1));
            if (v1.version != PL_PERSIST_SAVER_EXTRAS_VERSION_V1) {
                pl_log("persist: PL:S:9 version mismatch (got %u) -- using Auto/Normal\r\n", (unsigned)v1.version);
            } else if (pl_persist_crc16((const uint8_t *)&v1, offsetof(pl_persist_saver_extras_record_v1_t, crc16)) != v1.crc16) {
                pl_log("persist: PL:S:9 CRC mismatch -- using Auto/Normal\r\n");
            } else {
                s_saver_bright = v1.saver_bright;
                s_saver_legacy_scope = v1.saver_scope; // migrated at boot read
                s_saver_speed = 0; // Normal
                pl_log("persist: loaded saver extras v1 bright=%u scope=%u\r\n", (unsigned)v1.saver_bright, (unsigned)v1.saver_scope);
            }
        } else if (rec_len != (int)sizeof(rec)) {
            pl_log("persist: no PL:S:9 saver-extras record -- using Auto/Normal\r\n");
        } else if (rec.version != PL_PERSIST_SAVER_EXTRAS_VERSION && rec.version != PL_PERSIST_SAVER_EXTRAS_VERSION_V2) {
            pl_log("persist: PL:S:9 version mismatch (got %u) -- using Auto/Normal\r\n", (unsigned)rec.version);
        } else if (pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_saver_extras_record_t, crc16)) != rec.crc16) {
            pl_log("persist: PL:S:9 CRC mismatch -- using Auto/Normal\r\n");
        } else if (rec.version == PL_PERSIST_SAVER_EXTRAS_VERSION_V2) {
            // v2: the third byte is the old scope; migrated at boot read.
            s_saver_bright = rec.saver_bright;
            s_saver_legacy_scope = rec.saver_connected;
            s_saver_speed = rec.saver_speed;
            pl_log(
                "persist: loaded saver extras v2 bright=%u scope=%u speed=%u\r\n", (unsigned)rec.saver_bright, (unsigned)rec.saver_connected,
                (unsigned)rec.saver_speed
            );
        } else {
            s_saver_extras_stored = true;
            s_saver_bright = rec.saver_bright;
            s_saver_connected = rec.saver_connected;
            s_saver_speed = rec.saver_speed;
            pl_log(
                "persist: loaded saver extras bright=%u connected=%u speed=%u\r\n", (unsigned)rec.saver_bright, (unsigned)rec.saver_connected,
                (unsigned)rec.saver_speed
            );
        }
    }

    // --- Bead pico-link-8pp1.4 (S3), design `.planning/design/2026-09-24-
    // congestion-cushion.md` sec 4: load PL:S:1 (cushion policy) HERE too --
    // same "before the PL:M:0 marker check, unconditionally" placement as
    // PL:S:0 above, and for the same reason (neither a first-boot nor a
    // device-schema-mismatch early-return below may skip it). Self-
    // versioned independently of both PL_PERSIST_SCHEMA_VERSION AND
    // PL_PERSIST_SETTINGS_VERSION -- a bad length, wrong version or failed
    // CRC just leaves s_cushion_policy_loaded false (pl_persist_boot_
    // cushion_policy returns false, main.c falls back to the compiled-in
    // default, Low) -- this record is never deleted here even when
    // invalid, same reasoning as PL:S:0's own load.
    {
        pl_persist_cushion_policy_record_t rec;
        int rec_len = s_tlv_impl->get_tag(
            &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_CUSHION_POLICY), (uint8_t *)&rec, sizeof(rec)
        );
        if (rec_len != (int)sizeof(rec)) {
            pl_log("persist: no PL:S:1 cushion-policy record -- using default (Low)\r\n");
        } else if (rec.version != PL_PERSIST_CUSHION_POLICY_VERSION) {
            pl_log(
                "persist: PL:S:1 version mismatch (got %u, expected %u) -- using default (Low)\r\n", rec.version,
                PL_PERSIST_CUSHION_POLICY_VERSION
            );
        } else {
            uint16_t crc = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_cushion_policy_record_t, crc16));
            if (crc != rec.crc16) {
                pl_log("persist: PL:S:1 CRC mismatch (got 0x%04x, computed 0x%04x) -- using default (Low)\r\n", rec.crc16, crc);
            } else {
                s_cushion_policy_loaded = true;
                s_cushion_policy = rec.policy;
                pl_log("persist: loaded cushion policy=%u\r\n", (unsigned)rec.policy);
            }
        }
    }

    // --- Bead pico-link-d42g.3 (F3), design `.planning/design/2026-09-25-
    // adaptive-floor.md` sec 2: load PL:S:2 (Adaptive floor) HERE too --
    // same "before the PL:M:0 marker check, unconditionally" placement as
    // PL:S:0/PL:S:1 above, and for the same reason. Uses the shared
    // pl_persist_load_u8_setting helper -- a bad length, wrong version or
    // failed CRC just leaves s_abr_floor_loaded false
    // (pl_persist_boot_abr_floor returns false, main.c falls back to the
    // compiled-in default, 330 kbps); this record is never deleted here
    // even when invalid, same reasoning as PL:S:0/PL:S:1's own load.
    {
        uint8_t floor;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_ABR_FLOOR, PL_PERSIST_ABR_FLOOR_VERSION, "abr floor", &floor)) {
            s_abr_floor_loaded = true;
            s_abr_floor = floor;
        }
    }

    // --- Bead pico-link-24wp.23: load PL:S:4 (NOW PLAYING settings) the same
    // way as PL:S:2 above -- a bad record just leaves s_np_settings_loaded
    // false and core keeps its defaults. ---
    {
        uint8_t packed;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_NP_SETTINGS, PL_PERSIST_NP_SETTINGS_VERSION, "np settings", &packed)) {
            s_np_settings_loaded = true;
            s_np_settings = packed;
        }
        uint8_t percent;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_NP_VIEW_PERCENT, PL_PERSIST_NP_VIEW_PERCENT_VERSION, "np view percent", &percent)) {
            s_np_view_percent = percent;
        }
        uint8_t level_meter;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_NP_LEVEL_METER, PL_PERSIST_NP_LEVEL_METER_VERSION, "np level meter", &level_meter)) {
            s_np_level_meter = level_meter;
        }
        uint8_t status_bar;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_NP_STATUS_BAR, PL_PERSIST_NP_STATUS_BAR_VERSION, "np status bar", &status_bar)) {
            s_np_status_bar = status_bar;
        }
    }

    // --- Bead pico-link-3eic: load PL:S:5 (screen brightness), same way. ---
    {
        uint8_t percent;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_BRIGHTNESS, PL_PERSIST_BRIGHTNESS_VERSION, "brightness", &percent)) {
            s_brightness_loaded = true;
            s_brightness = percent;
        }
    }

    // --- Bead pico-link-0o7o: load PL:S:10 (audio warnings), same way. ---
    {
        uint8_t on;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_AUDIO_WARNINGS, PL_PERSIST_AUDIO_WARNINGS_VERSION, "audio warnings", &on)) {
            s_audio_warnings = on;
        }
    }

    // --- Bead pico-link-dag6.6: load PL:S:13 (hide USB audio), same way. ---
    {
        uint8_t on;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_USB_HIDE, PL_PERSIST_USB_HIDE_VERSION, "usb hide", &on)) {
            s_usb_hide = on == 1 ? 1 : 0;
        }
    }

    // --- Bead pico-link-l838.22.4: load PL:S:14 (phone control). Absent or unreadable = On. ---
    {
        uint8_t on;
        s_phone_control = 1;
        if (pl_persist_load_u8_setting(PL_PERSIST_INDEX_PHONE_CONTROL, PL_PERSIST_PHONE_CONTROL_VERSION, "phone control", &on)) {
            s_phone_control = on == 0 ? 0 : 1;
        }
    }

    // --- Bead pico-link-g40i.4: load PL:S:11 (button map), same way. ---
    {
        uint8_t rec[4];
        int len = s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BUTTON_MAP), rec, sizeof(rec));
        if (len == (int)sizeof(rec) && rec[0] == PL_PERSIST_BUTTON_MAP_VERSION) {
            memcpy(s_button_map, rec, sizeof(rec));
            pl_log("persist: loaded PL:S:11 button map=%u,%u,%u\r\n", rec[1], rec[2], rec[3]);
        } else {
            pl_log("persist: no PL:S:11 button map record -- using default\r\n");
        }
    }

    // --- Marker: distinguishes first-boot (tag absent) from a version we
    // understand vs. one we don't (design point 5) ---
    pl_persist_marker_t marker;
    int marker_len = s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_MARKER, 0), (uint8_t *)&marker, sizeof(marker));
    if (marker_len <= 0) {
        // No device records without a marker, but firmware before
        // pico-link-ujgd saved presets without writing one: load those, or
        // the next save overwrites them. Only schema 1 ever did that.
        pl_log("persist: no PL:M:0 marker -- no devices saved yet\r\n");
        s_boot_status = PL_PERSIST_STATUS_FIRST_BOOT;
        pl_persist_load_presets();
        if (s_preset_boot_status == PL_PERSIST_STATUS_LOADED && pl_persist_boot_preset_count() == 0) {
            s_preset_boot_status = PL_PERSIST_STATUS_FIRST_BOOT;
        }
        return;
    }
    if (marker_len != (int)sizeof(marker) || marker.schema_version != PL_PERSIST_SCHEMA_VERSION) {
        pl_log(
            "persist: PL:M:0 marker version mismatch (got %d byte(s), version=%u, expected %u) -- "
            "keeping every record, store is read-only until a firmware that knows it runs\r\n",
            marker_len, marker_len == (int)sizeof(marker) ? marker.schema_version : 0xFFu, PL_PERSIST_SCHEMA_VERSION
        );
        s_store_frozen = true;
        s_boot_status = PL_PERSIST_STATUS_VERSION_MISMATCH;
        s_preset_boot_status = PL_PERSIST_STATUS_VERSION_MISMATCH;
        return;
    }

    // --- Device records: loop every slot, CRC-verified independently, drop
    // only the bad ones (design section 6's per-record isolation -- one
    // corrupt slot must not affect the others). Bead pico-link-4vb.6 (T1):
    // widened from slot 0 only to all PL_PERSIST_DEVICE_SLOTS slots.
    // PL_PERSIST_SCHEMA_VERSION stays 1, so an old single-slot store's slot 0
    // record loads here exactly as it always did -- slots 1..7 simply read
    // back "absent" (rec_len != sizeof(rec)), same as a slot that was never
    // written.
    bool any_loaded = false;
    bool any_corrupt = false;
    uint32_t max_mru_seq = 0;
    for (uint8_t slot = 0; slot < PL_PERSIST_DEVICE_SLOTS; slot++) {
        pl_persist_device_record_t rec;
        int rec_len = s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, slot), (uint8_t *)&rec, sizeof(rec));
        if (rec_len != (int)sizeof(rec)) {
            // Slot never written -- not an error, just unoccupied.
            continue;
        }
        uint16_t crc = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_device_record_t, crc16));
        if (crc != rec.crc16) {
            pl_log(
                "persist: device record CRC mismatch in slot %u (got 0x%04x, computed 0x%04x) -- dropping this "
                "record only\r\n",
                slot, rec.crc16, crc
            );
            s_tlv_impl->delete_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, slot));
            any_corrupt = true;
            continue;
        }

        // Bead pico-link-7n79: a second slot holding an address an earlier
        // slot already holds (seen on hardware 2026-12-08) is merged into the
        // earlier slot and deleted. The link key is keyed by address in
        // BTstack's DB, so it is untouched.
        int keep = pl_persist_find_slot_for_addr(rec.addr);
        if (keep >= 0) {
            pl_persist_merge_duplicate_slot((uint8_t)keep, slot, &rec);
            any_loaded = true;
            if (s_slots[keep].mru_seq > max_mru_seq) {
                max_mru_seq = s_slots[keep].mru_seq;
            }
            continue;
        }

        // Design finding 1.4: populate the live slot mirror directly, not a
        // separate boot-only snapshot -- see s_slots's doc comment above.
        pl_persist_slot_t *sl = &s_slots[slot];
        sl->occupied = true;
        memcpy(sl->addr, rec.addr, 6);
        memcpy(sl->name, rec.name, sizeof(sl->name));
        sl->name_len = rec.name_len;
        sl->mru_seq = rec.mru_seq;
        sl->codec_id = rec.codec_id;
        sl->ldac_quality = rec.ldac_quality;
        sl->preset_id = rec.preset_id;
        sl->ldac_seen = (rec.flags & PL_PERSIST_DEVICE_FLAG_LDAC_SEEN) != 0;
        sl->ldac_96k = (rec.flags & PL_PERSIST_DEVICE_FLAG_LDAC_96K_SEEN) != 0;
        sl->codecs = rec.flags & PL_PERSIST_DEVICE_FLAG_CODECS;
        any_loaded = true;
        if (rec.mru_seq > max_mru_seq) {
            max_mru_seq = rec.mru_seq;
        }
        pl_log(
            "persist: loaded device slot=%u %02x:%02x:%02x:%02x:%02x:%02x (mru_seq=%lu, name_len=%u, codec_id=%u, "
            "ldac_quality=%u, preset_id=%u)\r\n",
            slot, rec.addr[0], rec.addr[1], rec.addr[2], rec.addr[3], rec.addr[4], rec.addr[5], (unsigned long)rec.mru_seq, rec.name_len,
            rec.codec_id, rec.ldac_quality, rec.preset_id
        );
    }

    s_next_mru_seq = max_mru_seq + 1;
    s_boot_status = any_corrupt ? PL_PERSIST_STATUS_RECORD_CORRUPT : PL_PERSIST_STATUS_LOADED;
    if (!any_loaded) {
        pl_log("persist: marker present but no device records -- valid store, no device yet\r\n");
    }

    pl_persist_load_presets();
}

// --- Bead pico-link-53wk.2: PL:S:12 (USB audio class) -----------------------

static bool pl_persist_tag_present(uint8_t kind, uint8_t index) {
    uint8_t probe;
    return s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(kind, index), &probe, sizeof(probe)) > 0;
}

// Migration rule input (design sec 5): does the store show a prior install?
// PL:S:12 itself is excluded -- this decides what an ABSENT one means.
static bool pl_persist_store_is_existing(void) {
    if (pl_persist_tag_present(PL_PERSIST_KIND_MARKER, 0)) {
        return true;
    }
    for (uint8_t i = 0; i < PL_PERSIST_INDEX_USB_CLASS; i++) {
        if (pl_persist_tag_present(PL_PERSIST_KIND_SETTINGS, i)) {
            return true;
        }
    }
    for (uint8_t i = 0; i < PL_PERSIST_DEVICE_SLOTS; i++) {
        if (pl_persist_tag_present(PL_PERSIST_KIND_DEVICE, i)) {
            return true;
        }
    }
    for (uint8_t i = 0; i < PL_PERSIST_PRESET_SLOTS; i++) {
        if (pl_persist_tag_present(PL_PERSIST_KIND_PRESET, i)) {
            return true;
        }
    }
    return false;
}

static bool pl_persist_usb_class_store(const pl_uc_state_t *st) {
    pl_persist_usb_class_record_t rec = {
        .version = PL_PERSIST_USB_CLASS_VERSION,
        .committed = st->committed,
        .trial = st->trial,
        .trial_attempts = st->trial_attempts,
        .last_result = st->last_result,
    };
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_usb_class_record_t, crc16));
    // 0 = stored; 2 = bank full or the write failed (btstack_tlv_flash_bank).
    int rc = s_tlv_impl->store_tag(
        &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_CLASS), (const uint8_t *)&rec, sizeof(rec)
    );
    if (rc != 0) {
        pl_log("persist: USB class record write FAILED rc=%d\r\n", rc);
    }
    return rc == 0;
}

static bool pl_persist_usb_hires_store(const pl_uh_state_t *st) {
    pl_persist_usb_hires_record_t rec = {
        .version = PL_PERSIST_USB_HIRES_VERSION,
        .on = st->on,
        .pending = st->pending,
    };
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_usb_hires_record_t, crc16));
    int rc = s_tlv_impl->store_tag(
        &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_HIRES), (const uint8_t *)&rec, sizeof(rec)
    );
    if (rc != 0) {
        pl_log("persist: USB hires record write FAILED rc=%d\r\n", rc);
    }
    return rc == 0;
}

uint8_t pl_persist_usb_class_boot(bool *trial_boot, bool crash_revert, bool *hires) {
    pl_uc_state_t stored = {0};
    pl_uc_rec_kind_t kind;
    // Larger than the record so a longer (newer) record shows as len > sizeof.
    union {
        pl_persist_usb_class_record_t rec;
        uint8_t raw[16];
    } u;
    memset(&u, 0, sizeof(u));
    int len = s_tlv_impl->get_tag(
        &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_CLASS), u.raw, sizeof(u.raw)
    );
    bool crc_ok = len >= (int)sizeof(u.rec) &&
                  pl_persist_crc16((const uint8_t *)&u.rec, offsetof(pl_persist_usb_class_record_t, crc16)) == u.rec.crc16;
    kind = pl_uc_classify(len, u.raw[0], crc_ok, (int)sizeof(u.rec), PL_PERSIST_USB_CLASS_VERSION);
    if (kind == PL_UC_REC_VALID) {
        stored = (pl_uc_state_t){.committed = u.rec.committed, .trial = u.rec.trial, .trial_attempts = u.rec.trial_attempts, .last_result = u.rec.last_result};
    }
    // PL:S:15, same discipline. Not even read in an image without the toggle.
    pl_uh_state_t stored15 = {0};
    pl_uc_rec_kind_t kind15 = PL_UC_REC_ABSENT;
#if PL_HIRES_USB
    {
        union {
            pl_persist_usb_hires_record_t rec;
            uint8_t raw[16];
        } h;
        memset(&h, 0, sizeof(h));
        int hlen = s_tlv_impl->get_tag(
            &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_HIRES), h.raw, sizeof(h.raw)
        );
        bool hcrc_ok = hlen >= (int)sizeof(h.rec) &&
                       pl_persist_crc16((const uint8_t *)&h.rec, offsetof(pl_persist_usb_hires_record_t, crc16)) == h.rec.crc16;
        kind15 = pl_uc_classify(hlen, h.raw[0], hcrc_ok, (int)sizeof(h.rec), PL_PERSIST_USB_HIRES_VERSION);
        if (kind15 == PL_UC_REC_VALID) {
            stored15 = (pl_uh_state_t){.on = h.rec.on, .pending = h.rec.pending};
        }
    }
#endif
    // The existing-install probe only matters when there is no usable record.
    // A corrupt or foreign record means a record was there: never move a working install.
    bool existing = kind == PL_UC_REC_INVALID || kind == PL_UC_REC_FOREIGN ||
                    (kind == PL_UC_REC_ABSENT && pl_persist_store_is_existing());
    pl_uc_boot_t b = pl_uc_boot_decide(kind, &stored, kind15, &stored15, existing, PL_USB_UAC_DEFAULT, crash_revert);
    bool write_failed = false;
    // PL:S:15 BEFORE PL:S:12; a failed PL:S:15 write skips PL:S:12 (a migration or a
    // revert must not land half-way: the next boot decides again from the old records).
    if (b.write15 && !pl_persist_usb_hires_store(&b.next15)) {
        write_failed = true;
    } else if (b.write12 && !pl_persist_usb_class_store(&b.next)) {
        write_failed = true;
    }
    if (write_failed) {
        pl_uc_boot_write_failed(&b);
    }
    s_uc_state = b.next;
    s_uh_state = b.next15;
    s_uh_boot_offered = b.use_hi;
    pl_log(
        "persist: USB class record=%s existing=%u -> use UAC%u hires=%u committed=%u trial=%u attempts=%u result=%u hires_on=%u pending=%u%s%s%s\r\n",
        kind == PL_UC_REC_VALID ? "valid" : (kind == PL_UC_REC_INVALID ? "invalid" : (kind == PL_UC_REC_FOREIGN ? "foreign" : "absent")),
        (unsigned)existing, (unsigned)b.use_class, (unsigned)b.use_hi, (unsigned)b.next.committed, (unsigned)b.next.trial,
        (unsigned)b.next.trial_attempts, (unsigned)b.next.last_result, (unsigned)b.next15.on, (unsigned)b.next15.pending,
        b.trial_boot ? " TRIAL" : "", (b.write12 || b.write15) ? (write_failed ? " (write FAILED)" : " (wrote)") : "",
        b.next.last_hi ? " (96 kHz reverted)" : ""
    );
    *trial_boot = b.trial_boot;
    if (hires != NULL) {
        *hires = b.use_hi;
    }
    return b.use_class;
}

void pl_persist_usb_class_state(pl_uc_state_t *out) {
    uint32_t irq_state = save_and_disable_interrupts();
    *out = s_uc_state;
    restore_interrupts(irq_state);
}

void pl_persist_usb_hires_state(pl_uh_state_t *out) {
    uint32_t irq_state = save_and_disable_interrupts();
    *out = s_uh_state;
    restore_interrupts(irq_state);
}

bool pl_persist_usb_class_commit(void) {
    uint32_t irq_state = save_and_disable_interrupts();
    pl_uh_state_t before = s_uh_state;
    bool changed = pl_uc_commit(&s_uc_state, &s_uh_state);
    if (changed) {
        s_uc_dirty = true;
        if (before.on != s_uh_state.on || before.pending != s_uh_state.pending) {
            s_uh_dirty = true;
        }
    }
    restore_interrupts(irq_state);
    return changed;
}

// A request stages BOTH records when the rider changed.
static bool pl_persist_usb_class_request_locked(bool (*apply)(pl_uc_state_t *, pl_uh_state_t *, uint32_t), uint32_t arg) {
    uint32_t irq_state = save_and_disable_interrupts();
    pl_uh_state_t before = s_uh_state;
    bool changed = apply(&s_uc_state, &s_uh_state, arg);
    if (changed) {
        s_uc_dirty = true;
        if (before.on != s_uh_state.on || before.pending != s_uh_state.pending) {
            s_uh_dirty = true;
        }
    }
    restore_interrupts(irq_state);
    return changed;
}

static bool pl_persist_apply_class(pl_uc_state_t *s, pl_uh_state_t *h, uint32_t cls) {
    return pl_uc_request_switch(s, h, (uint8_t)cls);
}

static bool pl_persist_apply_hires(pl_uc_state_t *s, pl_uh_state_t *h, uint32_t on) {
    return pl_uc_request_hires(s, h, on != 0u);
}

bool pl_persist_usb_class_switch(uint8_t cls) {
    return pl_persist_usb_class_request_locked(pl_persist_apply_class, cls);
}

bool pl_persist_usb_hires_switch(bool on) {
    return pl_persist_usb_class_request_locked(pl_persist_apply_hires, on ? 1u : 0u);
}

bool pl_persist_usb_class_ack_result(void) {
    uint32_t irq_state = save_and_disable_interrupts();
    bool changed = pl_uc_ack_result(&s_uc_state);
    if (changed) {
        s_uc_dirty = true;
    }
    restore_interrupts(irq_state);
    return changed;
}

bool pl_persist_usb_class_flushed(void) {
    return !s_uc_dirty && !s_uh_dirty && !s_uc_write_enqueued;
}

void pl_persist_execute_pending_usb_class_write(void) {
    pl_uc_state_t snap;
    pl_uh_state_t snap15;
    uint32_t irq_state = save_and_disable_interrupts();
    snap = s_uc_state;
    snap15 = s_uh_state;
    bool dirty = s_uc_dirty;
    bool dirty15 = s_uh_dirty;
    s_uc_dirty = false;
    s_uh_dirty = false;
    restore_interrupts(irq_state);
    // PL:S:15 BEFORE PL:S:12: a power cut between leaves PL:S:12 still showing the
    // trial, so the next boot repeats an already-applied step (usb_class_logic.h).
    // A failed PL:S:15 write skips PL:S:12 and leaves both dirty for the next flush.
    bool ok15 = true;
    if (dirty15) {
        ok15 = pl_persist_usb_hires_store(&snap15);
    }
    // A failed PL:S:15 write also skips PL:S:12 (logged by the store): flash keeps
    // showing the old state, so the next boot decides again from it.
    if (dirty && ok15) {
        pl_persist_usb_class_store(&snap);
        pl_log(
            "persist: wrote USB class committed=%u trial=%u attempts=%u result=%u hires_on=%u pending=%u\r\n", (unsigned)snap.committed,
            (unsigned)snap.trial, (unsigned)snap.trial_attempts, (unsigned)snap.last_result, (unsigned)snap15.on, (unsigned)snap15.pending
        );
    }
    s_uc_write_enqueued = false;
}

bool pl_persist_usb_hires_boot_offered(void) {
    return s_uh_boot_offered;
}

pl_persist_status_t pl_persist_boot_status(void) {
    return s_boot_status;
}

// Design finding 1.4: computed live from s_slots rather than a fixed
// boot-time count -- these two functions are called exactly once, at boot,
// before pl_persist_service() or any write can run, so the live-vs-snapshot
// distinction doesn't change their observed behaviour; iterating the same
// PL_PERSIST_DEVICE_SLOTS-sized array in slot order, counting/indexing only
// occupied entries, reproduces the old s_boot_devices ordering exactly.
uint8_t pl_persist_boot_device_count(void) {
    uint8_t count = 0;
    for (uint8_t i = 0; i < PL_PERSIST_DEVICE_SLOTS; i++) {
        if (s_slots[i].occupied) {
            count++;
        }
    }
    return count;
}

void pl_persist_boot_device_at(uint8_t index, uint8_t out_addr[6], uint8_t out_name[32], uint8_t *out_name_len, uint32_t *out_mru_seq, uint8_t *out_ldac_quality, uint16_t *out_preset_id, bool *out_ldac_seen) {
    uint8_t seen = 0;
    for (uint8_t i = 0; i < PL_PERSIST_DEVICE_SLOTS; i++) {
        if (!s_slots[i].occupied) {
            continue;
        }
        if (seen == index) {
            memcpy(out_addr, s_slots[i].addr, 6);
            memcpy(out_name, s_slots[i].name, 32);
            *out_name_len = s_slots[i].name_len;
            *out_mru_seq = s_slots[i].mru_seq;
            *out_ldac_quality = s_slots[i].ldac_quality;
            *out_preset_id = s_slots[i].preset_id;
            *out_ldac_seen = s_slots[i].ldac_seen;
            return;
        }
        seen++;
    }
    memset(out_addr, 0, 6);
    memset(out_name, 0, 32);
    *out_name_len = 0;
    *out_mru_seq = 0;
    *out_ldac_quality = 0;
    *out_preset_id = 0;
    *out_ldac_seen = false;
}

// Bead pico-link-ryw.6, design sec 2.2: same "computed live from the slot
// mirror, called once at boot before any write can run" contract as
// pl_persist_boot_device_count above, just for the preset store.
uint8_t pl_persist_boot_preset_count(void) {
    uint8_t count = 0;
    for (uint8_t i = 0; i < PL_PERSIST_PRESET_SLOTS; i++) {
        if (s_preset_slots[i].occupied) {
            count++;
        }
    }
    return count;
}

// Bead pico-link-ryw.6, design sec 2.2: same "seen == index" walk as
// pl_persist_boot_device_at above.
void pl_persist_boot_preset_at(uint8_t index, uint16_t *out_id, uint8_t *out_blob_len, uint8_t out_blob[PL_PERSIST_PRESET_BLOB_LEN]) {
    uint8_t seen = 0;
    for (uint8_t i = 0; i < PL_PERSIST_PRESET_SLOTS; i++) {
        if (!s_preset_slots[i].occupied) {
            continue;
        }
        if (seen == index) {
            *out_id = s_preset_slots[i].id;
            *out_blob_len = s_preset_slots[i].blob_len;
            memcpy(out_blob, s_preset_slots[i].blob, PL_PERSIST_PRESET_BLOB_LEN);
            return;
        }
        seen++;
    }
    *out_id = 0;
    *out_blob_len = 0;
    memset(out_blob, 0, PL_PERSIST_PRESET_BLOB_LEN);
}

pl_persist_status_t pl_persist_preset_boot_status(void) {
    return s_preset_boot_status;
}

// Code-review finding (bd-pico-link-cz0.6, 2026-09-01, CONFIRMED): this
// function is called from thread context (bt.c's PERSIST_DEVICE handler). The
// staging state it writes
// (s_pending/s_pending_addr/s_pending_since_us/s_write_enqueued) is plain,
// non-atomic memory with no lock of its own. On this single core, disabling
// interrupts for the body is sufficient mutual exclusion between the two
// contexts -- it makes the async_context caller unable to preempt a
// thread-context write in progress (and vice versa: the write itself can't
// be re-entered), closing the torn-MAC-address write. Same short-critical-
// section idiom as bt.c's pl_bt_pending_push (bt.c:613) -- kept deliberately
// tiny (plain memory writes only, no flash access) per that idiom.
void pl_persist_request_save_device(const uint8_t addr[6], const uint8_t *name, uint8_t name_len) {
    uint32_t irq_state = save_and_disable_interrupts();
    if (!s_pending || memcmp(s_pending_addr, addr, 6) != 0) {
        s_pending_ldac_seen = false;
        s_pending_name_len = 0;
    }
    memcpy(s_pending_addr, addr, 6);
    if (name != NULL && name_len > 0) {
        uint8_t copy_len = name_len > (uint8_t)sizeof(s_pending_name) ? (uint8_t)sizeof(s_pending_name) : name_len;
        memcpy(s_pending_name, name, copy_len);
        s_pending_name_len = copy_len;
    }
    s_pending = true;
    s_pending_since_us = time_us_64();
    // Code-review finding 1: a freshly staged save supersedes whatever the
    // heartbeat may already be about to write for a STALE prior request
    // (e.g. a quick reconnect-to-a-different-device churn) -- the enqueued
    // flag only gates against re-enqueueing the SAME request repeatedly,
    // not against a genuinely new one.
    s_write_enqueued = false;
    restore_interrupts(irq_state);
    pl_log(
        "persist: staged save for %02x:%02x:%02x:%02x:%02x:%02x\r\n", addr[0], addr[1], addr[2], addr[3], addr[4], addr[5]
    );
}

// Code-review finding 1 (2026-09-01, on bd-pico-link-cz0.6, CONFIRMED
// critical): persist.c and BTstack share ONE btstack_tlv_flash_bank
// instance with NO locking of its own
// (btstack_tlv_flash_bank_store_tag/get_tag/delete_tag are a multi-step
// sequence over plain, non-atomic struct fields -- check space, maybe
// migrate, write value, write header, delete old entries, THEN mutate
// self->write_offset). BTstack writes link keys into that SAME instance
// synchronously from inside its own HCI event dispatch (hci.c's
// put_link_key), which runs on the cyw43/BTstack background
// async_context -- a real low-priority hardware IRQ, not a cooperative
// poll. A THREAD-CONTEXT TLV call preempted mid-sequence by that IRQ (or
// vice versa) corrupts write_offset and the bank bookkeeping.
//
// FIX: every actual flash write in this file goes through this one static
// helper, and every caller of it is on the SAME async_context BTstack's own
// put_link_key runs on -- never thread context. That queue
// (async_context_threadsafe_background) serializes every callback
// registered on it to completion before starting the next, so once both
// sides run through it, they cannot preempt each other -- the race is
// closed by construction, not by a lock. Two callers, both IRQ/async_context:
// pl_persist_execute_pending_write() (bt.c's pending-queue drain, the
// pico-link-ouw idiom, for LOW-VALUE deferred writes -- volume/codec/MRU
// bumps) and pl_persist_save_device_now() (a2dp.c's STREAM_ESTABLISHED
// handler, called directly and synchronously -- see that function's own
// doc comment for why a queue+wait round-trip isn't needed there).
// Finds which slot currently holds `addr`, if any -- returns the slot index
// or -1. Consults the in-RAM `s_slots` mirror, not flash (see its doc
// comment).
static int pl_persist_find_slot_for_addr(const uint8_t addr[6]) {
    for (uint8_t i = 0; i < PL_PERSIST_DEVICE_SLOTS; i++) {
        if (s_slots[i].occupied && memcmp(s_slots[i].addr, addr, 6) == 0) {
            return (int)i;
        }
    }
    return -1;
}

// Bead pico-link-7n79: boot-time merge of a duplicate device record `dup`
// (flash slot `dup_slot`) into the earlier slot `keep` that already holds the
// same address. The record with the higher mru_seq wins each field, falling
// back to the other's value when the winner's is unset (zero / empty name);
// flags are OR-ed. The merged record is rewritten to `keep` and the duplicate
// tag deleted. Only called from pl_persist_init, after the schema check.
static void pl_persist_merge_duplicate_slot(uint8_t keep, uint8_t dup_slot, const pl_persist_device_record_t *dup) {
    pl_persist_device_record_t a; // the kept slot's current flash record
    memset(&a, 0, sizeof(a));
    (void)s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, keep), (uint8_t *)&a, sizeof(a));
    const pl_persist_device_record_t *win = dup->mru_seq > a.mru_seq ? dup : &a;
    const pl_persist_device_record_t *lose = win == dup ? &a : dup;

    pl_persist_device_record_t m = *win;
    if (m.name_len == 0) {
        memcpy(m.name, lose->name, sizeof(m.name));
        m.name_len = lose->name_len;
    }
    if (m.codec_id == 0) {
        m.codec_id = lose->codec_id;
    }
    if (m.ldac_quality == 0) {
        m.ldac_quality = lose->ldac_quality;
    }
    if (m.volume == 0) {
        m.volume = lose->volume;
    }
    if (m.preset_id == 0) {
        m.preset_id = lose->preset_id;
    }
    m.flags = (uint8_t)(a.flags | dup->flags);
    m.crc16 = pl_persist_crc16((const uint8_t *)&m, offsetof(pl_persist_device_record_t, crc16));

    s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, keep), (const uint8_t *)&m, sizeof(m));
    s_tlv_impl->delete_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, dup_slot));

    pl_persist_slot_t *sl = &s_slots[keep];
    memcpy(sl->name, m.name, sizeof(sl->name));
    sl->name_len = m.name_len;
    sl->mru_seq = m.mru_seq;
    sl->codec_id = m.codec_id;
    sl->ldac_quality = m.ldac_quality;
    sl->preset_id = m.preset_id;
    sl->ldac_seen = (m.flags & PL_PERSIST_DEVICE_FLAG_LDAC_SEEN) != 0;
    sl->ldac_96k = (m.flags & PL_PERSIST_DEVICE_FLAG_LDAC_96K_SEEN) != 0;
    sl->codecs = m.flags & PL_PERSIST_DEVICE_FLAG_CODECS;
    pl_log(
        "persist: merged duplicate slot %u into slot %u for %02x:%02x:%02x:%02x:%02x:%02x\r\n", dup_slot, keep, m.addr[0], m.addr[1],
        m.addr[2], m.addr[3], m.addr[4], m.addr[5]
    );
}

// Finds the first unoccupied slot, or -1 if every slot is in use. Bead
// pico-link-4vb.6 (T1) / design section 6: NO eviction -- this is the only
// fallback pl_persist_do_write tries after a same-address match fails; if
// this also returns -1, the write is refused outright
// (PL_PERSIST_WRITE_STORE_FULL).
static int pl_persist_find_free_slot(void) {
    for (uint8_t i = 0; i < PL_PERSIST_DEVICE_SLOTS; i++) {
        if (!s_slots[i].occupied) {
            return (int)i;
        }
    }
    return -1;
}

// Design finding 1.3 (.planning/design/2026-09-02-device-page-seam.md sec
// 1.3, bead pico-link-ay0.1), generalized by bead pico-link-ryw.6 from a
// single `set_codec_settings` bool to a real field mask (design
// `.planning/design/2026-09-25-dsp-effects-stage.md` sec 2.3): what a
// particular RMW call carries and how it should behave, so
// pl_persist_do_write (pairing/reconnect writes) and the field-masked
// device-settings write below (codec pin / LDAC quality pick / preset
// assignment) share ONE read-modify-write core (pl_persist_rmw below)
// instead of forking the RMW logic -- two independently written RMW paths
// over the same on-flash struct is exactly how a CRC-checked store starts
// producing "corruption" nobody can reproduce.
typedef struct {
    // NULL (or non-NULL with name_len == 0) => leave rec.name/rec.name_len
    // exactly as already on record (or zeroed, for a brand-new slot) -- the
    // same RMW convention pl_persist_do_write always used.
    const uint8_t *name;
    uint8_t name_len;
    // An OR of PL_PERSIST_DEVICE_FIELD_* (persist.h) -- only the masked-in
    // fields of codec_id/ldac_quality/preset_id below overwrite the
    // existing record; every other field rides through untouched. A
    // pairing write (pl_persist_do_write) always passes 0 here -- Tier 2
    // settings are never pairing facts.
    uint8_t field_mask;
    uint8_t codec_id;
    uint8_t ldac_quality;
    uint16_t preset_id;
    // Design finding 1.3: a settings write ("I pinned a codec", "I assigned
    // a preset") is NOT "I used this device" -- only a pairing/reconnect
    // write bumps mru_seq. Bumping on a settings write would make a
    // pinned-but-unconnected device the boot auto-reconnect target
    // (core::paired.iter().max_by_key(|d| d.mru_seq)).
    bool bump_mru;
    // true sets PL_PERSIST_DEVICE_FLAG_LDAC_SEEN; false leaves it as read.
    bool ldac_seen;
    // true (pl_persist_do_write): the original find-existing-slot else
    // first-free-slot else refuse policy (design section 6, NO eviction).
    // false (the field-masked device-settings write): never claim a fresh
    // slot -- refuse (return false from pl_persist_rmw, writing nothing) if
    // no existing slot holds the target address.
    bool allow_create_slot;
} pl_persist_rmw_fields_t;

// THE shared read-modify-write core (design finding 1.3) -- every actual
// flash write to a device record funnels through here. Previously this was
// pl_persist_do_write's own body (bead pico-link-4vb.6, T1's fix for the
// original construct-from-scratch bug that silently zeroed every
// unpopulated field on each save): if the target slot already holds a
// valid record, start from IT, not a zeroed one, and only overwrite the
// fields `fields` actually carries.
//
// Returns false, writing nothing, if `fields->allow_create_slot` is false
// and no slot currently holds `addr` (pl_persist_write_device_settings's
// "refuses to create a slot" contract) -- `*out_result` is left untouched
// in that case. Returns true otherwise, with `*out_result` set to
// PL_PERSIST_WRITE_OK or PL_PERSIST_WRITE_STORE_FULL (STORE_FULL only
// reachable when allow_create_slot is true and pl_persist_find_free_slot
// also fails -- structurally unreachable when allow_create_slot is false,
// since that path never calls find_free_slot at all).
//
// # Calling contract
//
// Same as pl_persist_do_write's / this file's module doc (Reentrancy
// section): cyw43/BTstack background async_context ONLY.
static bool pl_persist_rmw(const uint8_t addr[6], const pl_persist_rmw_fields_t *fields, pl_persist_write_result_t *out_result) {
    if (s_store_frozen) {
        pl_log("persist: store has an unknown schema -- not writing device record\r\n");
        return false;
    }
    int slot = pl_persist_find_slot_for_addr(addr);
    if (slot < 0) {
        if (!fields->allow_create_slot) {
            return false;
        }
        slot = pl_persist_find_free_slot();
    }
    if (slot < 0) {
        pl_log(
            "persist: store full (%u/%u slots used) -- refusing to write %02x:%02x:%02x:%02x:%02x:%02x, no "
            "eviction\r\n",
            (unsigned)PL_PERSIST_DEVICE_SLOTS, (unsigned)PL_PERSIST_DEVICE_SLOTS, addr[0], addr[1], addr[2], addr[3], addr[4], addr[5]
        );
        // Bead pico-link-4vb.7 (T3): S18 -- "must never silently evict", so
        // the UI must hear about a refused write too.
        pl_bt_push_paired_store_full();
        *out_result = PL_PERSIST_WRITE_STORE_FULL;
        return true;
    }

    pl_persist_store_marker();

    // Read-modify-write: start from the slot's existing record if it has
    // one and it's valid; otherwise (brand new slot, or a corrupt existing
    // record we're about to overwrite anyway) start from zeroed fields.
    pl_persist_device_record_t rec;
    memset(&rec, 0, sizeof(rec));
    int existing_len = s_tlv_impl->get_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, (uint8_t)slot), (uint8_t *)&rec, sizeof(rec));
    if (existing_len == (int)sizeof(rec)) {
        uint16_t existing_crc = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_device_record_t, crc16));
        if (existing_crc != rec.crc16) {
            // Corrupt existing record in this slot -- don't propagate
            // garbage fields forward, start clean instead.
            memset(&rec, 0, sizeof(rec));
        }
    } else {
        memset(&rec, 0, sizeof(rec));
    }

    memcpy(rec.addr, addr, 6);
    if (fields->name != NULL && fields->name_len > 0) {
        uint8_t copy_len = fields->name_len > (uint8_t)sizeof(rec.name) ? (uint8_t)sizeof(rec.name) : fields->name_len;
        memcpy(rec.name, fields->name, copy_len);
        if (copy_len < (uint8_t)sizeof(rec.name)) {
            memset(rec.name + copy_len, 0, sizeof(rec.name) - copy_len);
        }
        rec.name_len = copy_len;
    }
    // else: leave rec.name/rec.name_len exactly as read (or zeroed, for a
    // brand new slot) -- this call has no name to contribute.

    if (fields->field_mask & PL_PERSIST_DEVICE_FIELD_CODEC_ID) {
        rec.codec_id = fields->codec_id;
    }
    if (fields->field_mask & PL_PERSIST_DEVICE_FIELD_LDAC_QUALITY) {
        rec.ldac_quality = fields->ldac_quality;
    }
    if (fields->field_mask & PL_PERSIST_DEVICE_FIELD_PRESET_ID) {
        rec.preset_id = fields->preset_id;
    }
    // Every field NOT in fields->field_mask rides through exactly as read
    // -- a pairing write (field_mask == 0) must not clobber a previously
    // pinned preference or preset assignment, and an AssignPreset write
    // must not clobber a previously pinned codec/quality, etc.

    if (fields->bump_mru) {
        rec.mru_seq = s_next_mru_seq++;
    }
    // else: leave rec.mru_seq exactly as read -- design finding 1.3, a
    // settings write is not a use.

    if (fields->ldac_seen) {
        rec.flags |= PL_PERSIST_DEVICE_FLAG_LDAC_SEEN;
        if (s_noted_96k && memcmp(s_noted_96k_addr, addr, 6) == 0) {
            rec.flags |= PL_PERSIST_DEVICE_FLAG_LDAC_96K_SEEN;
        }
    }
    s_noted_96k = false;
    const pl_persist_noted_codecs_t *noted = pl_persist_noted_find(addr);
    if (noted != NULL) {
        rec.flags = (uint8_t)((rec.flags & ~PL_PERSIST_DEVICE_FLAG_CODECS) | noted->codecs);
    }
    // volume: untouched -- no caller populates it yet (Tier 2, design
    // section 2 point 5). Rides through RMW unchanged.
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_device_record_t, crc16));

    s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, (uint8_t)slot), (const uint8_t *)&rec, sizeof(rec));

    // Design finding 1.4: this mirror IS the live source of truth for
    // pl_persist_get_device_settings and boot-snapshot reads now, not just
    // a slot-occupancy cache -- update it fully from what was actually
    // written, in the same async_context call that performed the write, so
    // a pin set now is visible immediately, not after the next power cycle.
    pl_persist_slot_t *sl = &s_slots[(uint8_t)slot];
    sl->occupied = true;
    memcpy(sl->addr, rec.addr, 6);
    memcpy(sl->name, rec.name, sizeof(sl->name));
    sl->name_len = rec.name_len;
    sl->mru_seq = rec.mru_seq;
    sl->codec_id = rec.codec_id;
    sl->ldac_quality = rec.ldac_quality;
    sl->preset_id = rec.preset_id;
    sl->ldac_seen = (rec.flags & PL_PERSIST_DEVICE_FLAG_LDAC_SEEN) != 0;
    sl->ldac_96k = (rec.flags & PL_PERSIST_DEVICE_FLAG_LDAC_96K_SEEN) != 0;
    sl->codecs = rec.flags & PL_PERSIST_DEVICE_FLAG_CODECS;

    s_last_write_us = time_us_64();
    s_have_last_write = true;
    pl_log(
        "persist: wrote device record slot=%d %02x:%02x:%02x:%02x:%02x:%02x (mru_seq=%lu, name_len=%u, codec_id=%u, "
        "ldac_quality=%u, preset_id=%u, flags=0x%02x)\r\n",
        slot, rec.addr[0], rec.addr[1], rec.addr[2], rec.addr[3], rec.addr[4], rec.addr[5], (unsigned long)rec.mru_seq, rec.name_len,
        rec.codec_id, rec.ldac_quality, rec.preset_id, rec.flags
    );
    // Bead pico-link-4vb.7 (T3), widened by pico-link-ryw.6: echo the write
    // that actually landed -- design section 3's single-writer rule ("no
    // echo means no row") means this is the ONLY place
    // PlEventTag::PairedDeviceUpserted is pushed for a save
    // (pl_persist_do_write and the field-masked device-settings write both
    // funnel through this one function).
    pl_bt_push_paired_device_upserted(rec.addr, rec.name, rec.name_len, rec.mru_seq, rec.ldac_quality, rec.preset_id, sl->ldac_seen);
    *out_result = PL_PERSIST_WRITE_OK;
    return true;
}

// Bead pico-link-4vb.6 (T1), now a thin wrapper over the shared RMW core
// (pl_persist_rmw, design finding 1.3): pairing/reconnect writes always
// bump mru_seq and may claim a fresh slot (design section 6: match by
// `addr` against an existing slot, else the first free slot, else NO
// EVICTION -- refuse and return PL_PERSIST_WRITE_STORE_FULL). Never touches
// codec_id/ldac_quality -- those are Tier 2 settings, written only via
// pl_persist_write_device_settings.
//
// `name`/`name_len` are NULL/0 from most call sites -- `name_len == 0`
// means "this caller has no name to contribute, leave whatever is already
// stored" (pl_persist_save_device_now supplies a real name from bt.c's
// in-flight connect-target cache).
static pl_persist_write_result_t pl_persist_do_write(const uint8_t addr[6], const uint8_t *name, uint8_t name_len, bool ldac_seen) {
    pl_persist_rmw_fields_t fields = {
        .name = name,
        .name_len = name_len,
        .field_mask = 0,
        .codec_id = 0,
        .ldac_quality = 0,
        .preset_id = 0,
        .bump_mru = true,
        .ldac_seen = ldac_seen,
        .allow_create_slot = true,
    };
    pl_persist_write_result_t result = PL_PERSIST_WRITE_OK;
    // allow_create_slot=true means pl_persist_rmw always attempts a write
    // (finds-or-creates a slot, or reports STORE_FULL) -- it can only
    // return false when allow_create_slot is false, which never applies
    // here.
    (void)pl_persist_rmw(addr, &fields, &result);
    return result;
}

// Bead pico-link-ryw.6: the field-masked write itself, `static` now --
// nothing outside persist.c ever calls this directly; every caller goes
// through pl_persist_request_device_settings/pl_persist_execute_pending_
// device_settings_write below. See persist.h's doc comment on
// pl_persist_request_device_settings for the full contract.
static bool pl_persist_write_device_settings(const uint8_t addr[6], uint8_t field_mask, uint8_t codec_id, uint8_t ldac_quality, uint16_t preset_id) {
    pl_persist_rmw_fields_t fields = {
        .name = NULL,
        .name_len = 0,
        .field_mask = field_mask,
        .codec_id = codec_id,
        .ldac_quality = ldac_quality,
        .preset_id = preset_id,
        .bump_mru = false,
        .ldac_seen = false,
        .allow_create_slot = false,
    };
    pl_persist_write_result_t result = PL_PERSIST_WRITE_OK;
    if (!pl_persist_rmw(addr, &fields, &result)) {
        pl_log(
            "persist: write_device_settings for %02x:%02x:%02x:%02x:%02x:%02x but no slot holds it -- refusing "
            "(the device page is only reachable for a remembered or connected device)\r\n",
            addr[0], addr[1], addr[2], addr[3], addr[4], addr[5]
        );
        return false;
    }
    // allow_create_slot=false means STORE_FULL is structurally unreachable
    // here (pl_persist_rmw only calls pl_persist_find_free_slot, the one
    // path that can fail full, when allow_create_slot is true) -- but
    // treat it as failure anyway rather than asserting, in case that
    // invariant is ever weakened.
    return result == PL_PERSIST_WRITE_OK;
}

void pl_persist_note_codecs(const uint8_t addr[6], uint8_t codecs) {
    uint8_t set = codecs & PL_PERSIST_DEVICE_FLAG_CODECS;
    if (set != 0) {
        pl_persist_noted_codecs_t *entry = (pl_persist_noted_codecs_t *)pl_persist_noted_find(addr);
        if (entry == NULL) {
            entry = &s_noted[s_noted_next];
            s_noted_next = (uint8_t)((s_noted_next + 1u) % PL_PERSIST_DEVICE_SLOTS);
            memcpy(entry->addr, addr, 6);
        }
        entry->codecs = set;
    }
    int slot = pl_persist_find_slot_for_addr(addr);
    if (slot >= 0 && set != 0 && s_slots[(uint8_t)slot].codecs != set) {
        s_slots[(uint8_t)slot].codecs = set;
        (void)pl_persist_repush_device(addr);
    }
}

void pl_persist_note_ldac_96k(const uint8_t addr[6]) {
    memcpy(s_noted_96k_addr, addr, 6);
    s_noted_96k = true;
}

bool pl_persist_get_ldac_96k(const uint8_t addr[6]) {
    int slot = pl_persist_find_slot_for_addr(addr);
    return slot >= 0 && s_slots[(uint8_t)slot].ldac_96k;
}

void pl_persist_get_codec_prefs(const uint8_t addr[6], uint8_t *out_codec_id, uint8_t *out_codecs) {
    int slot = pl_persist_find_slot_for_addr(addr);
    *out_codec_id = slot < 0 ? 0 : s_slots[(uint8_t)slot].codec_id;
    *out_codecs = slot < 0 ? 0 : s_slots[(uint8_t)slot].codecs;
}

bool pl_persist_get_device_settings(const uint8_t addr[6], uint8_t *out_codec_id, uint8_t *out_ldac_quality) {
    int slot = pl_persist_find_slot_for_addr(addr);
    if (slot < 0) {
        return false;
    }
    *out_codec_id = s_slots[(uint8_t)slot].codec_id;
    *out_ldac_quality = s_slots[(uint8_t)slot].ldac_quality;
    return true;
}

// Called EXCLUSIVELY from pl_bt_pending_service (bt.c), which itself only
// ever runs from pl_bt_wdt_heartbeat_handler -- see pl_persist_do_write's
// doc comment above for the full reentrancy rationale. Handles LOW-VALUE
// deferred writes (a staged save that missed the synchronous pairing-time
// path below, or a future volume/codec/MRU update) -- rate-limited and
// settle-gated by pl_persist_service(), thread context, which only decides
// WHEN this is due and enqueues the request; it never touches s_tlv_impl
// itself.
//
// # Safety / calling contract
//
// MUST be called only from bt.c's pending-queue drain (async_context/IRQ
// context). Calling this from thread context reintroduces exactly the race
// pl_persist_do_write's doc comment describes.
pl_persist_write_result_t pl_persist_execute_pending_write(void) {
    if (!s_pending) {
        s_write_enqueued = false;
        return PL_PERSIST_WRITE_OK;
    }
    if (pl_usb_audio_streaming() || pl_a2dp_streaming()) {
        // The gate could have flipped true again between
        // pl_persist_service() enqueueing this request and the heartbeat
        // draining it (up to ~100ms later) -- "NO flash write while
        // streaming, of any size" has no exception, so bail and leave the
        // request pending; pl_persist_service() will re-arm
        // s_write_enqueued the next time it sees a safe window (it does so
        // unconditionally on every call, see below).
        s_write_enqueued = false;
        return PL_PERSIST_WRITE_OK;
    }

    pl_persist_write_result_t result = pl_persist_do_write(
        s_pending_addr, s_pending_name_len > 0 ? s_pending_name : NULL, s_pending_name_len, s_pending_ldac_seen
    );

    s_pending = false;
    s_urgent = false;
    s_write_enqueued = false;
    return result;
}

// Andreas's ruling, 2026-09-01 (follow-up to code-review finding 1's fix):
// writing the device record is part of ESTABLISHING the connection, not a
// chore staged in RAM for a quiet window that may never come -- see
// persist.h's module doc for the full ordering rationale. Called directly
// and SYNCHRONOUSLY from a2dp.c's A2DP_SUBEVENT_STREAM_ESTABLISHED handler,
// BEFORE s_ctx.state flips to PL_A2DP_MEDIA_PRIMING -- i.e. before
// pl_a2dp_streaming() can become true for this connection, and before any
// audio has started flowing toward the headphones. A short delay before
// first sound (this write's ~9ms worst case) is invisible; a lost pairing
// costs a physical headphone factory reset (pico-link-7ur).
//
// No queue+wait round-trip needed to reach the required async_context: the
// caller (a2dp.c's own AVDTP/A2DP packet handler) is ALREADY running on the
// cyw43/BTstack background async_context -- the exact same serialized
// execution stream pl_persist_execute_pending_write's callers use and
// BTstack's own put_link_key runs on (see a2dp.c's own module doc: "another
// IRQ-context producer, same IRQ context bt.c's own HCI packet handler
// does"). So this function calling pl_persist_do_write directly is already
// mutually exclusive with put_link_key by construction -- deferring onto
// bt.c's pending queue and then busy-waiting for it to drain would cross a
// context boundary that does not need crossing, and would only add latency
// audio would still have to wait on.
//
// Written even while the USB host is streaming (bead pico-link-g40i.13). The
// old carve-out staged the record until the stream stopped; a host that keeps
// playing never stops it, so the pairing was lost at the next reboot or
// overwritten by the next connect (one staging slot). BTstack already writes
// the link key mid-stream in the same pairing, and the write is user-initiated:
// audio may skip.
//
// # Safety / calling contract
//
// MUST be called only from the cyw43/BTstack background async_context --
// today that means exclusively from a2dp.c's A2DP_SUBEVENT_STREAM_ESTABLISHED
// case. Calling this from thread context reintroduces the exact race
// code-review finding 1 closed.
pl_persist_write_result_t pl_persist_save_device_now(const uint8_t addr[6], bool ldac_negotiated) {
    // Bead pico-link-4vb.7 (T3): read the in-flight connect target's name
    // from bt.c's cache -- this is the whole reason a record could never
    // have a name before this bead: at the moment this function runs, C has
    // an address and (until now) nothing else. name_len == 0 (no cached
    // target matching this addr, or the debug-connect bypass which never
    // caches a name) means "leave whatever name is already on record" --
    // pl_persist_do_write's own RMW convention.
    uint8_t name[32];
    uint8_t name_len;
    pl_bt_get_connect_target_name(addr, name, &name_len);

    pl_log(
        "persist: writing device record synchronously at pairing time for %02x:%02x:%02x:%02x:%02x:%02x\r\n", addr[0],
        addr[1], addr[2], addr[3], addr[4], addr[5]
    );
    pl_persist_write_result_t result = pl_persist_do_write(addr, name_len > 0 ? name : NULL, name_len, ldac_negotiated);

    // The write attempt is now resolved (written, or refused as store-full)
    // -- clear any stale staged request for the same (or a different, e.g.
    // a fast device-switch) address so pl_persist_service() doesn't
    // redundantly re-enqueue it either way.
    s_pending = false;
    s_urgent = false;
    s_write_enqueued = false;
    return result;
}

// Bead pico-link-4vb.6 (T1). See persist.h's doc comment for the full
// contract (async_context-only, not yet wired into bt.c's pending queue --
// T3, deferred).
bool pl_persist_forget_device(const uint8_t addr[6]) {
    int slot = pl_persist_find_slot_for_addr(addr);
    if (slot < 0) {
        pl_log(
            "persist: forget requested for %02x:%02x:%02x:%02x:%02x:%02x but no slot holds it -- no-op\r\n", addr[0], addr[1], addr[2],
            addr[3], addr[4], addr[5]
        );
        return false;
    }

    s_tlv_impl->delete_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_DEVICE, (uint8_t)slot));
    // A save still staged for this device would recreate the record.
    if (s_pending && memcmp(s_pending_addr, addr, 6) == 0) {
        s_pending = false;
    }
    // Design finding 1.4: clear the whole live mirror entry, not just
    // occupied/addr -- a subsequent pl_persist_get_device_settings for this
    // address is already refused via `occupied`, but a fully-zeroed entry
    // avoids leaving stale codec_id/ldac_quality/name bytes sitting in RAM
    // for a slot that no longer represents any device.
    memset(&s_slots[(uint8_t)slot], 0, sizeof(s_slots[(uint8_t)slot]));

    // pico-link-1ohg: drop the noted codec set too, or a re-pair before a
    // fresh note_codecs would inherit the forgotten device's stale set.
    pl_persist_noted_codecs_t *noted = (pl_persist_noted_codecs_t *)pl_persist_noted_find(addr);
    if (noted != NULL) {
        memset(noted, 0, sizeof(*noted));
    }

    // S18: forgetting removes the link key too -- a PL:D record without its
    // key is a row that says "Paired" but can't connect without re-pairing.
    // Shares the same btstack_tlv_flash_bank instance as our own PL:* tags
    // (persist.h's module doc), so this MUST run on the same async_context
    // as every other write in this file -- see this function's calling
    // contract in persist.h.
    gap_drop_link_key_for_bd_addr((uint8_t *)addr);

    pl_log(
        "persist: forgot device slot=%d %02x:%02x:%02x:%02x:%02x:%02x (link key dropped too)\r\n", slot, addr[0], addr[1], addr[2], addr[3],
        addr[4], addr[5]
    );
    // Bead pico-link-4vb.7 (T3).
    pl_bt_push_paired_device_forgotten(addr);
    return true;
}

void pl_persist_service(void) {
    // Bead pico-link-7jol.5, extended by pico-link-ryw.6: services every
    // staging slot below independently -- they share no settle timer and
    // no enqueued flag, see s_device_settings_pending's doc comment for why
    // they're not merged.
    if (s_pending && !s_write_enqueued && !(pl_usb_audio_streaming() || pl_a2dp_streaming())) {
        bool due;
        if (s_urgent) {
            due = true;
        } else {
            uint64_t now_us = time_us_64();
            due = (now_us - s_pending_since_us >= PL_PERSIST_SETTLE_US) &&
                  (!s_have_last_write || (now_us - s_last_write_us >= PL_PERSIST_MIN_INTERVAL_US));
        }
        if (due) {
            // Code-review finding 1: no direct flash access here any more
            // -- only enqueues onto bt.c's existing pending-queue/
            // heartbeat mechanism (see pl_persist_execute_pending_write's
            // doc comment above for the full rationale). s_write_enqueued
            // guards against flooding that queue on every subsequent
            // superloop iteration before the heartbeat (up to 100ms
            // later) actually drains this request.
            //
            // Bead pico-link-j5su, review round 2: latch BEFORE the push,
            // not on its return value. pl_bt_pending_push re-enables
            // interrupts before it returns, and the drain
            // (pl_bt_pending_service) runs from IRQ/async_context and can
            // preempt right there -- if it drains and executes the entry
            // before push's return reaches us, execute_pending_write clears
            // the flag first, and THEN our post-latch assignment stomps it
            // back to true with nothing left in the queue to ever clear it
            // again (the exact wedge this bead was reopened for). Setting
            // the flag true up front closes that window: any drain that
            // runs during or after this push sees (and can correctly
            // clear) a flag that is already true. Only claw it back to
            // false if the push reports it dropped the entry (queue full)
            // -- a drop can't have raced the drain, since nothing was ever
            // queued for the drain to touch.
            s_write_enqueued = true;
            if (!pl_bt_enqueue_persist_write()) {
                s_write_enqueued = false;
            }
        }
    }
    if (s_device_settings_pending && !s_device_settings_write_enqueued) {
        // No settle/rate-limit window -- a manual pick is already the
        // debounced event (design sec 5: "applies live", the user pressed
        // A once); nothing to coalesce a burst of.
        //
        // Bead pico-link-xcmx, Andreas's ruling: unlike the general
        // pairing/link-key write above, this write is NOT gated behind
        // "not streaming". This is a user-initiated write -- the user just
        // pressed A on the quality picker, or a d-pad step in the
        // preset-assignment row -- and the checkmark's check-follows-echo
        // contract (design sec 5.1) means the echo, and therefore the UI
        // feedback, never arrives at all while gated, since the one moment
        // a user is guaranteed to be streaming is the moment they're
        // auditioning a pick by ear. Andreas: "just write. It's fine if
        // audio skips when I'm actively interacting with the device."
        // Background/periodic persistence (the write above, and
        // pl_persist_execute_pending_write) keeps the streaming gate.
        // Bead pico-link-j5su, review round 2: latch true before the push
        // and only claw back to false on a reported drop -- see the
        // pl_bt_enqueue_persist_write block above for the full rationale.
        s_device_settings_write_enqueued = true;
        if (!pl_bt_enqueue_device_settings_write()) {
            s_device_settings_write_enqueued = false;
        }
    }
    if (s_import_tail != s_import_head && !s_import_write_enqueued) {
        // Bead pico-link-vu67.7: a user-initiated restore -- no streaming
        // gate (audio may skip, accepted). One ring entry per drain; the
        // next superloop iteration re-enqueues for the next. Latch before
        // the push, same reasoning as the blocks above.
        s_import_write_enqueued = true;
        if (!pl_bt_enqueue_import_device_write()) {
            s_import_write_enqueued = false;
        }
    }
    if (s_preset_stage_len > 0 && !s_preset_op_write_enqueued) {
        // Bead pico-link-ryw.6, design sec 2.5 / Andreas's ryw.6 ruling:
        // "save immediately on every value change" -- same "no streaming
        // gate, user-initiated" treatment as the block above. Bead
        // pico-link-ryw.14: ONE shared flag/queue entry drains whichever
        // operation (save or delete) is oldest in the ordered table, same
        // "one entry in flight at a time" guard against flooding the
        // pending-action queue (capacity 8) the pre-ryw.14 two-flag version
        // had, now covering both operation kinds through a single flag
        // since they share one table.
        // Bead pico-link-j5su, review round 2: latch true before the push
        // and only claw back to false on a reported drop -- see the
        // pl_bt_enqueue_persist_write block above for the full rationale.
        // This is the block Ada flagged: the web companion makes
        // create/delete-preset traffic routine, which is exactly what
        // makes the pending-action queue (capacity 8) more likely to fill.
        s_preset_op_write_enqueued = true;
        if (!pl_bt_enqueue_save_preset_write()) {
            s_preset_op_write_enqueued = false;
        }
    }
    if (s_display_pending && !s_display_write_enqueued) {
        // Bead pico-link-qivj.5 (S11), design D11 (Andreas's xcmx ruling,
        // extended to this record): same "just write, no streaming gate"
        // treatment as the per-device-settings block above -- a Settings
        // row pick is a user-initiated write, not background persistence.
        // Bead pico-link-j5su, review round 2: latch true before the push
        // and only claw back to false on a reported drop -- see the
        // pl_bt_enqueue_persist_write block above for the full rationale.
        s_display_write_enqueued = true;
        if (!pl_bt_enqueue_display_settings_write()) {
            s_display_write_enqueued = false;
        }
    }
    if (s_cushion_pending && !s_cushion_write_enqueued) {
        // Bead pico-link-8pp1's design sec 4 / Andreas's 2026-09-24 ruling
        // (D11 precedent): no streaming re-check here, matching the
        // display-settings block above -- this is a user-initiated write
        // that is allowed to skip audio rather than silently delay.
        // Bead pico-link-j5su, review round 2: latch true before the push
        // and only claw back to false on a reported drop -- see the
        // pl_bt_enqueue_persist_write block above for the full rationale.
        s_cushion_write_enqueued = true;
        if (!pl_bt_enqueue_cushion_policy_write()) {
            s_cushion_write_enqueued = false;
        }
    }
    if (s_abr_floor_pending && !s_abr_floor_write_enqueued) {
        // Bead pico-link-d42g.3's design sec 2/4 (D11 precedent, same as
        // the cushion-policy block above): no streaming re-check here --
        // this is a user-initiated write that is allowed to skip audio
        // rather than silently delay.
        // Bead pico-link-j5su, review round 2: latch true before the push
        // and only claw back to false on a reported drop -- see the
        // pl_bt_enqueue_persist_write block above for the full rationale.
        s_abr_floor_write_enqueued = true;
        if (!pl_bt_enqueue_abr_floor_write()) {
            s_abr_floor_write_enqueued = false;
        }
    }
    if (s_np_settings_pending && !s_np_settings_write_enqueued) {
        // Bead pico-link-24wp.23: a user-initiated Settings write, same as
        // the abr-floor block above -- no streaming re-check, it may skip
        // audio rather than be deferred (Andreas: save at the moment of the
        // pick, a little delay is fine).
        s_np_settings_write_enqueued = true;
        if (!pl_bt_enqueue_np_settings_write()) {
            s_np_settings_write_enqueued = false;
        }
    }
    if (s_brightness_pending && !s_brightness_write_enqueued) {
        // Bead pico-link-3eic: user-initiated, same as the block above.
        s_brightness_write_enqueued = true;
        if (!pl_bt_enqueue_brightness_write()) {
            s_brightness_write_enqueued = false;
        }
    }
    if (s_audio_warnings_pending && !s_audio_warnings_write_enqueued) {
        // Bead pico-link-0o7o: user-initiated, same as the block above.
        s_audio_warnings_write_enqueued = true;
        if (!pl_bt_enqueue_audio_warnings_write()) {
            s_audio_warnings_write_enqueued = false;
        }
    }
    if (s_usb_hide_pending && !s_usb_hide_write_enqueued) {
        // Bead pico-link-dag6.6: user-initiated, same as the block above.
        s_usb_hide_write_enqueued = true;
        if (!pl_bt_enqueue_usb_hide_write()) {
            s_usb_hide_write_enqueued = false;
        }
    }
    if (s_phone_control_pending && !s_phone_control_write_enqueued) {
        // Bead pico-link-l838.22.4: user-initiated, same as the block above.
        s_phone_control_write_enqueued = true;
        if (!pl_bt_enqueue_phone_control_write()) {
            s_phone_control_write_enqueued = false;
        }
    }
    if (s_uc_dirty && !s_uc_write_enqueued) {
        // Bead pico-link-53wk.2: a class commit or a switch request -- user
        // initiated, no streaming gate, same as the blocks around it.
        s_uc_write_enqueued = true;
        if (!pl_bt_enqueue_usb_class_write()) {
            s_uc_write_enqueued = false;
        }
    }
    if (s_button_map_pending && !s_button_map_write_enqueued) {
        // Bead pico-link-g40i.4: user-initiated, same as the block above.
        s_button_map_write_enqueued = true;
        if (!pl_bt_enqueue_button_map_write()) {
            s_button_map_write_enqueued = false;
        }
    }
}

// Bead pico-link-ryw.6. See persist.h's doc comment on
// pl_persist_request_device_settings for the full field-mask/coalescing
// contract.
void pl_persist_request_device_settings(const uint8_t addr[6], uint8_t field_mask, uint8_t codec_id, uint8_t ldac_quality, uint16_t preset_id) {
    uint32_t irq_state = save_and_disable_interrupts();
    if (s_device_settings_pending && memcmp(s_device_settings_pending_addr, addr, 6) != 0) {
        // A not-yet-drained request for a DIFFERENT address is staged --
        // this call supersedes it entirely (same "freshest wins" policy
        // pl_persist_request_save_device already has for the pairing
        // slot), rather than mixing field masks/values across two devices.
        s_device_settings_pending_mask = 0;
    }
    memcpy(s_device_settings_pending_addr, addr, 6);
    if (field_mask & PL_PERSIST_DEVICE_FIELD_CODEC_ID) {
        s_device_settings_pending_codec_id = codec_id;
    }
    if (field_mask & PL_PERSIST_DEVICE_FIELD_LDAC_QUALITY) {
        s_device_settings_pending_ldac_quality = ldac_quality;
    }
    if (field_mask & PL_PERSIST_DEVICE_FIELD_PRESET_ID) {
        s_device_settings_pending_preset_id = preset_id;
    }
    // OR in, don't overwrite: a field this call didn't touch but an
    // earlier, not-yet-drained call (for the SAME address) already staged
    // stays staged -- see this function's doc comment in persist.h.
    s_device_settings_pending_mask |= field_mask;
    s_device_settings_pending = true;
    restore_interrupts(irq_state);
}

// Bead pico-link-ryw.6. See persist.h's doc comment.
void pl_persist_execute_pending_device_settings_write(void) {
    if (!s_device_settings_pending) {
        s_device_settings_write_enqueued = false;
        return;
    }
    // Bead pico-link-xcmx / ryw.6: no streaming re-check here, matching the
    // enqueue side above -- this is the user-initiated write Andreas ruled
    // should just go through, streaming or not.

    uint8_t addr[6];
    uint8_t field_mask;
    uint8_t codec_id;
    uint8_t ldac_quality;
    uint16_t preset_id;
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(addr, s_device_settings_pending_addr, 6);
    field_mask = s_device_settings_pending_mask;
    codec_id = s_device_settings_pending_codec_id;
    ldac_quality = s_device_settings_pending_ldac_quality;
    preset_id = s_device_settings_pending_preset_id;
    s_device_settings_pending = false;
    s_device_settings_pending_mask = 0;
    restore_interrupts(irq_state);

    // pl_persist_rmw (via pl_persist_write_device_settings) starts from the
    // EXISTING record and only applies field_mask's bits -- no pre-read
    // needed here to avoid clobbering an unmasked field, unlike the old
    // ldac_quality-only pair this replaces.
    pl_persist_write_device_settings(addr, field_mask, codec_id, ldac_quality, preset_id);
    s_device_settings_write_enqueued = false;
}

// Bead pico-link-vu67.7. See persist.h's doc comment.
void pl_persist_request_import_device(const uint8_t addr[6], const uint8_t *name, uint8_t name_len, uint8_t codec_id, uint8_t ldac_quality, uint16_t preset_id) {
    uint32_t irq_state = save_and_disable_interrupts();
    uint8_t head = s_import_head;
    uint8_t next = (uint8_t)((head + 1u) % PL_PERSIST_IMPORT_FIFO_LEN);
    if (next == s_import_tail) {
        restore_interrupts(irq_state);
        pl_log("persist: import ring full, dropped ImportDevice (core will report the missing echo)\r\n");
        return;
    }
    pl_persist_import_entry_t *e = &s_import_ring[head];
    memset(e, 0, sizeof(*e));
    memcpy(e->addr, addr, 6);
    if (name != NULL && name_len > 0) {
        e->name_len = name_len > (uint8_t)sizeof(e->name) ? (uint8_t)sizeof(e->name) : name_len;
        memcpy(e->name, name, e->name_len);
    }
    e->codec_id = codec_id;
    e->ldac_quality = ldac_quality;
    e->preset_id = preset_id;
    s_import_head = next;
    restore_interrupts(irq_state);
}

bool pl_persist_import_pending(void) {
    return s_import_tail != s_import_head;
}

// Bead pico-link-vu67.7. See persist.h's doc comment.
void pl_persist_execute_pending_import_write(void) {
    if (s_import_tail == s_import_head) {
        s_import_write_enqueued = false;
        return;
    }
    pl_persist_import_entry_t e = s_import_ring[s_import_tail];
    s_import_tail = (uint8_t)((s_import_tail + 1u) % PL_PERSIST_IMPORT_FIFO_LEN);

    // Existing slot: overwrite only name/quality/preset (rmw keeps key-DB
    // state, mru_seq, codec_id, volume, flags). New slot: bump_mru gives it
    // C's next mru_seq, so image devices (sent oldest-mru first) keep their
    // relative order. No link key is created either way: the key lives in
    // BTstack's DB, not in PL:D, and the echo's keyless flag is derived from
    // that DB in pl_bt_push_paired_device_upserted, never forced here.
    bool is_new = pl_persist_find_slot_for_addr(e.addr) < 0;
    pl_persist_rmw_fields_t fields = {
        .name = e.name,
        .name_len = e.name_len,
        .field_mask = PL_PERSIST_DEVICE_FIELD_CODEC_ID | PL_PERSIST_DEVICE_FIELD_LDAC_QUALITY | PL_PERSIST_DEVICE_FIELD_PRESET_ID,
        .codec_id = e.codec_id,
        .ldac_quality = e.ldac_quality,
        .preset_id = e.preset_id,
        .bump_mru = is_new,
        // Not carried by a backup: the pairing a restored device needs
        // negotiates the codec again. An existing slot keeps its bit.
        .ldac_seen = false,
        .allow_create_slot = true,
    };
    pl_persist_write_result_t result;
    (void)pl_persist_rmw(e.addr, &fields, &result);
    s_import_write_enqueued = false;
}

// Bead pico-link-vu67.7. See persist.h's doc comment.
bool pl_persist_repush_device(const uint8_t addr[6]) {
    int slot = pl_persist_find_slot_for_addr(addr);
    if (slot < 0) {
        return false;
    }
    const pl_persist_slot_t *sl = &s_slots[(uint8_t)slot];
    pl_bt_push_paired_device_upserted(sl->addr, sl->name, sl->name_len, sl->mru_seq, sl->ldac_quality, sl->preset_id, sl->ldac_seen);
    return true;
}

// Bead pico-link-ryw.6, design sec 2.2. Finds which PL:P slot currently
// holds `id`, if any -- returns the slot index or -1. Consults the in-RAM
// s_preset_slots mirror, not flash, same discipline as
// pl_persist_find_slot_for_addr.
static int pl_persist_find_preset_slot_for_id(uint16_t id) {
    for (uint8_t i = 0; i < PL_PERSIST_PRESET_SLOTS; i++) {
        if (s_preset_slots[i].occupied && s_preset_slots[i].id == id) {
            return (int)i;
        }
    }
    return -1;
}

// Bead pico-link-ryw.6, design sec 2.2. Finds the first unoccupied PL:P
// slot, or -1 if every slot is in use -- same "no eviction" policy as
// pl_persist_find_free_slot.
static int pl_persist_find_free_preset_slot(void) {
    for (uint8_t i = 0; i < PL_PERSIST_PRESET_SLOTS; i++) {
        if (!s_preset_slots[i].occupied && !s_preset_slots[i].reserved) {
            return (int)i;
        }
    }
    return -1;
}

// Bead pico-link-ryw.14. See persist.h's pl_persist_preset_next_id doc
// comment.
uint16_t pl_persist_preset_next_id(void) {
    return s_next_preset_id;
}

// Bead pico-link-ryw.14: pushes the truth echo for `id` -- PlEventTag::
// PresetLoaded if a slot currently holds it (the new blob on a successful
// upsert, the unchanged old one on a same-id refusal), else PlEventTag::
// PresetDeleted (a refused creation never had a slot, or a real deletion
// just removed one). Called after EVERY save/delete attempt, successful or
// refused -- see pl_persist_execute_pending_save_preset_write's doc
// comment.
static void pl_persist_push_preset_truth_echo(uint16_t id) {
    int slot = pl_persist_find_preset_slot_for_id(id);
    if (slot >= 0) {
        pl_bt_push_preset_loaded(id, s_preset_slots[(uint8_t)slot].blob_len, s_preset_slots[(uint8_t)slot].blob);
    } else {
        pl_bt_push_preset_deleted(id);
    }
}

// Bead pico-link-ryw.14: stages `op` for `id` into the ordered per-id
// table -- replace-in-place if `id` is already staged (latest wins, FIFO
// position kept), else append if there's room. Returns false (nothing
// staged) if the table is already full AND `id` wasn't already staged --
// the caller pushes the truth echo itself in that case (see
// pl_persist_request_save_preset/pl_persist_request_delete_preset).
static bool pl_persist_stage_preset_op(uint16_t id, pl_persist_preset_op_t op, uint8_t blob_len, const uint8_t *blob) {
    uint32_t irq_state = save_and_disable_interrupts();
    for (uint8_t i = 0; i < s_preset_stage_len; i++) {
        if (s_preset_stage[i].id == id) {
            s_preset_stage[i].op = op;
            s_preset_stage[i].blob_len = 0;
            if (op == PL_PERSIST_PRESET_OP_SAVE) {
                uint8_t copy_len = blob_len > (uint8_t)PL_PERSIST_PRESET_BLOB_LEN ? (uint8_t)PL_PERSIST_PRESET_BLOB_LEN : blob_len;
                memcpy(s_preset_stage[i].blob, blob, copy_len);
                if (copy_len < (uint8_t)PL_PERSIST_PRESET_BLOB_LEN) {
                    memset(s_preset_stage[i].blob + copy_len, 0, PL_PERSIST_PRESET_BLOB_LEN - copy_len);
                }
                s_preset_stage[i].blob_len = copy_len;
            }
            restore_interrupts(irq_state);
            return true;
        }
    }
    if (s_preset_stage_len >= PL_PERSIST_PRESET_STAGE_SLOTS) {
        restore_interrupts(irq_state);
        return false;
    }
    pl_persist_preset_stage_entry_t *entry = &s_preset_stage[s_preset_stage_len];
    entry->id = id;
    entry->op = op;
    entry->blob_len = 0;
    if (op == PL_PERSIST_PRESET_OP_SAVE) {
        uint8_t copy_len = blob_len > (uint8_t)PL_PERSIST_PRESET_BLOB_LEN ? (uint8_t)PL_PERSIST_PRESET_BLOB_LEN : blob_len;
        memcpy(entry->blob, blob, copy_len);
        if (copy_len < (uint8_t)PL_PERSIST_PRESET_BLOB_LEN) {
            memset(entry->blob + copy_len, 0, PL_PERSIST_PRESET_BLOB_LEN - copy_len);
        }
        entry->blob_len = copy_len;
    }
    s_preset_stage_len++;
    restore_interrupts(irq_state);
    return true;
}

// Bead pico-link-ryw.6, contract rewritten by pico-link-ryw.14. See
// persist.h's doc comment.
void pl_persist_request_save_preset(uint16_t preset_id, uint8_t blob_len, const uint8_t *blob) {
    if (preset_id == PL_PERSIST_PRESET_ID_NONE) {
        // Rule (d): `core` never sends 0 any more -- refuse and log only,
        // no echo (there is nothing meaningful to echo for the reserved
        // sentinel id).
        pl_log("persist: save_preset id=0 (reserved) -- refusing, core never sends this any more\r\n");
        return;
    }
    if (!pl_persist_stage_preset_op(preset_id, PL_PERSIST_PRESET_OP_SAVE, blob_len, blob)) {
        pl_log("persist: preset stage table full (%u entries) -- refusing id=%u\r\n", (unsigned)PL_PERSIST_PRESET_STAGE_SLOTS, (unsigned)preset_id);
        pl_persist_push_preset_truth_echo(preset_id);
    }
}

// Bead pico-link-ryw.6, contract rewritten by pico-link-ryw.14 -- drains
// the oldest staged preset operation (save OR delete; both
// pl_persist_request_save_preset and pl_persist_request_delete_preset feed
// the same table). See persist.h's doc comment on
// pl_persist_execute_pending_save_preset_write for the full upsert-rules/
// truth-echo contract this implements.
static void pl_persist_drain_preset_stage_head(void) {
    if (s_preset_stage_len == 0) {
        s_preset_op_write_enqueued = false;
        return;
    }

    uint32_t irq_state = save_and_disable_interrupts();
    pl_persist_preset_stage_entry_t entry = s_preset_stage[0];
    for (uint8_t i = 1; i < s_preset_stage_len; i++) {
        s_preset_stage[i - 1] = s_preset_stage[i];
    }
    s_preset_stage_len--;
    restore_interrupts(irq_state);

    if (entry.op == PL_PERSIST_PRESET_OP_DELETE) {
        // Design sec 2.4: deletes ONLY the PL:P tag -- never rewrites any
        // PL:D device record, so a device still referencing `entry.id`
        // keeps a dangling reference that `core` resolves as Off.
        int slot = pl_persist_find_preset_slot_for_id(entry.id);
        if (slot >= 0) {
            s_tlv_impl->delete_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_PRESET, (uint8_t)slot));
            memset(&s_preset_slots[(uint8_t)slot], 0, sizeof(s_preset_slots[(uint8_t)slot]));
            pl_log("persist: deleted preset slot=%d id=%u\r\n", slot, (unsigned)entry.id);
        } else {
            pl_log("persist: delete_preset id=%u but no slot holds it -- no-op\r\n", (unsigned)entry.id);
        }
        pl_persist_push_preset_truth_echo(entry.id);
        s_preset_op_write_enqueued = false;
        return;
    }

    // PL_PERSIST_PRESET_OP_SAVE -- Ada's upsert rules (a)-(e).
    if (s_store_frozen) {
        pl_log("persist: store has an unknown schema -- not writing preset id=%u\r\n", (unsigned)entry.id);
        pl_persist_push_preset_truth_echo(entry.id);
        s_preset_op_write_enqueued = false;
        return;
    }
    int slot = pl_persist_find_preset_slot_for_id(entry.id);
    if (slot < 0) {
        if (entry.id < s_next_preset_id) {
            // Rule (c): `entry.id` was used before and deleted, or is
            // otherwise stale -- refuse. The truth echo (PresetDeleted,
            // since no slot holds it) tells `core` to drop it from its own
            // store rather than believing a save that never happened.
            pl_log("persist: save_preset id=%u is stale (< next_id=%u) -- refusing\r\n", (unsigned)entry.id, (unsigned)s_next_preset_id);
            pl_persist_push_preset_truth_echo(entry.id);
            s_preset_op_write_enqueued = false;
            return;
        }
        slot = pl_persist_find_free_preset_slot();
        if (slot < 0) {
            // Rule (e): a genuinely new (at-or-past-high-water-mark) id,
            // but every slot is occupied -- refuse, no eviction.
            pl_log(
                "persist: preset store full (%u/%u slots used) -- refusing id=%u, no eviction\r\n",
                (unsigned)PL_PERSIST_PRESET_SLOTS, (unsigned)PL_PERSIST_PRESET_SLOTS, (unsigned)entry.id
            );
            pl_persist_push_preset_truth_echo(entry.id);
            s_preset_op_write_enqueued = false;
            return;
        }
        // Rule (b): claim the free slot and raise the high-water mark past
        // this id -- ids are monotonic and never reused (design sec 2.2).
        s_next_preset_id = (uint16_t)(entry.id + 1u);
        // Bead pico-link-ryw.15: persist the raised mark immediately (this
        // async_context call is already about to perform a flash write for
        // the slot below) so a later delete of THIS preset can never make
        // the mark appear to retreat on the next boot.
        pl_persist_store_preset_next_id(s_next_preset_id);
    }
    // Rule (a) (an existing slot already held `entry.id`) falls straight
    // through to the same write below -- an upsert writes identically
    // either way, only which slot differs.
    pl_persist_store_marker();

    pl_persist_preset_record_t rec = {
        .version = PL_PERSIST_PRESET_VERSION,
        .preset_id = entry.id,
        .blob_len = entry.blob_len,
        .crc16 = 0,
    };
    memcpy(rec.blob, entry.blob, sizeof(rec.blob));
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_preset_record_t, crc16));
    s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_PRESET, (uint8_t)slot), (const uint8_t *)&rec, sizeof(rec));

    pl_persist_preset_slot_t *psl = &s_preset_slots[(uint8_t)slot];
    psl->occupied = true;
    psl->id = entry.id;
    psl->blob_len = entry.blob_len;
    memcpy(psl->blob, entry.blob, sizeof(psl->blob));

    pl_log("persist: wrote preset slot=%d id=%u blob_len=%u\r\n", slot, (unsigned)entry.id, (unsigned)entry.blob_len);
    pl_persist_push_preset_truth_echo(entry.id);
    s_preset_op_write_enqueued = false;
}

void pl_persist_execute_pending_save_preset_write(void) {
    pl_persist_drain_preset_stage_head();
}

// Bead pico-link-ryw.6. See persist.h's doc comment.
void pl_persist_request_delete_preset(uint16_t preset_id) {
    if (!pl_persist_stage_preset_op(preset_id, PL_PERSIST_PRESET_OP_DELETE, 0, NULL)) {
        pl_log("persist: preset stage table full (%u entries) -- refusing delete id=%u\r\n", (unsigned)PL_PERSIST_PRESET_STAGE_SLOTS, (unsigned)preset_id);
        pl_persist_push_preset_truth_echo(preset_id);
    }
}

void pl_persist_execute_pending_delete_preset_write(void) {
    pl_persist_drain_preset_stage_head();
}

// Bead pico-link-qivj.5 (S11). See persist.h's doc comment.
// Bead pico-link-sube.17: migrates an old (type, scope) pair to the type per
// link state. `scope`: 0 Always, 1 Disconnected only, 2 Connected only, else
// Always. Only Aurora was ever scoped; an Aurora outside its scope becomes Dim
// (it used to be Black). Mirrors core's DisplaySettings::migrate_scope.
void pl_persist_migrate_scope(uint8_t mode, uint8_t scope, uint8_t *disconnected, uint8_t *connected) {
    enum { MODE_DIM = 2, MODE_AURORA = 3 };
    if (mode != MODE_AURORA) {
        *disconnected = mode;
        *connected = mode;
        return;
    }
    *disconnected = (scope == 2) ? MODE_DIM : MODE_AURORA;
    *connected = (scope == 1) ? MODE_DIM : MODE_AURORA;
}

bool pl_persist_boot_display_settings(
    uint8_t *mode, uint16_t *timeout_s, uint8_t *saver_bright, uint8_t *saver_connected, uint8_t *saver_speed
) {
    if (!s_display_settings_loaded) {
        return false;
    }
    if (s_saver_extras_stored) {
        *mode = s_display_settings_mode;
        *saver_connected = s_saver_connected;
    } else {
        // Absent / v1 / v2 PL:S:9: derive both types from (PL:S:0 type, old scope).
        pl_persist_migrate_scope(s_display_settings_mode, s_saver_legacy_scope, mode, saver_connected);
    }
    *timeout_s = s_display_settings_timeout_s;
    *saver_bright = s_saver_bright; // 0 = Auto when PL:S:9 is absent
    *saver_speed = s_saver_speed;   // 0 = Normal when PL:S:9 is absent (or v1)
    return true;
}

// Bead pico-link-qivj.5 (S11). See persist.h's doc comment.
void pl_persist_request_display_settings(
    uint8_t mode, uint16_t timeout_s, uint8_t saver_bright, uint8_t saver_connected, uint8_t saver_speed
) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_display_pending_mode = mode;
    s_display_pending_timeout_s = timeout_s;
    s_display_pending_bright = saver_bright;
    s_display_pending_connected = saver_connected;
    s_display_pending_speed = saver_speed;
    s_display_pending = true;
    restore_interrupts(irq_state);
}

// Bead pico-link-qivj.5 (S11). See persist.h's doc comment.
void pl_persist_execute_pending_display_settings_write(void) {
    if (!s_display_pending) {
        s_display_write_enqueued = false;
        return;
    }
    // Design D11: no streaming re-check here, matching the enqueue side
    // above (pl_persist_service) -- this is the user-initiated write
    // Andreas ruled should just go through, streaming or not.

    uint8_t mode;
    uint16_t timeout_s;
    uint8_t saver_bright;
    uint8_t saver_connected;
    uint8_t saver_speed;
    uint32_t irq_state = save_and_disable_interrupts();
    mode = s_display_pending_mode;
    timeout_s = s_display_pending_timeout_s;
    saver_bright = s_display_pending_bright;
    saver_connected = s_display_pending_connected;
    saver_speed = s_display_pending_speed;
    s_display_pending = false;
    restore_interrupts(irq_state);

    pl_persist_display_settings_record_t rec = {
        .version = PL_PERSIST_SETTINGS_VERSION,
        .screensaver_mode = mode,
        .screensaver_timeout_s = timeout_s,
        .crc16 = 0,
    };
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_display_settings_record_t, crc16));
    s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, 0), (const uint8_t *)&rec, sizeof(rec));
    // Keep the live boot-snapshot mirror in sync too, so a re-read within
    // the same session (there isn't one today, but matches the device
    // record's RMW discipline of never lagging what was actually written)
    // reflects this write immediately.
    s_display_settings_loaded = true;
    s_display_settings_mode = mode;
    s_display_settings_timeout_s = timeout_s;
    pl_log("persist: wrote display settings mode=%u timeout_s=%u\r\n", (unsigned)mode, (unsigned)timeout_s);
    // PL:S:9 (version 3): when the triple changed, and ALWAYS while only a
    // legacy / absent record is stored -- the boot-time scope migration lives
    // in RAM until a v3 record pins it (else a reboot would re-migrate over a
    // changed PL:S:0 type).
    if (!s_saver_extras_stored || saver_bright != s_saver_bright || saver_connected != s_saver_connected || saver_speed != s_saver_speed) {
        pl_persist_saver_extras_record_t ex = {
            .version = PL_PERSIST_SAVER_EXTRAS_VERSION,
            .saver_bright = saver_bright,
            .saver_connected = saver_connected,
            .saver_speed = saver_speed,
            .crc16 = 0,
        };
        ex.crc16 = pl_persist_crc16((const uint8_t *)&ex, offsetof(pl_persist_saver_extras_record_t, crc16));
        s_tlv_impl->store_tag(
            &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_SAVER_EXTRAS), (const uint8_t *)&ex, sizeof(ex)
        );
        s_saver_extras_stored = true;
        s_saver_bright = saver_bright;
        s_saver_connected = saver_connected;
        s_saver_speed = saver_speed;
        pl_log(
            "persist: wrote saver extras bright=%u connected=%u speed=%u\r\n", (unsigned)saver_bright, (unsigned)saver_connected,
            (unsigned)saver_speed
        );
    }
    s_display_write_enqueued = false;
}

// Bead pico-link-8pp1.4 (S3). See persist.h's doc comment.
bool pl_persist_boot_cushion_policy(uint8_t *policy) {
    if (!s_cushion_policy_loaded) {
        return false;
    }
    *policy = s_cushion_policy;
    return true;
}

// Bead pico-link-8pp1.4 (S3). See persist.h's doc comment.
void pl_persist_request_cushion_policy(uint8_t policy) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_cushion_pending_policy = policy;
    s_cushion_pending = true;
    restore_interrupts(irq_state);
}

// Bead pico-link-8pp1.4 (S3). See persist.h's doc comment.
void pl_persist_execute_pending_cushion_policy_write(void) {
    if (!s_cushion_pending) {
        s_cushion_write_enqueued = false;
        return;
    }

    uint8_t policy;
    uint32_t irq_state = save_and_disable_interrupts();
    policy = s_cushion_pending_policy;
    s_cushion_pending = false;
    restore_interrupts(irq_state);

    pl_persist_cushion_policy_record_t rec = {
        .version = PL_PERSIST_CUSHION_POLICY_VERSION,
        .policy = policy,
        .crc16 = 0,
    };
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_cushion_policy_record_t, crc16));
    s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_CUSHION_POLICY), (const uint8_t *)&rec, sizeof(rec));
    // Keep the live boot-snapshot mirror in sync too, same discipline as
    // the display-settings write above.
    s_cushion_policy_loaded = true;
    s_cushion_policy = policy;
    pl_log("persist: wrote cushion policy=%u\r\n", (unsigned)policy);
    s_cushion_write_enqueued = false;
}

// Bead pico-link-d42g.3 (F3). See persist.h's doc comment.
bool pl_persist_boot_abr_floor(uint8_t *floor) {
    if (!s_abr_floor_loaded) {
        return false;
    }
    *floor = s_abr_floor;
    return true;
}

// Bead pico-link-d42g.3 (F3). See persist.h's doc comment.
void pl_persist_request_abr_floor(uint8_t floor) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_abr_floor_pending_floor = floor;
    s_abr_floor_pending = true;
    restore_interrupts(irq_state);
}

// Bead pico-link-d42g.3 (F3). See persist.h's doc comment.
void pl_persist_execute_pending_abr_floor_write(void) {
    if (!s_abr_floor_pending) {
        s_abr_floor_write_enqueued = false;
        return;
    }

    uint8_t floor;
    uint32_t irq_state = save_and_disable_interrupts();
    floor = s_abr_floor_pending_floor;
    s_abr_floor_pending = false;
    restore_interrupts(irq_state);

    pl_persist_store_u8_setting(PL_PERSIST_INDEX_ABR_FLOOR, PL_PERSIST_ABR_FLOOR_VERSION, floor);
    // Keep the live boot-snapshot mirror in sync too, same discipline as
    // the cushion-policy write above.
    s_abr_floor_loaded = true;
    s_abr_floor = floor;
    pl_log("persist: wrote abr floor=%u\r\n", (unsigned)floor);
    s_abr_floor_write_enqueued = false;
}

// Bead pico-link-3eic. See persist.h's doc comment.
bool pl_persist_boot_brightness(uint8_t *percent) {
    if (!s_brightness_loaded) {
        return false;
    }
    *percent = s_brightness;
    return true;
}

void pl_persist_request_brightness(uint8_t percent) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_brightness_pending_percent = percent;
    s_brightness_pending = true;
    restore_interrupts(irq_state);
}

void pl_persist_execute_pending_brightness_write(void) {
    if (!s_brightness_pending) {
        s_brightness_write_enqueued = false;
        return;
    }

    uint8_t percent;
    uint32_t irq_state = save_and_disable_interrupts();
    percent = s_brightness_pending_percent;
    s_brightness_pending = false;
    restore_interrupts(irq_state);

    // Re-picking the stored value costs no flash write.
    if (!s_brightness_loaded || percent != s_brightness) {
        pl_persist_store_u8_setting(PL_PERSIST_INDEX_BRIGHTNESS, PL_PERSIST_BRIGHTNESS_VERSION, percent);
        s_brightness_loaded = true;
        s_brightness = percent;
        pl_log("persist: wrote brightness=%u\r\n", (unsigned)percent);
    }
    s_brightness_write_enqueued = false;
}

// Bead pico-link-0o7o. See persist.h's doc comment.
bool pl_persist_boot_audio_warnings(uint8_t *on) {
    *on = s_audio_warnings;
    return s_audio_warnings != 0;
}

void pl_persist_request_audio_warnings(uint8_t on) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_audio_warnings_pending_on = on;
    s_audio_warnings_pending = true;
    restore_interrupts(irq_state);
}

void pl_persist_execute_pending_audio_warnings_write(void) {
    if (!s_audio_warnings_pending) {
        s_audio_warnings_write_enqueued = false;
        return;
    }

    uint8_t on;
    uint32_t irq_state = save_and_disable_interrupts();
    on = s_audio_warnings_pending_on;
    s_audio_warnings_pending = false;
    restore_interrupts(irq_state);

    // Toggling back to the stored value costs no flash write.
    if (on != s_audio_warnings) {
        pl_persist_store_u8_setting(PL_PERSIST_INDEX_AUDIO_WARNINGS, PL_PERSIST_AUDIO_WARNINGS_VERSION, on);
        s_audio_warnings = on;
        pl_log("persist: wrote audio warnings=%u\r\n", (unsigned)on);
    }
    s_audio_warnings_write_enqueued = false;
}

// Bead pico-link-g40i.4. See persist.h's doc comment.
bool pl_persist_boot_button_map(uint8_t map[3]) {
    if (s_button_map[0] == 0) {
        return false;
    }
    memcpy(map, &s_button_map[1], 3);
    return true;
}

void pl_persist_request_button_map(const uint8_t map[3]) {
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(s_button_map_pending_ids, map, sizeof(s_button_map_pending_ids));
    s_button_map_pending = true;
    restore_interrupts(irq_state);
}

void pl_persist_execute_pending_button_map_write(void) {
    if (!s_button_map_pending) {
        s_button_map_write_enqueued = false;
        return;
    }

    uint8_t rec[4] = {PL_PERSIST_BUTTON_MAP_VERSION};
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(&rec[1], s_button_map_pending_ids, sizeof(s_button_map_pending_ids));
    s_button_map_pending = false;
    restore_interrupts(irq_state);

    // An unchanged map costs no flash write.
    if (memcmp(rec, s_button_map, sizeof(rec)) != 0) {
        s_tlv_impl->store_tag(&s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BUTTON_MAP), rec, sizeof(rec));
        memcpy(s_button_map, rec, sizeof(rec));
        pl_log("persist: wrote button map=%u,%u,%u\r\n", rec[1], rec[2], rec[3]);
    }
    s_button_map_write_enqueued = false;
}

// Bead pico-link-dag6.6. See persist.h's doc comment.
bool pl_persist_boot_usb_hide(uint8_t *on) {
    *on = s_usb_hide;
    return s_usb_hide != 0;
}

void pl_persist_request_usb_hide(uint8_t on) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_usb_hide_pending_on = on ? 1 : 0;
    s_usb_hide_pending = true;
    restore_interrupts(irq_state);
}

void pl_persist_execute_pending_usb_hide_write(void) {
    if (!s_usb_hide_pending) {
        s_usb_hide_write_enqueued = false;
        return;
    }

    uint8_t on;
    uint32_t irq_state = save_and_disable_interrupts();
    on = s_usb_hide_pending_on;
    s_usb_hide_pending = false;
    restore_interrupts(irq_state);

    // Toggling back to the stored value costs no flash write.
    if (on != s_usb_hide) {
        pl_persist_store_u8_setting(PL_PERSIST_INDEX_USB_HIDE, PL_PERSIST_USB_HIDE_VERSION, on);
        s_usb_hide = on;
        pl_log("persist: wrote usb hide=%u\r\n", (unsigned)on);
    }
    s_usb_hide_write_enqueued = false;
}

// Bead pico-link-l838.22.17.1. See persist.h's doc comment.
bool pl_persist_ble_approval_migrated(void) {
    uint8_t v = 0;
    return pl_persist_load_u8_setting(
               PL_PERSIST_INDEX_BLE_APPROVAL_MIGRATED, PL_PERSIST_BLE_APPROVAL_MIGRATED_VERSION, "ble approval marker", &v
           ) && v == 1;
}

bool pl_persist_ble_approval_mark_migrated(void) {
    pl_persist_u8_setting_record_t rec = {.version = PL_PERSIST_BLE_APPROVAL_MIGRATED_VERSION, .value = 1, .crc16 = 0};
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_u8_setting_record_t, crc16));
    return s_tlv_impl->store_tag(
               &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_APPROVAL_MIGRATED),
               (const uint8_t *)&rec, sizeof(rec)
           ) == 0;
}

// Bead pico-link-l838.22.18. See persist.h's doc comment.
uint8_t pl_persist_ble_phone_lru_load(uint8_t *out, uint8_t cap) {
    pl_persist_ble_phone_lru_record_t rec;
    int len = s_tlv_impl->get_tag(
        &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_PHONE_LRU), (uint8_t *)&rec, sizeof(rec)
    );
    if (len != (int)sizeof(rec) || rec.version != PL_PERSIST_BLE_PHONE_LRU_VERSION || rec.n > PL_PERSIST_BLE_PHONE_LRU_MAX ||
        rec.crc16 != pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_ble_phone_lru_record_t, crc16))) {
        return 0;
    }
    uint8_t n = rec.n < cap ? rec.n : cap;
    memcpy(out, rec.order, n);
    return n;
}

bool pl_persist_ble_phone_lru_store(const uint8_t *order, uint8_t n) {
    if (n > PL_PERSIST_BLE_PHONE_LRU_MAX) {
        return false;
    }
    pl_persist_ble_phone_lru_record_t rec;
    memset(&rec, 0, sizeof(rec));
    rec.version = PL_PERSIST_BLE_PHONE_LRU_VERSION;
    rec.n = n;
    memcpy(rec.order, order, n);
    rec.crc16 = pl_persist_crc16((const uint8_t *)&rec, offsetof(pl_persist_ble_phone_lru_record_t, crc16));
    return s_tlv_impl->store_tag(
               &s_tlv_context, pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_PHONE_LRU), (const uint8_t *)&rec,
               sizeof(rec)
           ) == 0;
}

// Bead pico-link-l838.22.4. See persist.h's doc comment.
bool pl_persist_boot_phone_control(uint8_t *on) {
    *on = s_phone_control;
    return s_phone_control == 0;
}

void pl_persist_request_phone_control(uint8_t on) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_phone_control_pending_on = on ? 1 : 0;
    s_phone_control_pending = true;
    restore_interrupts(irq_state);
}

void pl_persist_execute_pending_phone_control_write(void) {
    if (!s_phone_control_pending) {
        s_phone_control_write_enqueued = false;
        return;
    }

    uint8_t on;
    uint32_t irq_state = save_and_disable_interrupts();
    on = s_phone_control_pending_on;
    s_phone_control_pending = false;
    restore_interrupts(irq_state);

    // Toggling back to the stored value costs no flash write.
    if (on != s_phone_control) {
        pl_persist_store_u8_setting(PL_PERSIST_INDEX_PHONE_CONTROL, PL_PERSIST_PHONE_CONTROL_VERSION, on);
        s_phone_control = on;
        pl_log("persist: wrote phone control=%u\r\n", (unsigned)on);
    }
    s_phone_control_write_enqueued = false;
}

// Bead pico-link-24wp.23. See persist.h's doc comment.
bool pl_persist_boot_np_settings(uint8_t *packed, uint8_t *view_percent, uint8_t *level_meter, uint8_t *status_bar) {
    if (!s_np_settings_loaded) {
        return false;
    }
    *packed = s_np_settings;
    *view_percent = s_np_view_percent;
    *level_meter = s_np_level_meter;
    *status_bar = s_np_status_bar;
    return true;
}

// Bead pico-link-24wp.23. See persist.h's doc comment.
void pl_persist_request_np_settings(uint8_t packed, uint8_t view_percent, uint8_t level_meter, uint8_t status_bar) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_np_settings_pending_packed = packed;
    s_np_view_percent_pending = view_percent;
    s_np_level_meter_pending = level_meter;
    s_np_status_bar_pending = status_bar;
    s_np_settings_pending = true;
    restore_interrupts(irq_state);
}

// Bead pico-link-24wp.23. See persist.h's doc comment.
void pl_persist_execute_pending_np_settings_write(void) {
    if (!s_np_settings_pending) {
        s_np_settings_write_enqueued = false;
        return;
    }

    uint8_t packed;
    uint32_t irq_state = save_and_disable_interrupts();
    packed = s_np_settings_pending_packed;
    uint8_t view_percent = s_np_view_percent_pending;
    uint8_t level_meter = s_np_level_meter_pending;
    uint8_t status_bar = s_np_status_bar_pending;
    s_np_settings_pending = false;
    restore_interrupts(irq_state);

    pl_persist_store_u8_setting(PL_PERSIST_INDEX_NP_SETTINGS, PL_PERSIST_NP_SETTINGS_VERSION, packed);
    pl_persist_store_u8_setting(PL_PERSIST_INDEX_NP_VIEW_PERCENT, PL_PERSIST_NP_VIEW_PERCENT_VERSION, view_percent);
    pl_persist_store_u8_setting(PL_PERSIST_INDEX_NP_LEVEL_METER, PL_PERSIST_NP_LEVEL_METER_VERSION, level_meter);
    pl_persist_store_u8_setting(PL_PERSIST_INDEX_NP_STATUS_BAR, PL_PERSIST_NP_STATUS_BAR_VERSION, status_bar);
    s_np_settings_loaded = true;
    s_np_settings = packed;
    s_np_view_percent = view_percent;
    s_np_level_meter = level_meter;
    s_np_status_bar = status_bar;
    pl_log("persist: wrote np settings=0x%02x view=%u meter=%u bar=%u\r\n", (unsigned)packed, (unsigned)view_percent, (unsigned)level_meter,
           (unsigned)status_bar);
    s_np_settings_write_enqueued = false;
}

void pl_persist_request_urgent_flush(void) {
    if (!s_pending) {
        return;
    }
    s_urgent = true;
}
