// Host stand-ins for the pico-sdk/BTstack declarations persist.c uses, so
// test_persist_schema_preserve.c can compile the real file. Not a model of
// either library beyond what that test needs.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define XIP_BASE 0u
#define PICO_FLASH_BANK_STORAGE_OFFSET UINT32_MAX
static inline void tight_loop_contents(void) {}
static inline uint32_t save_and_disable_interrupts(void) { return 0; }
static inline void restore_interrupts(uint32_t state) { (void)state; }
static inline uint64_t time_us_64(void) { return 0; }

typedef struct {
    int (*get_tag)(void *context, uint32_t tag, uint8_t *buffer, uint32_t buffer_size);
    int (*store_tag)(void *context, uint32_t tag, const uint8_t *data, uint32_t data_size);
    void (*delete_tag)(void *context, uint32_t tag);
} btstack_tlv_t;
typedef struct { int unused; } btstack_tlv_flash_bank_t;
typedef struct { int unused; } btstack_link_key_db_t;
// Only the two members persist.c's bank probe uses (pico-link-l838.14);
// the real type has get_size/get_alignment/write as well.
typedef struct {
    void (*read)(void *context, int bank, uint32_t offset, uint8_t *buffer, uint32_t size);
    void (*erase)(void *context, int bank);
} hal_flash_bank_t;

const btstack_tlv_t *btstack_tlv_flash_bank_init_instance(btstack_tlv_flash_bank_t *context, const hal_flash_bank_t *bank, void *bank_context);
const hal_flash_bank_t *pico_flash_bank_instance(void);
void btstack_tlv_set_instance(const btstack_tlv_t *impl, void *context);
const btstack_link_key_db_t *btstack_link_key_db_tlv_get_instance(const btstack_tlv_t *impl, void *context);
void hci_set_link_key_db(const btstack_link_key_db_t *db);
void gap_drop_link_key_for_bd_addr(uint8_t *addr);
