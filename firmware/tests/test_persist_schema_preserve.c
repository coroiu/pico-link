// Bead pico-link-zj1c.5: what the store does with on-flash data it did or did
// not write. Compiles the REAL firmware/src/persist.c against
// persist_stubs/ and an in-memory TLV. Fixtures are literal flash bytes (CRCs
// computed outside persist.c), so a layout change fails here.
//
// Build + run (firmware/include/pico_link_ui.h is cbindgen-generated; any
// firmware build produces it):
//   cc -std=c11 -I firmware/tests/persist_stubs -I firmware/include \
//      -I firmware/src firmware/tests/test_persist_schema_preserve.c \
//      -o /tmp/test_persist_schema_preserve && /tmp/test_persist_schema_preserve
// Run it twice: as is (PL_HIRES_USB=0, the opt-out build) and with -DPL_HIRES_USB=1 (the
// Hi-res class built in, shipped default since v0.19.0; bead pico-link-f1rf.4).
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include "../src/persist.c"

// --- In-memory TLV, same get_tag contract as btstack_tlv_flash_bank: returns
// min(stored, buffer) bytes, 0 if absent. ---
#define FAKE_TAGS 40
typedef struct {
    uint32_t tag;
    uint32_t len; // 0 = free
    uint8_t data[128];
} fake_tag_t;
static fake_tag_t s_flash[FAKE_TAGS];

static fake_tag_t *fake_find(uint32_t tag) {
    for (int i = 0; i < FAKE_TAGS; i++) {
        if (s_flash[i].len && s_flash[i].tag == tag) {
            return &s_flash[i];
        }
    }
    return NULL;
}
static int fake_get(void *c, uint32_t tag, uint8_t *buf, uint32_t size) {
    (void)c;
    fake_tag_t *t = fake_find(tag);
    if (!t) {
        return 0;
    }
    uint32_t n = t->len < size ? t->len : size;
    memcpy(buf, t->data, n);
    return (int)n;
}
static int s_store_fail_tag_mask; // nonzero: store_tag of PL:S:12 returns 2
static int s_store_fail_all;
static int fake_store(void *c, uint32_t tag, const uint8_t *data, uint32_t size) {
    (void)c;
    if (s_store_fail_all || (s_store_fail_tag_mask && tag == pl_persist_tag(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_CLASS))) {
        return 2;
    }
    fake_tag_t *t = fake_find(tag);
    for (int i = 0; !t && i < FAKE_TAGS; i++) {
        if (!s_flash[i].len) {
            t = &s_flash[i];
        }
    }
    assert(t && size <= sizeof(t->data));
    t->tag = tag;
    t->len = size;
    memcpy(t->data, data, size);
    return 0;
}
static void fake_delete(void *c, uint32_t tag) {
    (void)c;
    fake_tag_t *t = fake_find(tag);
    if (t) {
        memset(t, 0, sizeof(*t));
    }
}
static const btstack_tlv_t s_fake_tlv = {fake_get, fake_store, fake_delete};

// --- Everything else persist.c links against. ---
char __flash_binary_end;
const btstack_tlv_t *btstack_tlv_flash_bank_init_instance(btstack_tlv_flash_bank_t *c, const hal_flash_bank_t *b, void *bc) {
    (void)c, (void)b, (void)bc;
    return &s_fake_tlv;
}
// Bead pico-link-l838.14: persist.c's bank probe reads both 8-byte bank
// headers before init. Report both blank (0xff) -- no latch, no erase.
static int s_stub_bank_erases;
static void stub_bank_read(void *context, int bank, uint32_t offset, uint8_t *buffer, uint32_t size) {
    (void)context, (void)bank, (void)offset;
    memset(buffer, 0xff, size);
}
static void stub_bank_erase(void *context, int bank) { (void)context, (void)bank, s_stub_bank_erases++; }
static const hal_flash_bank_t s_stub_bank = {stub_bank_read, stub_bank_erase};
const hal_flash_bank_t *pico_flash_bank_instance(void) { return &s_stub_bank; }
void btstack_tlv_set_instance(const btstack_tlv_t *i, void *c) { (void)i, (void)c; }
const btstack_link_key_db_t *btstack_link_key_db_tlv_get_instance(const btstack_tlv_t *i, void *c) {
    (void)i, (void)c;
    return NULL;
}
void hci_set_link_key_db(const btstack_link_key_db_t *db) { (void)db; }

static int s_link_keys_dropped, s_upserts, s_preset_loaded_echoes, s_preset_deleted_echoes;
void gap_drop_link_key_for_bd_addr(uint8_t *a) { (void)a, s_link_keys_dropped++; }

void pl_log(const char *fmt, ...) { (void)fmt; }
static bool s_usb_streaming;
bool pl_usb_audio_streaming(void) { return s_usb_streaming; }
bool pl_a2dp_streaming(void) { return false; }
bool pl_bt_enqueue_abr_floor_write(void) { return true; }
bool pl_bt_enqueue_brightness_write(void) { return true; }
bool pl_bt_enqueue_audio_warnings_write(void) { return true; }
bool pl_bt_enqueue_usb_hide_write(void) { return true; }
bool pl_bt_enqueue_phone_control_write(void) { return true; }
bool pl_bt_enqueue_usb_class_write(void) { return true; }
bool pl_bt_enqueue_button_map_write(void) { return true; }
bool pl_bt_enqueue_cushion_policy_write(void) { return true; }
bool pl_bt_enqueue_device_settings_write(void) { return true; }
bool pl_bt_enqueue_display_settings_write(void) { return true; }
bool pl_bt_enqueue_import_device_write(void) { return true; }
bool pl_bt_enqueue_np_settings_write(void) { return true; }
bool pl_bt_enqueue_persist_write(void) { return true; }
bool pl_bt_enqueue_save_preset_write(void) { return true; }
void pl_bt_get_connect_target_name(const uint8_t a[6], uint8_t n[32], uint8_t *len) { (void)a, (void)n, *len = 0; }
void pl_bt_push_paired_device_upserted(const uint8_t a[6], const uint8_t n[32], uint8_t nl, uint32_t m, uint8_t q, uint16_t p, bool l) {
    (void)a, (void)n, (void)nl, (void)m, (void)q, (void)p, (void)l, s_upserts++;
}
void pl_bt_push_paired_device_forgotten(const uint8_t a[6]) { (void)a; }
void pl_bt_push_paired_store_full(void) {}
void pl_bt_push_preset_loaded(uint16_t id, uint8_t len, const uint8_t *blob) { (void)id, (void)len, (void)blob, s_preset_loaded_echoes++; }
void pl_bt_push_preset_deleted(uint16_t id) { (void)id, s_preset_deleted_echoes++; }

// --- Fixtures: schema 1 as written by shipped firmware. ---
// M5 (0322a42): address only, slot 0, no name, preset_id 0, flags 0.
static const uint8_t FIX_M5_DEVICE[51] = {
    0x02, 0x00, 0x00, 0x00, 0x00, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0, 0, 0, 0, 0, 0x6d, 0x4e};
