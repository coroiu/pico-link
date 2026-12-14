// Pico Link firmware -- pure matching of a remote's SEPs against the codec
// table (bead pico-link-2tc2.6). Header only, no BTstack, so a host test can
// include the real code.
#ifndef PICO_LINK_CODEC_NEGOTIATE_H
#define PICO_LINK_CODEC_NEGOTIATE_H

#include <string.h>

#include "codec_table.h"

// Vendor ID (4) + vendor codec ID (2): enough to identify a vendor codec.
// Anything beyond that is the matching row's own business to check.
#define PL_CODEC_VENDOR_IDENTITY_LEN 6
#define PL_CODEC_REMOTE_INFO_MAX 16

// What the remote offered for one table row.
typedef struct {
    bool offered;
    uint8_t remote_seid;
    uint8_t info_len;
    uint8_t info[PL_CODEC_REMOTE_INFO_MAX];
} pl_codec_remote_sep_t;

// Records one remote vendor SEP in the slot of the row with the same vendor
// identity; `seps` is indexed like `table`. The first SEP per row wins.
// Returns the row index, or -1 if nothing was recorded.
static inline int pl_codec_record_vendor_sep(
    pl_codec_t *const *table, size_t count, pl_codec_remote_sep_t *seps, uint8_t remote_seid, const uint8_t *info,
    uint16_t info_len
) {
    if (info == NULL || info_len < PL_CODEC_VENDOR_IDENTITY_LEN) {
        return -1;
    }
    uint32_t vendor_id =
        (uint32_t)info[0] | ((uint32_t)info[1] << 8) | ((uint32_t)info[2] << 16) | ((uint32_t)info[3] << 24);
    uint16_t vendor_codec_id = (uint16_t)((uint32_t)info[4] | ((uint32_t)info[5] << 8));
    for (size_t i = 0; i < count; i++) {
        // vendor_id 0 marks a non-vendor row (SBC).
        if (table[i]->vendor_id == 0 || table[i]->vendor_id != vendor_id ||
            table[i]->vendor_codec_id != vendor_codec_id) {
            continue;
        }
        if (seps[i].offered) {
            return -1;
        }
        seps[i].offered = true;
        seps[i].remote_seid = remote_seid;
        seps[i].info_len = (uint8_t)(info_len < PL_CODEC_REMOTE_INFO_MAX ? info_len : PL_CODEC_REMOTE_INFO_MAX);
        memcpy(seps[i].info, info, seps[i].info_len);
        return (int)i;
    }
    return -1;
}

// Index of the most preferred row the remote offered; 0 if it offered none.
// SBC is not a vendor codec, so its offer is passed in separately.
static inline size_t pl_codec_first_offered_row(
    pl_codec_t *const *table, size_t count, const pl_codec_remote_sep_t *seps, uint8_t sbc_codec_type, bool sbc_offered
) {
    for (size_t i = 0; i < count; i++) {
        if (table[i]->avdtp_codec_type == sbc_codec_type ? sbc_offered : seps[i].offered) {
            return i;
        }
    }
    return 0;
}

// Bit `codec_id` set for every row both sides support: the remote offered it
// and, for a vendor codec, the row accepts what was offered.
static inline uint8_t pl_codec_offered_mask(
    pl_codec_t *const *table, size_t count, const pl_codec_remote_sep_t *seps, uint8_t sbc_codec_type, bool sbc_offered
) {
    uint8_t mask = 0;
    for (size_t i = 0; i < count; i++) {
        bool usable;
        if (table[i]->avdtp_codec_type == sbc_codec_type) {
            usable = sbc_offered;
        } else {
            const uint8_t *config = NULL;
            usable = seps[i].offered && table[i]->select_config != NULL &&
                     table[i]->select_config(seps[i].info, seps[i].info_len, &config) != 0;
        }
        if (usable) {
            mask |= (uint8_t)(1u << table[i]->codec_id);
        }
    }
    return mask;
}

#endif // PICO_LINK_CODEC_NEGOTIATE_H