// "WH-1000XM4", Adaptive, LDAC seen=0, volume 0, flags 0, mru 7, preset 1.
static const uint8_t FIX_DEVICE[51] = {
    0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 'W', 'H', '-', '1', '0', '0', '0', 'X', 'M', '4', 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x0a, 0, 0x04, 0, 0x01, 0x07, 0, 0, 0, 0x01, 0,
    0x71, 0x7e};
// Preset id 1, 3-byte blob (rest of the 80 zero).
static const uint8_t FIX_PRESET[86] = {[0] = 0x01, 0x01, 0x00, 0x03, 0xaa, 0xbb, 0xcc, [84] = 0xdb, 0x05};
static const uint8_t FIX_SETTINGS[6] = {0x01, 0x02, 0x3c, 0x00, 0xec, 0xdc}; // PL:S:0 Dim, 60s
static const uint8_t FIX_U8[4] = {0x01, 0x02, 0x7c, 0x0e};                   // PL:S:2 floor=2

static const uint8_t FIX_NEXT_ID[5] = {0x01, 0x05, 0x00, 0x59, 0x04};          // PL:S:3 next_id=5

#define TAG(kind, i) pl_persist_tag((kind), (i))
#define PUT(kind, i, bytes) fake_store(NULL, TAG(kind, i), (bytes), sizeof(bytes))

static void put_marker(uint8_t version) { fake_store(NULL, TAG(PL_PERSIST_KIND_MARKER, 0), &version, 1); }

static void put_store(uint8_t schema) {
    put_marker(schema);
    PUT(PL_PERSIST_KIND_DEVICE, 0, FIX_M5_DEVICE);
    PUT(PL_PERSIST_KIND_DEVICE, 2, FIX_DEVICE);
    PUT(PL_PERSIST_KIND_PRESET, 0, FIX_PRESET);
    PUT(PL_PERSIST_KIND_SETTINGS, 0, FIX_SETTINGS);
    PUT(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_ABR_FLOOR, FIX_U8);
}

static void assert_tag_is(uint32_t tag, const uint8_t *bytes, uint32_t len) {
    fake_tag_t *t = fake_find(tag);
    assert(t && t->len == len && memcmp(t->data, bytes, len) == 0);
}

static void current_schema_loads_unchanged(void) {
    put_store(1);
    fake_tag_t before[FAKE_TAGS];
    memcpy(before, s_flash, sizeof(s_flash));
    pl_persist_init();
    assert(memcmp(before, s_flash, sizeof(s_flash)) == 0);
    assert(pl_persist_boot_status() == PL_PERSIST_STATUS_LOADED);
    assert(pl_persist_boot_device_count() == 2);
    assert(pl_persist_boot_preset_count() == 1);
    assert(pl_persist_preset_next_id() == 2);
    uint8_t mode, floor, saver_bright = 0xFF, saver_connected = 0xFF, saver_speed = 0xFF;
    uint16_t timeout_s;
    // Aurora S5 / sube.17: PL:S:0 but no PL:S:9 -> Auto/Normal, and the connected type follows mode (2).
    assert(pl_persist_boot_display_settings(&mode, &timeout_s, &saver_bright, &saver_connected, &saver_speed) && mode == 2 && timeout_s == 60);
    assert(saver_bright == 0 && saver_connected == 2 && saver_speed == 0);
    assert(pl_persist_boot_abr_floor(&floor) && floor == 2);
}

// Every device/preset write path against a store whose schema we don't know.
static void unknown_schema(uint8_t schema) {
    put_store(schema);
    // A shape this build has never heard of, in a slot it would call free.
    const uint8_t longer[100] = {9, 9, 9};
    PUT(PL_PERSIST_KIND_DEVICE, 5, longer);
    fake_tag_t before[FAKE_TAGS];
    memcpy(before, s_flash, sizeof(s_flash));

    pl_persist_init();
    assert(memcmp(before, s_flash, sizeof(s_flash)) == 0);
    assert(pl_persist_boot_status() == PL_PERSIST_STATUS_VERSION_MISMATCH);
    assert(pl_persist_preset_boot_status() == PL_PERSIST_STATUS_VERSION_MISMATCH);
    assert(pl_persist_boot_device_count() == 0 && pl_persist_boot_preset_count() == 0);
    uint8_t floor;
    assert(pl_persist_boot_abr_floor(&floor) && floor == 2); // settings still load

    uint8_t addr[6] = {0x11, 0x22, 0x33, 0x44, 0x55, 0x66};
    const uint8_t blob[3] = {1, 2, 3};
    (void)pl_persist_save_device_now(addr, true);
    pl_persist_request_save_device(addr, NULL, 0);
    (void)pl_persist_execute_pending_write();
    pl_persist_request_device_settings(addr, PL_PERSIST_DEVICE_FIELD_PRESET_ID, 0, 0, 3);
    pl_persist_execute_pending_device_settings_write();
    pl_persist_request_import_device(addr, blob, 3, 0, 1, 0);
    pl_persist_execute_pending_import_write();
    pl_persist_request_save_preset(5, 3, blob);
    pl_persist_execute_pending_save_preset_write();
    pl_persist_request_delete_preset(1);
    pl_persist_execute_pending_delete_preset_write();
    assert(!pl_persist_forget_device(addr));

    assert(memcmp(before, s_flash, sizeof(s_flash)) == 0);
    assert(s_link_keys_dropped == 0 && s_upserts == 0 && s_preset_loaded_echoes == 0);
    assert(s_preset_deleted_echoes == 2); // refused save + delete both told core
}

static void downgrade_from_schema_2(void) { unknown_schema(2); }
static void unmigratable_older_schema(void) { unknown_schema(0); }

// A preset record version we don't know, longer or shorter than ours.
static void unknown_preset_version_is_kept(void) {
    put_marker(1);
    const uint8_t longer[100] = {2, 0x01, 0x00, 7};
    const uint8_t shorter[5] = {2, 0x02, 0x00, 7, 7};
    PUT(PL_PERSIST_KIND_PRESET, 0, longer);
    PUT(PL_PERSIST_KIND_PRESET, 1, shorter);

    pl_persist_init();
    assert(pl_persist_preset_boot_status() == PL_PERSIST_STATUS_VERSION_MISMATCH);
    assert(pl_persist_boot_preset_count() == 0);

    // Fill every slot we may use, then one more: refused, never overwritten.
    const uint8_t blob[3] = {1, 2, 3};
    for (uint16_t id = 10; id < 10 + PL_PERSIST_PRESET_SLOTS - 1; id++) {
        pl_persist_request_save_preset(id, 3, blob);
        pl_persist_execute_pending_save_preset_write();
    }
    assert(s_preset_loaded_echoes == (int)PL_PERSIST_PRESET_SLOTS - 2);
    assert(s_preset_deleted_echoes == 1);
    assert_tag_is(TAG(PL_PERSIST_KIND_PRESET, 0), longer, sizeof(longer));
    assert_tag_is(TAG(PL_PERSIST_KIND_PRESET, 1), shorter, sizeof(shorter));
}

// pico-link-ujgd: a preset saved before any device must survive a reboot.
static void preset_saved_before_any_device_survives_reboot(void) {
    pl_persist_init();
    assert(pl_persist_boot_status() == PL_PERSIST_STATUS_FIRST_BOOT);
    assert(pl_persist_preset_boot_status() == PL_PERSIST_STATUS_FIRST_BOOT);

    const uint8_t blob[3] = {1, 2, 3};
    pl_persist_request_save_preset(1, 3, blob);
    pl_persist_execute_pending_save_preset_write();
    const uint8_t schema = 1;
    assert_tag_is(TAG(PL_PERSIST_KIND_MARKER, 0), &schema, 1);

    // Reboot: drop the RAM state, keep flash.
    memset(s_preset_slots, 0, sizeof(s_preset_slots));
    s_next_preset_id = 1;
    pl_persist_init();
    assert(pl_persist_boot_preset_count() == 1);
    assert(pl_persist_preset_next_id() == 2);
}

// pico-link-ujgd: what shipped firmware left behind -- presets, no marker.
static void markerless_presets_are_recovered(void) {
    const uint8_t foreign[5] = {2, 0x02, 0x00, 7, 7};
    PUT(PL_PERSIST_KIND_PRESET, 0, FIX_PRESET);
    PUT(PL_PERSIST_KIND_PRESET, 1, foreign);
    PUT(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PRESET_NEXT_ID, FIX_NEXT_ID);
    fake_tag_t before[FAKE_TAGS];
    memcpy(before, s_flash, sizeof(s_flash));

    pl_persist_init();
    assert(memcmp(before, s_flash, sizeof(s_flash)) == 0);
    assert(pl_persist_boot_status() == PL_PERSIST_STATUS_FIRST_BOOT);
    assert(pl_persist_boot_preset_count() == 1);
    assert(pl_persist_preset_next_id() == 5);

    const uint8_t blob[3] = {1, 2, 3};
    pl_persist_request_save_preset(5, 3, blob);
    pl_persist_execute_pending_save_preset_write();
    assert_tag_is(TAG(PL_PERSIST_KIND_PRESET, 0), FIX_PRESET, sizeof(FIX_PRESET));
    assert_tag_is(TAG(PL_PERSIST_KIND_PRESET, 1), foreign, sizeof(foreign));
    assert(fake_find(TAG(PL_PERSIST_KIND_PRESET, 2)));
}

// pico-link-24wp.26.6: the NOW PLAYING group, STATUS BAR (PL:S:8) included.
static void np_settings_survive_reboot(void) {
    pl_persist_init();
    uint8_t packed = 0, percent = 0, meter = 9, bar = 9;
    pl_persist_request_np_settings(0x2b, 30, 0, 1);
    pl_persist_execute_pending_np_settings_write();

    // Reboot: drop the RAM state, keep flash.
    s_np_settings_loaded = false;
    s_np_settings = s_np_view_percent = s_np_level_meter = s_np_status_bar = 0;
    pl_persist_init();
    assert(pl_persist_boot_np_settings(&packed, &percent, &meter, &bar));
    assert(packed == 0x2b && percent == 30 && meter == 0 && bar == 1);
}

// pico-link-dag6.6: PL:S:13 "Hide USB audio". Absent = Off; a write survives a
// reboot; Off again leaves a record that reads back Off; a record failing its CRC
// or version reads as Off and is neither rewritten nor deleted.
static void usb_hide_survives_reboot_and_defaults_off(void) {
    pl_persist_init();
    uint8_t on = 9;
    assert(!pl_persist_boot_usb_hide(&on) && on == 0);
    pl_persist_request_usb_hide(1);
    pl_persist_execute_pending_usb_hide_write();
    assert(fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_HIDE)));

    s_usb_hide = 0; // reboot: drop RAM, keep flash
    pl_persist_init();
    on = 9;
    assert(pl_persist_boot_usb_hide(&on) && on == 1);

    pl_persist_request_usb_hide(0);
    pl_persist_execute_pending_usb_hide_write();
    s_usb_hide = 0;
    pl_persist_init();
    assert(!pl_persist_boot_usb_hide(&on) && on == 0);
}

static void usb_hide_bad_record_reads_off_and_is_kept(void) {
    pl_persist_init();
    pl_persist_request_usb_hide(1);
    pl_persist_execute_pending_usb_hide_write();
    fake_tag_t *t = fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_HIDE));
    assert(t && t->len == 4);
    uint8_t good[4];
    memcpy(good, t->data, 4);
    for (int field = 0; field < 2; field++) { // 0: version byte, 1: CRC
        uint8_t bad[4];
        memcpy(bad, good, 4);
        bad[field == 0 ? 0 : 2] ^= 0x40;
        fake_store(NULL, TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_HIDE), bad, 4);
        s_usb_hide = 0;
        pl_persist_init();
        uint8_t on = 9;
        assert(!pl_persist_boot_usb_hide(&on) && on == 0);
        assert_tag_is(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_HIDE), bad, 4);
    }
}

// pico-link-l838.22.4: PL:S:14 "Phone control". Absent = On (and boot_ reports nothing
// to tell core); Off survives a reboot and is reported; On again leaves a record that
// reads back On; a record failing its CRC or version reads On and is kept untouched.
static void phone_control_survives_reboot_and_defaults_on(void) {
    pl_persist_init();
    uint8_t on = 9;
    assert(!pl_persist_boot_phone_control(&on) && on == 1);
    assert(!fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PHONE_CONTROL)));
    pl_persist_request_phone_control(1);
    pl_persist_execute_pending_phone_control_write();
    assert(!fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PHONE_CONTROL)) && "writing the default costs no flash write");

    pl_persist_request_phone_control(0);
    pl_persist_execute_pending_phone_control_write();
    assert(fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PHONE_CONTROL)));
    s_phone_control = 1; // reboot: drop RAM, keep flash
    pl_persist_init();
    on = 9;
    assert(pl_persist_boot_phone_control(&on) && on == 0);

    pl_persist_request_phone_control(1);
    pl_persist_execute_pending_phone_control_write();
    s_phone_control = 0;
    pl_persist_init();
    on = 9;
    assert(!pl_persist_boot_phone_control(&on) && on == 1);
}

static void phone_control_bad_record_reads_on_and_is_kept(void) {
    pl_persist_init();
    pl_persist_request_phone_control(0);
    pl_persist_execute_pending_phone_control_write();
    fake_tag_t *t = fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PHONE_CONTROL));
    assert(t && t->len == 4);
    uint8_t good[4];
    memcpy(good, t->data, 4);
    for (int field = 0; field < 2; field++) { // 0: version byte, 1: CRC
        uint8_t bad[4];
        memcpy(bad, good, 4);
        bad[field == 0 ? 0 : 2] ^= 0x40;
        fake_store(NULL, TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PHONE_CONTROL), bad, 4);
        s_phone_control = 0;
        pl_persist_init();
        uint8_t on = 9;
        assert(!pl_persist_boot_phone_control(&on) && on == 1);
        assert_tag_is(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PHONE_CONTROL), bad, 4);
    }
}

// pico-link-l838.22.17.1: PL:S:16, the approval migration marker. Absent = not migrated; marking
// writes one record that reads back; a bad CRC or version reads as not migrated (the migration
// is idempotent, so redoing it is safe); the marker must not look like a prior install to the
// USB class migration (PL:S:12 and up are not probed), nor disturb PL:S:14/15.
static void ble_approval_marker_roundtrip(void) {
    pl_persist_init();
    assert(!pl_persist_ble_approval_migrated());
    assert(!fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_APPROVAL_MIGRATED)));
    assert(PL_PERSIST_INDEX_BLE_APPROVAL_MIGRATED == 16u);
    assert(pl_persist_ble_approval_mark_migrated());
    fake_tag_t *t = fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_APPROVAL_MIGRATED));
    assert(t && t->len == 4);
    assert(pl_persist_ble_approval_migrated());
    assert(!fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_PHONE_CONTROL)));
    assert(!pl_persist_store_is_existing() && "the marker alone is not a prior install");
    uint8_t good[4];
    memcpy(good, t->data, 4);
    for (int field = 0; field < 2; field++) { // 0: version byte, 1: CRC
        uint8_t bad[4];
        memcpy(bad, good, 4);
        bad[field == 0 ? 0 : 2] ^= 0x40;
        fake_store(NULL, TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_APPROVAL_MIGRATED), bad, 4);
        assert(!pl_persist_ble_approval_migrated());
    }
    fake_store(NULL, TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_APPROVAL_MIGRATED), good, 4);
    assert(pl_persist_ble_approval_migrated());
}

// Bead pico-link-l838.22.18: PL:S:17, the LRU order of the approved phones' bond slots.
// Round trip, cap on load, n > 6 refused, a CRC or version failure reads as no order,
// and the record survives a re-init (reboot).
static void ble_phone_lru_roundtrip(void) {
    pl_persist_init();
    uint8_t out[8];
    assert(PL_PERSIST_INDEX_BLE_PHONE_LRU == 17u);
    assert(pl_persist_ble_phone_lru_load(out, sizeof(out)) == 0 && "absent = no order");
    const uint8_t order[4] = {3, 0, 2, 1};
    assert(pl_persist_ble_phone_lru_store(order, 4));
    memset(out, 0xEE, sizeof(out));
    assert(pl_persist_ble_phone_lru_load(out, sizeof(out)) == 4);
    assert(memcmp(out, order, 4) == 0);
    assert(out[4] == 0xEE && "load writes only n bytes");
    assert(pl_persist_ble_phone_lru_load(out, 2) == 2 && out[0] == 3 && out[1] == 0 && "cap limits the copy");
    const uint8_t seven[7] = {0, 1, 2, 3, 4, 5, 6};
    assert(!pl_persist_ble_phone_lru_store(seven, 7) && "n > 6 refused");
    assert(pl_persist_ble_phone_lru_load(out, sizeof(out)) == 4 && "a refused store leaves the old record");
    const uint8_t six[6] = {5, 4, 3, 2, 1, 0};
    assert(pl_persist_ble_phone_lru_store(six, 6));
    assert(pl_persist_ble_phone_lru_load(out, sizeof(out)) == 6 && memcmp(out, six, 6) == 0);
    pl_persist_init(); // reboot
    assert(pl_persist_ble_phone_lru_load(out, sizeof(out)) == 6 && memcmp(out, six, 6) == 0);
    fake_tag_t *t = fake_find(TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_PHONE_LRU));
    assert(t && t->len == 10);
    uint8_t good[10];
    memcpy(good, t->data, 10);
    for (int field = 0; field < 3; field++) { // 0: version, 1: an order byte (CRC covers it), 2: CRC
        uint8_t bad[10];
        memcpy(bad, good, 10);
        bad[field == 0 ? 0 : field == 1 ? 3 : 8] ^= 0x40;
        fake_store(NULL, TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_PHONE_LRU), bad, 10);
        assert(pl_persist_ble_phone_lru_load(out, sizeof(out)) == 0);
    }
    fake_store(NULL, TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_BLE_PHONE_LRU), good, 10);
    assert(pl_persist_ble_phone_lru_load(out, sizeof(out)) == 6);
}

// pico-link-2tc2.13: the codec pin and the supported set outlive a reboot,
// including a set noted before the device had a record.
static void codec_choice_survives_reboot(void) {
    pl_persist_init();
    uint8_t addr[6] = {1, 2, 3, 4, 5, 6};
    pl_persist_note_codecs(addr, 0x1e);
    (void)pl_persist_save_device_now(addr, true);
    pl_persist_request_device_settings(addr, PL_PERSIST_DEVICE_FIELD_CODEC_ID, 4, 0, 0);
    pl_persist_execute_pending_device_settings_write();

    // Reboot: drop the RAM state, keep flash.
    memset(s_slots, 0, sizeof(s_slots));
    memset(s_noted, 0, sizeof(s_noted));
    pl_persist_init();
    uint8_t pin = 0, codecs = 0;
    pl_persist_get_codec_prefs(addr, &pin, &codecs);
    assert(pin == 4 && codecs == 0x1e);
}

// pico-link-2tc2.14: a second device's noted set must not displace the first's
// before the first device gets its record.
static void noted_codecs_held_per_device(void) {
    pl_persist_init();
    uint8_t a[6] = {0xa1, 2, 3, 4, 5, 6};
    uint8_t b[6] = {0xb1, 2, 3, 4, 5, 6};
    pl_persist_note_codecs(a, 0x1e);
    pl_persist_note_codecs(b, 0x06);
    (void)pl_persist_save_device_now(a, true);
    (void)pl_persist_save_device_now(b, true);
    uint8_t pin = 0, codecs = 0;
    pl_persist_get_codec_prefs(a, &pin, &codecs);
    assert(codecs == 0x1e);
    pl_persist_get_codec_prefs(b, &pin, &codecs);
    assert(codecs == 0x06);
    // A re-note for the same device updates in place.
    pl_persist_note_codecs(a, 0x02);
    pl_persist_get_codec_prefs(a, &pin, &codecs);
    assert(codecs == 0x02);
    memset(s_noted, 0, sizeof(s_noted));
    s_noted_next = 0;
}

// pico-link-1ohg: forgetting a device drops its noted codec set; a re-pair
// without a fresh note must not inherit it.
static void forget_clears_noted_codecs(void) {
    pl_persist_init();
    uint8_t a[6] = {0xc1, 2, 3, 4, 5, 6};
    pl_persist_note_codecs(a, 0x1e);
    (void)pl_persist_save_device_now(a, true);
    assert(pl_persist_forget_device(a));
    (void)pl_persist_save_device_now(a, true);
    uint8_t pin = 0, codecs = 0xff;
    pl_persist_get_codec_prefs(a, &pin, &codecs);
    assert(codecs == 0);
    memset(s_noted, 0, sizeof(s_noted));
    s_noted_next = 0;
}

// pico-link-7n79: two slots holding one address merge into the earlier slot on
// load; the newer record's fields win, the older fills unset ones.
static void put_dev(uint8_t slot, const uint8_t addr[6], uint8_t codec, uint8_t q, uint16_t preset, uint8_t flags, uint32_t mru, const char *name) {
    pl_persist_device_record_t r;
    memset(&r, 0, sizeof(r));
    memcpy(r.addr, addr, 6);
    r.name_len = (uint8_t)strlen(name);
    memcpy(r.name, name, r.name_len);
    r.codec_id = codec;
    r.ldac_quality = q;
    r.preset_id = preset;
    r.flags = flags;
    r.mru_seq = mru;
    r.crc16 = pl_persist_crc16((const uint8_t *)&r, offsetof(pl_persist_device_record_t, crc16));
    fake_store(NULL, TAG(PL_PERSIST_KIND_DEVICE, slot), (const uint8_t *)&r, sizeof(r));
}

// Bead pico-link-f1rf.6: flags bit 7 = LDAC_96K_SEEN, beside LDAC_SEEN (bit 0) and
// the codec set (bits 1-6). An older record without it reads false; a noted 96k
// plus an LDAC pairing write sets it and keeps every other bit; a write without
// the note keeps what was stored and a non-LDAC write never sets it.
static void ldac_96k_flag_round_trips_and_keeps_the_codec_bits(void) {
    uint8_t a[6] = {0x02, 0x00, 0x00, 0x00, 0x00, 0xfe};
    uint8_t b[6] = {9, 9, 9, 9, 9, 9};
    put_marker(1);
    put_dev(0, a, 0, 0, 0, 0x01 | 0x1e, 5, "Buds"); // seen + codecs, no 96k bit (older)
    pl_persist_init();
    assert(s_slots[0].ldac_seen && !s_slots[0].ldac_96k && s_slots[0].codecs == 0x1e);
    assert(!pl_persist_get_ldac_96k(a));
    // A non-LDAC write with a stray note must not set the bit.
    pl_persist_note_ldac_96k(a);
    (void)pl_persist_save_device_now(a, false);
    assert(!pl_persist_get_ldac_96k(a));
    // LDAC + note sets it, codecs and LDAC_SEEN ride along.
    pl_persist_note_ldac_96k(a);
    (void)pl_persist_save_device_now(a, true);
    assert(pl_persist_get_ldac_96k(a) && s_slots[0].ldac_seen && s_slots[0].codecs == 0x1e);
    pl_persist_device_record_t r;
    memcpy(&r, fake_find(TAG(PL_PERSIST_KIND_DEVICE, 0))->data, sizeof(r));
    assert(r.flags == (0x80 | 0x01 | 0x1e));
    // A later LDAC write without a note keeps it (never cleared).
    (void)pl_persist_save_device_now(a, true);
    assert(pl_persist_get_ldac_96k(a));
    // The note is consumed by one write and keyed by address: b does not get a's.
    pl_persist_note_ldac_96k(a);
    (void)pl_persist_save_device_now(b, true);
    assert(!pl_persist_get_ldac_96k(b));
    // Survives a reboot.
    memset(s_slots, 0, sizeof(s_slots));
    pl_persist_init();
    assert(pl_persist_get_ldac_96k(a) && !pl_persist_get_ldac_96k(b));
    // Forget removes the record and with it the bit.
    assert(pl_persist_forget_device(a));
    assert(!pl_persist_get_ldac_96k(a));
}

static void duplicate_slots_merge_on_load(void) {
    uint8_t a[6] = {0x02, 0x00, 0x00, 0x00, 0x00, 0xfe};
    uint8_t b[6] = {9, 9, 9, 9, 9, 9};
    put_marker(1);
    put_dev(0, a, 4, 0, 0, 0x01, 5, "");            // older: pin + ldac_seen
    put_dev(1, b, 0, 0, 0, 0, 6, "Other");
    put_dev(2, a, 0, 2, 7, 0x1e, 9, "Buds");        // newer: quality, preset, codecs
    pl_persist_init();
    assert(pl_persist_boot_device_count() == 2);
    assert(fake_find(TAG(PL_PERSIST_KIND_DEVICE, 2)) == NULL);
    assert(fake_find(TAG(PL_PERSIST_KIND_DEVICE, 0)) != NULL);
    uint8_t pin = 0, codecs = 0, codec_id = 0, q = 0;
    pl_persist_get_codec_prefs(a, &pin, &codecs);
    assert(pin == 4 && codecs == 0x1e);
    assert(pl_persist_get_device_settings(a, &codec_id, &q) && q == 2);
    assert(s_slots[0].preset_id == 7 && s_slots[0].mru_seq == 9 && s_slots[0].ldac_seen);
    assert(s_slots[0].name_len == 4 && memcmp(s_slots[0].name, "Buds", 4) == 0);
    assert(s_next_mru_seq == 10);
    assert(s_link_keys_dropped == 0); // link key untouched
    // Merged record persisted: a second boot sees one slot and no more merging.
    memset(s_slots, 0, sizeof(s_slots));
    pl_persist_init();
    assert(pl_persist_boot_device_count() == 2);
    pl_persist_get_codec_prefs(a, &pin, &codecs);
    assert(pin == 4 && codecs == 0x1e);
}

static void run(const char *name, void (*scenario)(void)) {
    fflush(stdout);
    pid_t pid = fork(); // fresh persist.c statics per scenario
    assert(pid >= 0);
    if (pid == 0) {
        scenario();
        _exit(0);
    }
    int status;
    assert(waitpid(pid, &status, 0) == pid);
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        fprintf(stderr, "FAIL %s\n", name);
        _exit(1);
    }
    fprintf(stdout, "ok %s\n", name);
}

// Builds a PL:S:9 record of `len` bytes (5 = v1, 6 = v2/v3) with a valid CRC.
static void put_s9(uint8_t version, uint8_t bright, uint8_t third, uint8_t speed, int len) {
    uint32_t s9 = TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_SAVER_EXTRAS);
    uint8_t r[6] = {version, bright, third, speed, 0, 0};
    if (len == 5) {
        uint16_t crc = pl_persist_crc16(r, 3);
        r[3] = (uint8_t)(crc & 0xFF);
        r[4] = (uint8_t)(crc >> 8);
    } else {
        uint16_t crc = pl_persist_crc16(r, 4);
        r[4] = (uint8_t)(crc & 0xFF);
        r[5] = (uint8_t)(crc >> 8);
    }
    fake_store(NULL, s9, r, (uint32_t)len);
}

// Aurora S5 (sube.9, speed sube.15, per-link-state types sube.17): PL:S:9 v3 is
// written on the first display write (it pins the migration), then only on change.
static void saver_extras_round_trip(void) {
    uint32_t s9 = TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_SAVER_EXTRAS);
    put_store(1);
    pl_persist_init();
    assert(!fake_find(s9));
    // The first write against an absent record always writes v3 (6 bytes).
    pl_persist_request_display_settings(1, 600, 0, 1, 0);
    pl_persist_execute_pending_display_settings_write();
    assert(fake_find(s9) && fake_find(s9)->len == 6 && fake_find(s9)->data[0] == 3 && fake_find(s9)->data[2] == 1);
    // A speed-only change rewrites it.
    pl_persist_request_display_settings(1, 600, 0, 1, 3);
    pl_persist_execute_pending_display_settings_write();
    assert(fake_find(s9)->data[3] == 3);
    // A changed set round-trips a reboot: Aurora while disconnected, Dim connected.
    pl_persist_request_display_settings(3, 1800, 40, 2, 2);
    pl_persist_execute_pending_display_settings_write();
    pl_persist_init();
    uint8_t mode, bright, connected, speed;
    uint16_t timeout_s;
    assert(pl_persist_boot_display_settings(&mode, &timeout_s, &bright, &connected, &speed));
    assert(mode == 3 && timeout_s == 1800 && bright == 40 && connected == 2 && speed == 2);
}

// The migration table (type, scope) -> (disconnected, connected).
static void scope_migration_table(void) {
    uint8_t d, c;
    pl_persist_migrate_scope(3, 0, &d, &c);
    assert(d == 3 && c == 3);
    pl_persist_migrate_scope(3, 1, &d, &c);
    assert(d == 3 && c == 2); // Disconnected-only: connected falls back to Dim
    pl_persist_migrate_scope(3, 2, &d, &c);
    assert(d == 2 && c == 3);
    pl_persist_migrate_scope(3, 9, &d, &c);
    assert(d == 3 && c == 3);
    for (uint8_t scope = 0; scope <= 2; scope++) {
        pl_persist_migrate_scope(1, scope, &d, &c);
        assert(d == 1 && c == 1); // the scope never applied to Black
        pl_persist_migrate_scope(2, scope, &d, &c);
        assert(d == 2 && c == 2);
    }
}

// A version-1 PL:S:9 (5 bytes, scope, before Speed) still loads and migrates;
// the first write pins a v3 record.
static void saver_extras_v1_record_still_reads(void) {
    uint32_t s9 = TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_SAVER_EXTRAS);
    put_store(1);
    // The store's PL:S:0 type is Dim (2); make it Aurora (3) with the record
    // below by writing through the public path first, then replacing PL:S:9.
    pl_persist_init();
    pl_persist_request_display_settings(3, 60, 0, 3, 0);
    pl_persist_execute_pending_display_settings_write();
    put_s9(1, 60, 1, 0, 5); // scope 1 = Disconnected only
    pl_persist_init();
    uint8_t mode, bright = 0xFF, connected = 0xFF, speed = 0xFF;
    uint16_t timeout_s;
    assert(pl_persist_boot_display_settings(&mode, &timeout_s, &bright, &connected, &speed));
    assert(mode == 3 && connected == 2 && bright == 60 && speed == 0);
    // Init alone leaves the legacy record untouched.
    assert(fake_find(s9)->len == 5);
    // Changing only the disconnected type now writes v3, so a reboot does not re-migrate over it.
    pl_persist_request_display_settings(1, 60, 60, 2, 0);
    pl_persist_execute_pending_display_settings_write();
    assert(fake_find(s9)->len == 6 && fake_find(s9)->data[0] == 3);
    pl_persist_init();
    assert(pl_persist_boot_display_settings(&mode, &timeout_s, &bright, &connected, &speed));
    assert(mode == 1 && connected == 2);
    // A corrupt v1 record is ignored (scope 0: both follow mode).
    pl_persist_request_display_settings(3, 60, 0, 3, 0);
    pl_persist_execute_pending_display_settings_write();
    put_s9(1, 60, 1, 0, 5);
    fake_find(s9)->data[3] ^= 0xFF;
    pl_persist_init();
    assert(pl_persist_boot_display_settings(&mode, &timeout_s, &bright, &connected, &speed));
    assert(bright == 0 && mode == 3 && connected == 3 && speed == 0);
}

// A version-2 PL:S:9 (6 bytes, scope + speed) migrates and keeps its speed.
static void saver_extras_v2_record_migrates(void) {
    uint32_t s9 = TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_SAVER_EXTRAS);
    put_store(1);
    pl_persist_init();
    pl_persist_request_display_settings(3, 1800, 0, 3, 0);
    pl_persist_execute_pending_display_settings_write();
    put_s9(2, 40, 2, 3, 6); // scope 2 = Connected only, speed 3
    pl_persist_init();
    uint8_t mode, bright, connected, speed;
    uint16_t timeout_s;
    assert(pl_persist_boot_display_settings(&mode, &timeout_s, &bright, &connected, &speed));
    assert(mode == 2 && connected == 3 && bright == 40 && speed == 3 && timeout_s == 1800);
    assert(fake_find(s9)->data[0] == 2);
}

// pico-link-g40i.13: pairing while the host plays was only staged in RAM (one
// slot), so it was lost at reboot and the next connect overwrote it.
static void pairing_while_host_streams_survives_reboot(void) {
    s_usb_streaming = true;
    pl_persist_init();
    uint8_t first[6] = {1, 2, 3, 4, 5, 6}, second[6] = {6, 5, 4, 3, 2, 1};
    assert(pl_persist_save_device_now(first, true) == PL_PERSIST_WRITE_OK);
    assert(pl_persist_save_device_now(second, false) == PL_PERSIST_WRITE_OK);

    memset(s_slots, 0, sizeof(s_slots));
    pl_persist_init();
    assert(pl_persist_boot_device_count() == 2);
}

// A staged MRU bump must not bring a forgotten device back.
static void forget_drops_the_staged_save(void) {
    pl_persist_init();
    uint8_t addr[6] = {1, 2, 3, 4, 5, 6};
    (void)pl_persist_save_device_now(addr, false);
    pl_persist_request_save_device(addr, NULL, 0);
    assert(pl_persist_forget_device(addr));
    (void)pl_persist_execute_pending_write();

    memset(s_slots, 0, sizeof(s_slots));
    pl_persist_init();
    assert(pl_persist_boot_device_count() == 0);
}

// --- Bead pico-link-53wk.2: PL:S:12 boot path in the real persist.c. ---
static uint32_t uc_tag(void) { return TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_CLASS); }

static void put_uc(uint8_t version, uint8_t committed, uint8_t trial, uint8_t attempts, uint8_t result, bool good_crc, int pad) {
    uint8_t r[16] = {version, committed, trial, attempts, result};
    uint16_t crc = pl_persist_crc16(r, 5);
    r[5] = (uint8_t)(good_crc ? crc : crc ^ 0x55);
    r[6] = (uint8_t)((good_crc ? crc : crc ^ 0x55) >> 8);
    fake_store(NULL, uc_tag(), r, (uint32_t)(7 + pad));
}

static bool s_boot_hi;
static uint8_t uc_boot(bool *trial) { return pl_persist_usb_class_boot(trial, false, &s_boot_hi); }
static uint32_t uh_tag(void) { return TAG(PL_PERSIST_KIND_SETTINGS, PL_PERSIST_INDEX_USB_HIRES); }
static void put_uh(uint8_t version, uint8_t on, uint8_t pending, bool good_crc, int pad) {
    uint8_t r[16] = {version, on, pending};
    uint16_t crc = pl_persist_crc16(r, 3);
    r[3] = (uint8_t)(good_crc ? crc : crc ^ 0x55);
    r[4] = (uint8_t)((good_crc ? crc : crc ^ 0x55) >> 8);
    fake_store(NULL, uh_tag(), r, (uint32_t)(5 + pad));
}

static void uc_virgin_store_gets_default(void) {
    pl_persist_open();
    bool trial = true;
    assert(uc_boot(&trial) == PL_USB_UAC_DEFAULT && !trial);
    assert(fake_find(uc_tag()) && fake_find(uc_tag())->len == 7);
    // Written once; a second boot reads it back with no change.
    fake_tag_t before[FAKE_TAGS];
    memcpy(before, s_flash, sizeof(s_flash));
    assert(uc_boot(&trial) == PL_USB_UAC_DEFAULT);
    assert(memcmp(before, s_flash, sizeof(s_flash)) == 0);
}

// Each tag family that proves a prior install pins an absent record to UAC2.
static void uc_existing_probe(void) {
    struct { uint8_t kind, idx; } probes[] = {{PL_PERSIST_KIND_MARKER, 0}, {PL_PERSIST_KIND_SETTINGS, 0}, {PL_PERSIST_KIND_SETTINGS, 11},
                                              {PL_PERSIST_KIND_DEVICE, 0}, {PL_PERSIST_KIND_DEVICE, PL_PERSIST_DEVICE_SLOTS - 1},
                                              {PL_PERSIST_KIND_PRESET, 0}, {PL_PERSIST_KIND_PRESET, PL_PERSIST_PRESET_SLOTS - 1}};
    pl_persist_open();
    for (unsigned i = 0; i < sizeof(probes) / sizeof(probes[0]); i++) {
        memset(s_flash, 0, sizeof(s_flash));
        uint8_t b = 1;
        fake_store(NULL, TAG(probes[i].kind, probes[i].idx), &b, 1);
        assert(pl_persist_store_is_existing());
    }
    // PL:S:12 itself, and BTstack's own tags, do not count.
    memset(s_flash, 0, sizeof(s_flash));
    put_uc(1, 1, 0, 0, 0, true, 0);
    uint8_t b = 1;
    fake_store(NULL, 0x42544C00u, &b, 1);
    assert(!pl_persist_store_is_existing());
    // An existing install without a record is pinned to UAC2 and the pin is written.
    memset(s_flash, 0, sizeof(s_flash));
    put_store(1);
    bool trial = true;
    assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial);
    assert(fake_find(uc_tag()));
}

#if PL_HIRES_USB
// bead pico-link-f1rf.16.8: the old class 3 migrates to class 2 + toggle on, through the real
// persist.c; the rewrite is idempotent and PL:S:15 is written before PL:S:12.
static void uc_legacy_class_3_migrates(void) {
    pl_persist_open();
    bool trial = true;
    memset(s_flash, 0, sizeof(s_flash));
    put_uc(1, 3, 0, 0, 0, true, 0);
    assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial && s_boot_hi);
    fake_tag_t *t = fake_find(uc_tag());
    assert(t && t->data[1] == 2 && t->data[2] == 0);
    fake_tag_t *h = fake_find(uh_tag());
    assert(h && h->len == 5 && h->data[0] == 1 && h->data[1] == 1 && h->data[2] == 0);
    // Rerun: nothing more to do, same answer.
    fake_tag_t b12 = *fake_find(uc_tag()), b15 = *fake_find(uh_tag());
    assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial && s_boot_hi);
    assert(memcmp(&b12, fake_find(uc_tag()), sizeof(b12)) == 0 && memcmp(&b15, fake_find(uh_tag()), sizeof(b15)) == 0);
    // A pending trial of 3 from class 2: a trial of (2, 96 kHz on) with attempt 1 recorded.
    memset(s_flash, 0, sizeof(s_flash));
    put_uc(1, 2, 3, 0, 0, true, 0);
    assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && trial && s_boot_hi);
    t = fake_find(uc_tag());
    assert(t && t->data[1] == 2 && t->data[2] == 2 && t->data[3] == 1);
    h = fake_find(uh_tag());
    assert(h && h->data[1] == 0 && h->data[2] == 2); // on 0, pending ON
}

// A toggle on in PL:S:15 is read; a foreign (newer / corrupt-length) record is kept and the
// toggle reads off; a virgin store creates no PL:S:15.
static void uc_hires_record_kinds(void) {
    pl_persist_open();
    bool trial;
    memset(s_flash, 0, sizeof(s_flash));
    put_uc(1, 2, 0, 0, 0, true, 0);
    put_uh(1, 1, 0, true, 0);
    assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial && s_boot_hi);
    memset(s_flash, 0, sizeof(s_flash));
    put_uc(1, 2, 0, 0, 0, true, 0);
    put_uh(2, 1, 0, true, 0); // newer version: kept, toggle off
    fake_tag_t before = *fake_find(uh_tag());
    assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial && !s_boot_hi);
    assert(memcmp(&before, fake_find(uh_tag()), sizeof(before)) == 0);
    memset(s_flash, 0, sizeof(s_flash));
    assert(uc_boot(&trial) == PL_USB_UAC_DEFAULT && !s_boot_hi);
    assert(fake_find(uh_tag()) == NULL);
}
#else
// Without the toggle the image never reads or writes PL:S:15 and a stored class 3 is a kept unknown class.
static void uc_no_hires_leaves_s15_alone(void) {
    pl_persist_open();
    bool trial;
    memset(s_flash, 0, sizeof(s_flash));
    put_uc(1, 2, 0, 0, 0, true, 0);
    put_uh(1, 1, 0, true, 0);
    fake_tag_t before = *fake_find(uh_tag());
    assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial && !s_boot_hi);
    assert(memcmp(&before, fake_find(uh_tag()), sizeof(before)) == 0);
}
#endif

static void uc_crc_and_length_corruption_is_rewritten(void) {
    pl_persist_open();
    bool trial;
    // Bad CRC, truncated, version 0: each is corruption -> pinned UAC2 and rewritten as v1.
    for (int k = 0; k < 3; k++) {
        memset(s_flash, 0, sizeof(s_flash));
        if (k == 0) put_uc(1, 1, 0, 0, 0, false, 0);
        if (k == 1) put_uc(1, 1, 0, 0, 0, true, -2);
        if (k == 2) put_uc(0, 1, 0, 0, 0, true, 0);
        trial = true;
        assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial);
        fake_tag_t *t = fake_find(uc_tag());
        assert(t && t->len == 7 && t->data[0] == 1 && t->data[1] == 2);
    }
}

// A record from newer firmware is never rewritten; this boot runs UAC2.
static void uc_foreign_record_is_kept(void) {
    pl_persist_open();
    bool trial = true;
    for (int k = 0; k < 2; k++) {
        memset(s_flash, 0, sizeof(s_flash));
        if (k == 0) put_uc(2, 1, 0, 0, 0, true, 0);  // newer version
        if (k == 1) put_uc(1, 1, 0, 0, 0, true, 5);  // longer
        fake_tag_t before = *fake_find(uc_tag());
        assert(uc_boot(&trial) == PL_UC_CLASS_UAC2 && !trial);
        assert(memcmp(&before, fake_find(uc_tag()), sizeof(before)) == 0);
    }
}

// A valid (CRC-good, v1) record holding a class from newer firmware (3 = Hi-res)
// after a downgrade: UAC2 this boot, record byte-identical (bead pico-link-f1rf.2).
// With PL_HIRES_USB the same holds for 4, the first class beyond Hi-res; 3 is then
// a migrated legacy class (uc_legacy_class_3_migrates above).
#define UC_FUTURE (PL_HIRES_USB ? 4 : 3)
static void uc_unknown_class_value_is_kept(void) {
    pl_persist_open();
    bool trial = true;
    for (int k = 0; k < 2; k++) {
        memset(s_flash, 0, sizeof(s_flash));
        if (k == 0) put_uc(1, UC_FUTURE, 0, 0, 0, true, 0);  // committed = future class
        if (k == 1) put_uc(1, 1, UC_FUTURE, 0, 0, true, 0);  // committed UAC1, trial = future class
        fake_tag_t before = *fake_find(uc_tag());
        assert(uc_boot(&trial) == (k == 0 ? PL_UC_CLASS_UAC2 : PL_UC_CLASS_UAC1) && !trial);
        assert(memcmp(&before, fake_find(uc_tag()), sizeof(before)) == 0);
    }
}

static void uc_valid_trial_counts_attempts(void) {
    pl_persist_open();
    bool trial = false;
    put_uc(1, 2, 1, 0, 0, true, 0);
    assert(uc_boot(&trial) == 1 && trial);
    assert(fake_find(uc_tag())->data[3] == 1);
    assert(uc_boot(&trial) == 1 && trial && fake_find(uc_tag())->data[3] == 2);
    assert(uc_boot(&trial) == 2 && !trial); // reverted
    assert(fake_find(uc_tag())->data[2] == 0 && fake_find(uc_tag())->data[4] == 2);
}

// The attempt cannot be recorded: no trial this boot, flash untouched, forever.
static void uc_failed_attempt_write_means_no_trial(void) {
    pl_persist_open();
    bool trial = true;
    put_uc(1, 2, 1, 0, 0, true, 0);
    fake_tag_t before = *fake_find(uc_tag());
    s_store_fail_tag_mask = 1;
    for (int i = 0; i < 4; i++) {
        trial = true;
        assert(uc_boot(&trial) == 2 && !trial);
        assert(memcmp(&before, fake_find(uc_tag()), sizeof(before)) == 0);
    }
    // A failed migration pin still boots the safe class.
    memset(s_flash, 0, sizeof(s_flash));
    put_store(1);
    trial = true;
    assert(uc_boot(&trial) == 2 && !trial);
    // Restore the store.
    s_store_fail_tag_mask = 0;
}

int main(void) {
    run("current schema loads, flash untouched", current_schema_loads_unchanged);
    run("downgrade from schema 2 preserves everything", downgrade_from_schema_2);
    run("older schema with no migration is preserved", unmigratable_older_schema);
    run("unknown preset version is kept", unknown_preset_version_is_kept);
    run("preset saved before any device survives reboot", preset_saved_before_any_device_survives_reboot);
    run("marker-less presets are recovered", markerless_presets_are_recovered);
    run("now playing settings survive reboot", np_settings_survive_reboot);
    run("usb hide survives reboot and defaults off", usb_hide_survives_reboot_and_defaults_off);
    run("usb hide: a bad record reads off and is kept", usb_hide_bad_record_reads_off_and_is_kept);
    run("phone control survives reboot and defaults on", phone_control_survives_reboot_and_defaults_on);
    run("phone control: a bad record reads on and is kept", phone_control_bad_record_reads_on_and_is_kept);
    run("ble approval marker PL:S:16 round trip", ble_approval_marker_roundtrip);
    run("ble phone LRU PL:S:17 round trip", ble_phone_lru_roundtrip);
    run("codec_choice_survives_reboot", codec_choice_survives_reboot);
    run("noted_codecs_held_per_device", noted_codecs_held_per_device);
    run("forget_clears_noted_codecs", forget_clears_noted_codecs);
    run("duplicate slots merge on load", duplicate_slots_merge_on_load);
    run("ldac 96k flag round trips", ldac_96k_flag_round_trips_and_keeps_the_codec_bits);
    run("saver extras round trip", saver_extras_round_trip);
    run("saver extras v1 record still reads", saver_extras_v1_record_still_reads);
    run("saver extras v2 record migrates", saver_extras_v2_record_migrates);
    run("scope migration table", scope_migration_table);
    run("pairing while host streams survives reboot", pairing_while_host_streams_survives_reboot);
    run("forget drops the staged save", forget_drops_the_staged_save);
    run("usb class: virgin store gets the default", uc_virgin_store_gets_default);
    run("usb class: existing-install probe", uc_existing_probe);
    run("usb class: crc/length corruption is rewritten", uc_crc_and_length_corruption_is_rewritten);
    run("usb class: foreign record is kept", uc_foreign_record_is_kept);
    run("usb class: unknown class value is kept", uc_unknown_class_value_is_kept);
#if PL_HIRES_USB
    run("usb class: legacy class 3 migrates", uc_legacy_class_3_migrates);
    run("usb class: PL:S:15 record kinds", uc_hires_record_kinds);
#else
    run("usb class: no toggle leaves PL:S:15 alone", uc_no_hires_leaves_s15_alone);
#endif
    run("usb class: trial counts attempts then reverts", uc_valid_trial_counts_attempts);
    run("usb class: failed attempt write means no trial", uc_failed_attempt_write_means_no_trial);
    return 0;
}
