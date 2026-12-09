// ESP32 ROM-loader guarded proxy: the pure parts (bead pico-link-zj1c.15, ESP-3).
// Design: .planning/design/2026-12-08-esp32-update.md sec 3.2 steps 3-5.
// Host-tested (tests/test_esp_rom_proxy_logic.c); no SDK or TinyUSB includes.
//
// The browser builds ESP ROM command packets; the RP checks every one against
// this allow-list before a single byte reaches the ESP32, SLIP-frames it, and
// returns the decoded ROM response. Nothing here can be talked out of a rule by
// the page. What the rules buy (design sec 3.2 step 4):
//   - WRITE_REG (eFuse burn) and MEM_* (run code in ESP RAM) are refused, so the
//     ESP32 cannot be permanently damaged through this path.
//   - Flash writes are confined to three regions and are strictly sequential.
//   - The app region additionally needs a passing PRECHECK of its first 1 KiB.
//   - FLASH_END may never reboot/run the chip; only EXIT resets it.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

// ---- ROM packet layout (host -> ESP): dir=0x00, op, size(le16), checksum(le32), data[size].
#define PL_ROM_HDR_LEN 8u
#define PL_ROM_OP_FLASH_BEGIN 0x02u
#define PL_ROM_OP_FLASH_DATA 0x03u
#define PL_ROM_OP_FLASH_END 0x04u
#define PL_ROM_OP_MEM_BEGIN 0x05u
#define PL_ROM_OP_MEM_END 0x06u
#define PL_ROM_OP_MEM_DATA 0x07u
#define PL_ROM_OP_SYNC 0x08u
#define PL_ROM_OP_WRITE_REG 0x09u
#define PL_ROM_OP_READ_REG 0x0Au
#define PL_ROM_OP_SPI_SET_PARAMS 0x0Bu
#define PL_ROM_OP_SPI_ATTACH 0x0Du
#define PL_ROM_OP_READ_FLASH_SLOW 0x0Eu
#define PL_ROM_OP_CHANGE_BAUDRATE 0x0Fu
#define PL_ROM_OP_SPI_FLASH_MD5 0x13u

#define PL_ROM_CHECKSUM_SEED 0xEFu
#define PL_ROM_FLASH_BLOCK 1024u // the only block size accepted (esptool's ROM default)
#define PL_ROM_FLASH_DATA_HDR 16u // size, seq, 0, 0

// Largest host packet: header + FLASH_DATA (16 + 1024).
#define PL_ROM_CMD_MAX (PL_ROM_HDR_LEN + PL_ROM_FLASH_DATA_HDR + PL_ROM_FLASH_BLOCK)
// Largest decoded ROM response we keep (READ_FLASH_SLOW 64 + framing + status).
#define PL_ROM_RESP_MAX 160u

#define PL_ROM_CHIP_MAGIC_REG 0x40001000u
#define PL_ROM_CHIP_MAGIC_ESP32 0x00f01d83u

// Approved flash regions. FLASH_BEGIN's erase size must fit the region.
#define PL_ROM_REGION_BOOT_OFF 0x1000u
#define PL_ROM_REGION_BOOT_MAX 0x7000u  // 28 KiB, up to the partition table
#define PL_ROM_REGION_PT_OFF 0x8000u
#define PL_ROM_REGION_PT_MAX 0x1000u    // one sector (the table itself is 3 KiB)
#define PL_ROM_REGION_APP_OFF 0x10000u
#define PL_ROM_REGION_APP_MAX 0x100000u // 1 MiB factory partition
#define PL_ROM_FLASH_SIZE_MAX 0x1000000u // reads (MD5/slow) stay inside 16 MiB

// Why a request was refused / failed. Also the `err` byte of the ROM_RESP header.
typedef enum {
    PL_PX_OK = 0,
    PL_PX_BAD_LENGTH = 1,
    PL_PX_OP_NOT_ALLOWED = 2,
    PL_PX_BAD_CHECKSUM = 3,
    PL_PX_BAD_ARG = 4,
    PL_PX_REGION = 5,
    PL_PX_NO_PRECHECK = 6,
    PL_PX_FIRST_BLOCK_MISMATCH = 7,
    PL_PX_NO_SESSION = 8,
    PL_PX_BAD_SEQ = 9,
    PL_PX_END_REBOOT_REFUSED = 10,
    PL_PX_PC_LENGTH = 11,
    PL_PX_PC_MAGIC = 12,
    PL_PX_PC_CHIP = 13,
    PL_PX_PC_APPDESC = 14,
    PL_PX_PC_PROJECT = 15,
    PL_PX_PC_BAUD = 16,
    PL_PX_ROM_TIMEOUT = 20,
    PL_PX_ROM_BAD_FRAME = 21,
    PL_PX_ROM_STATUS = 22, // the ROM answered with a non-zero status; payload returned
    PL_PX_NO_COPROCESSOR = 23,
    PL_PX_BUSY = 24,
    PL_PX_BAD_STRAPS = 25,
    PL_PX_RECORD = 26, // the in-progress record could not be written; FLASH_BEGIN not forwarded
} pl_px_err_t;

static inline uint16_t pl_rom_rd16(const uint8_t *p) { return (uint16_t)(p[0] | (p[1] << 8)); }
static inline uint32_t pl_rom_rd32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

// ---- SLIP ----
#define PL_SLIP_END 0xC0u
#define PL_SLIP_ESC 0xDBu
#define PL_SLIP_ESC_END 0xDCu
#define PL_SLIP_ESC_ESC 0xDDu

// Bytes needed to SLIP-frame `len` bytes at worst (every byte escaped + 2 ENDs).
#define PL_SLIP_MAX_ENCODED(len) (2u * (len) + 2u)

// Encodes `in` as one frame (END ... END) into `out`. Returns the encoded length,
// or 0 if `out_cap` is too small.
static inline size_t pl_slip_encode(const uint8_t *in, size_t len, uint8_t *out, size_t out_cap) {
    size_t n = 0;
    if (out_cap < 1) {
        return 0;
    }
    out[n++] = PL_SLIP_END;
    for (size_t i = 0; i < len; i++) {
        const uint8_t b = in[i];
        const size_t need = (b == PL_SLIP_END || b == PL_SLIP_ESC) ? 2u : 1u;
        if (n + need + 1u > out_cap) {
            return 0; // keep room for the closing END
        }
        if (b == PL_SLIP_END) {
            out[n++] = PL_SLIP_ESC;
            out[n++] = PL_SLIP_ESC_END;
        } else if (b == PL_SLIP_ESC) {
            out[n++] = PL_SLIP_ESC;
            out[n++] = PL_SLIP_ESC_ESC;
        } else {
            out[n++] = b;
        }
    }
    out[n++] = PL_SLIP_END;
    return n;
}

typedef enum {
    PL_SLIP_DEC_MORE = 0,   // need more bytes
    PL_SLIP_DEC_FRAME = 1,  // a complete, non-empty frame is in buf[0..len)
    PL_SLIP_DEC_ERROR = 2,  // overflow or bad escape; the frame is discarded, decoder resynced
} pl_slip_dec_result_t;

typedef struct {
    uint8_t *buf;
    size_t cap;
    size_t len;
    bool in_frame;
    bool esc;
    bool bad;
    bool done; // a FRAME is being consumed: the next feed starts a fresh frame
} pl_slip_dec_t;

static inline void pl_slip_dec_init(pl_slip_dec_t *d, uint8_t *buf, size_t cap) {
    d->buf = buf;
    d->cap = cap;
    d->len = 0;
    d->in_frame = false;
    d->esc = false;
    d->bad = false;
    d->done = false;
}

// Feed one byte. After FRAME or ERROR the decoder is ready for the next frame
// (the caller consumes buf/len before the next feed). Bytes before the first END
// (ROM boot banner noise) are ignored.
static inline pl_slip_dec_result_t pl_slip_dec_feed(pl_slip_dec_t *d, uint8_t b) {
    if (d->done) { // the previous FRAME's bytes have been consumed
        d->done = false;
        d->len = 0;
    }
    if (b == PL_SLIP_END) {
        const bool had = d->in_frame && d->len > 0;
        const bool bad = d->bad || d->esc;
        const size_t len = d->len;
        d->in_frame = true; // an END both closes one frame and opens the next
        d->esc = false;
        d->bad = false;
        d->len = 0;
        if (bad) {
            return PL_SLIP_DEC_ERROR;
        }
        if (had) {
            d->len = len; // frame length handed back through the struct
            d->done = true; // reset on the next feed
            return PL_SLIP_DEC_FRAME;
        }
        return PL_SLIP_DEC_MORE; // empty frame (back-to-back ENDs)
    }
    if (!d->in_frame) {
        return PL_SLIP_DEC_MORE;
    }
    if (d->esc) {
        d->esc = false;
        if (b == PL_SLIP_ESC_END) {
            b = PL_SLIP_END;
        } else if (b == PL_SLIP_ESC_ESC) {
            b = PL_SLIP_ESC;
        } else {
            d->bad = true;
            return PL_SLIP_DEC_MORE;
        }
    } else if (b == PL_SLIP_ESC) {
        d->esc = true;
        return PL_SLIP_DEC_MORE;
    }
    if (d->bad) {
        return PL_SLIP_DEC_MORE;
    }
    if (d->len >= d->cap) {
        d->bad = true; // overflow: swallow until the closing END, then report ERROR
        return PL_SLIP_DEC_MORE;
    }
    d->buf[d->len++] = b;
    return PL_SLIP_DEC_MORE;
}

// ---- ROM checksum (FLASH_DATA payload only): XOR of the bytes, seed 0xEF.
static inline uint8_t pl_rom_checksum(const uint8_t *p, size_t n) {
    uint8_t c = PL_ROM_CHECKSUM_SEED;
    for (size_t i = 0; i < n; i++) {
        c ^= p[i];
    }
    return c;
}

// ---- Image check (PRECHECK) ----
#define PL_PRECHECK_LEN 1024u
#define PL_APPDESC_OFF 32u
#define PL_APPDESC_MAGIC 0xABCD5432u
#define PL_APP_PROJECT_NAME "controller_hci_uart"

static inline bool pl_str_nul_within(const uint8_t *p, size_t cap, size_t *len_out) {
    for (size_t i = 0; i < cap; i++) {
        if (p[i] == 0) {
            *len_out = i;
            return true;
        }
    }
    return false;
}

// Finds a "b<digits>" token in a space-separated version string and returns its
// value, or 0 if there is none (e.g. "pl-ctrl 1.1.0 b3000000 sco1").
static inline uint32_t pl_version_baud_token(const char *v, size_t len) {
    size_t i = 0;
    while (i < len) {
        while (i < len && v[i] == ' ') {
            i++;
        }
        const size_t start = i;
        while (i < len && v[i] != ' ') {
            i++;
        }
        if (i - start >= 2 && v[start] == 'b') {
            uint64_t val = 0;
            bool ok = true;
            for (size_t k = start + 1; k < i; k++) {
                if (v[k] < '0' || v[k] > '9') {
                    ok = false;
                    break;
                }
                val = val * 10u + (uint64_t)(v[k] - '0');
                if (val > 0xFFFFFFFFu) {
                    ok = false;
                    break;
                }
            }
            if (ok) {
                return (uint32_t)val;
            }
        }
    }
    return 0;
}

// Checks the first 1024 bytes of the ESP32 app: image magic 0xE9, chip id 0
// (ESP32) in the extended header, esp_app_desc_t at offset 32 with the right
// magic, the controller's project name and a version whose baud token equals
// this RP build's HCI baud.
static inline pl_px_err_t pl_precheck_app(const uint8_t *blk, size_t len, uint32_t rp_hci_baud) {
    if (len != PL_PRECHECK_LEN) {
        return PL_PX_PC_LENGTH;
    }
    if (blk[0] != 0xE9u) {
        return PL_PX_PC_MAGIC;
    }
    if (pl_rom_rd16(blk + 12) != 0u) { // esp_image_header_t.chip_id, ESP32 = 0
        return PL_PX_PC_CHIP;
    }
    if (pl_rom_rd32(blk + PL_APPDESC_OFF) != PL_APPDESC_MAGIC) {
        return PL_PX_PC_APPDESC;
    }
    size_t n = 0;
    const uint8_t *version = blk + PL_APPDESC_OFF + 16u; // esp_app_desc_t.version[32]
    const uint8_t *project = blk + PL_APPDESC_OFF + 48u; // esp_app_desc_t.project_name[32]
    if (!pl_str_nul_within(project, 32, &n) || n != strlen(PL_APP_PROJECT_NAME) ||
        memcmp(project, PL_APP_PROJECT_NAME, n) != 0) {
        return PL_PX_PC_PROJECT;
    }
    if (!pl_str_nul_within(version, 32, &n)) {
        return PL_PX_PC_BAUD;
    }
    const uint32_t baud = pl_version_baud_token((const char *)version, n);
    if (baud == 0 || baud != rp_hci_baud) {
        return PL_PX_PC_BAUD;
    }
    return PL_PX_OK;
}

// ---- Guard state ----
typedef struct {
    bool precheck_ok;
    uint8_t precheck_blk[PL_PRECHECK_LEN];
    // Flash session: committed only when the ROM accepted FLASH_BEGIN, dropped
    // the moment a new FLASH_BEGIN is sent (so a failed begin leaves none).
    bool session;
    uint32_t sess_offset;
    uint32_t sess_blocks;
    uint32_t sess_next_seq;
    // Candidate begin, awaiting the ROM's verdict.
    bool pending_begin;
    uint32_t pend_offset;
    uint32_t pend_blocks;
} pl_px_guard_t;

static inline void pl_px_guard_init(pl_px_guard_t *g) {
    memset(g, 0, sizeof *g);
}

// A strap change resets the ESP32: whatever flash session the ROM had is gone.
// The precheck (a property of the image, not of the chip state) survives.
static inline void pl_px_guard_on_reset(pl_px_guard_t *g) {
    g->session = false;
    g->pending_begin = false;
    g->sess_next_seq = 0;
}

static inline bool pl_px_region_for(uint32_t offset, uint32_t erase_size, uint32_t blocks) {
    uint32_t max = 0;
    if (offset == PL_ROM_REGION_BOOT_OFF) {
        max = PL_ROM_REGION_BOOT_MAX;
    } else if (offset == PL_ROM_REGION_PT_OFF) {
        max = PL_ROM_REGION_PT_MAX;
    } else if (offset == PL_ROM_REGION_APP_OFF) {
        max = PL_ROM_REGION_APP_MAX;
    } else {
        return false;
    }
    // The erase fits the region, and the data actually streamed is exactly the
    // erase size rounded up to whole blocks (so FLASH_DATA cannot run past it).
    return erase_size > 0 && erase_size <= max &&
           blocks == (erase_size + PL_ROM_FLASH_BLOCK - 1u) / PL_ROM_FLASH_BLOCK;
}

// Validates one host packet (the unframed ROM command) against the allow-list
// and the guard state. On PL_PX_OK the caller may forward it. Does not mutate
// state except: a PRECHECK-independent FLASH_BEGIN marks `pending_begin` (and
// drops any session), and an accepted FLASH_DATA advances nothing until the ROM
// confirms (pl_px_guard_on_response).
static inline pl_px_err_t pl_px_check_command(pl_px_guard_t *g, const uint8_t *pkt, size_t len) {
    if (len < PL_ROM_HDR_LEN || len > PL_ROM_CMD_MAX) {
        return PL_PX_BAD_LENGTH;
    }
    if (pkt[0] != 0x00u) {
        return PL_PX_BAD_ARG;
    }
    const uint8_t op = pkt[1];
    const uint16_t dlen = pl_rom_rd16(pkt + 2);
    const uint32_t csum = pl_rom_rd32(pkt + 4);
    if ((size_t)dlen != len - PL_ROM_HDR_LEN) {
        return PL_PX_BAD_LENGTH;
    }
    const uint8_t *d = pkt + PL_ROM_HDR_LEN;

    // Only FLASH_DATA carries a checksum; everywhere else it must be zero so the
    // field cannot smuggle anything.
    if (op != PL_ROM_OP_FLASH_DATA && csum != 0) {
        return PL_PX_BAD_CHECKSUM;
    }

    switch (op) {
    case PL_ROM_OP_SYNC: {
        static const uint8_t sync[4] = {0x07, 0x07, 0x12, 0x20};
        if (dlen != 36 || memcmp(d, sync, 4) != 0) {
            return PL_PX_BAD_ARG;
        }
        for (int i = 4; i < 36; i++) {
            if (d[i] != 0x55) {
                return PL_PX_BAD_ARG;
            }
        }
        return PL_PX_OK;
    }
    case PL_ROM_OP_READ_REG:
        return dlen == 4 ? PL_PX_OK : PL_PX_BAD_LENGTH; // any address; read-only
    case PL_ROM_OP_SPI_SET_PARAMS:
        if (dlen != 24) {
            return PL_PX_BAD_LENGTH;
        }
        // esptool's constants (fl_id 0, 64K block, 4K sector, 256 page, 0xFFFF
        // status mask); only total_size varies, within the 16 MiB we address.
        if (pl_rom_rd32(d) != 0 || pl_rom_rd32(d + 4) > PL_ROM_FLASH_SIZE_MAX || pl_rom_rd32(d + 8) != 0x10000u ||
            pl_rom_rd32(d + 12) != 0x1000u || pl_rom_rd32(d + 16) != 0x100u || pl_rom_rd32(d + 20) != 0xFFFFu) {
            return PL_PX_BAD_ARG;
        }
        return PL_PX_OK;
    case PL_ROM_OP_SPI_ATTACH:
        if (dlen != 8) {
            return PL_PX_BAD_LENGTH;
        }
        // Non-zero would route the SPI flash to other pins.
        return pl_rom_rd32(d) == 0 ? PL_PX_OK : PL_PX_BAD_ARG;
    case PL_ROM_OP_SPI_FLASH_MD5: {
        if (dlen != 16) {
            return PL_PX_BAD_LENGTH;
        }
        const uint32_t addr = pl_rom_rd32(d), size = pl_rom_rd32(d + 4);
        if (size == 0 || addr > PL_ROM_FLASH_SIZE_MAX || size > PL_ROM_FLASH_SIZE_MAX - addr) {
            return PL_PX_BAD_ARG;
        }
        return PL_PX_OK;
    }
    case PL_ROM_OP_READ_FLASH_SLOW: {
        if (dlen != 8) {
            return PL_PX_BAD_LENGTH;
        }
        const uint32_t addr = pl_rom_rd32(d), size = pl_rom_rd32(d + 4);
        if (size == 0 || size > 64u || addr > PL_ROM_FLASH_SIZE_MAX || size > PL_ROM_FLASH_SIZE_MAX - addr) {
            return PL_PX_BAD_ARG;
        }
        return PL_PX_OK;
    }
    case PL_ROM_OP_FLASH_BEGIN: {
        if (dlen != 16) {
            return PL_PX_BAD_LENGTH;
        }
        const uint32_t erase = pl_rom_rd32(d), blocks = pl_rom_rd32(d + 4);
        const uint32_t bsize = pl_rom_rd32(d + 8), off = pl_rom_rd32(d + 12);
        if (bsize != PL_ROM_FLASH_BLOCK) {
            return PL_PX_BAD_ARG;
        }
        g->session = false; // any new begin ends the previous one, whatever happens
        g->pending_begin = false;
        if (!pl_px_region_for(off, erase, blocks)) {
            return PL_PX_REGION;
        }
        if (off == PL_ROM_REGION_APP_OFF && !g->precheck_ok) {
            return PL_PX_NO_PRECHECK;
        }
        g->pending_begin = true;
        g->pend_offset = off;
        g->pend_blocks = blocks;
        return PL_PX_OK;
    }
    case PL_ROM_OP_FLASH_DATA: {
        if (!g->session) {
            return PL_PX_NO_SESSION;
        }
        if (dlen != PL_ROM_FLASH_DATA_HDR + PL_ROM_FLASH_BLOCK) {
            return PL_PX_BAD_LENGTH;
        }
        const uint32_t data_size = pl_rom_rd32(d), seq = pl_rom_rd32(d + 4);
        if (data_size != PL_ROM_FLASH_BLOCK || pl_rom_rd32(d + 8) != 0 || pl_rom_rd32(d + 12) != 0) {
            return PL_PX_BAD_ARG;
        }
        if (seq != g->sess_next_seq || seq >= g->sess_blocks) {
            return PL_PX_BAD_SEQ;
        }
        const uint8_t *payload = d + PL_ROM_FLASH_DATA_HDR;
        if (csum != pl_rom_checksum(payload, PL_ROM_FLASH_BLOCK)) {
            return PL_PX_BAD_CHECKSUM;
        }
        if (g->sess_offset == PL_ROM_REGION_APP_OFF && seq == 0 &&
            (!g->precheck_ok || memcmp(payload, g->precheck_blk, PL_PRECHECK_LEN) != 0)) {
            return PL_PX_FIRST_BLOCK_MISMATCH;
        }
        return PL_PX_OK;
    }
    case PL_ROM_OP_FLASH_END:
        if (dlen != 4) {
            return PL_PX_BAD_LENGTH;
        }
        // esptool: 0 = reboot into the app, non-zero = stay in the loader. Only
        // staying is allowed; EXIT is the one path that resets the chip.
        return pl_rom_rd32(d) != 0 ? PL_PX_OK : PL_PX_END_REBOOT_REFUSED;
    case PL_ROM_OP_WRITE_REG:   // eFuse burns: irreversible
    case PL_ROM_OP_MEM_BEGIN:   // MEM_*: arbitrary code in ESP32 RAM
    case PL_ROM_OP_MEM_DATA:
    case PL_ROM_OP_MEM_END:
    case PL_ROM_OP_CHANGE_BAUDRATE: // later bead (ESP-9); would desync the fixed 115200 UART
    default:
        return PL_PX_OP_NOT_ALLOWED;
    }
}

// The ROM's verdict on a command the guard accepted. `op` is the command op,
// `ok` is true when the ROM status byte was 0. Commits or drops guard state.
static inline void pl_px_guard_on_response(pl_px_guard_t *g, uint8_t op, bool ok) {
    if (op == PL_ROM_OP_FLASH_BEGIN) {
        if (ok && g->pending_begin) {
            g->session = true;
            g->sess_offset = g->pend_offset;
            g->sess_blocks = g->pend_blocks;
            g->sess_next_seq = 0;
        } else {
            g->session = false;
        }
        g->pending_begin = false;
    } else if (op == PL_ROM_OP_FLASH_DATA) {
        if (ok) {
            g->sess_next_seq++;
        } else {
            g->session = false; // a failed block poisons the session; the host must re-begin
        }
    } else if (op == PL_ROM_OP_FLASH_END) {
        g->session = false;
    }
}

// PRECHECK request: record the block if (and only if) it passes.
static inline pl_px_err_t pl_px_precheck(pl_px_guard_t *g, const uint8_t *blk, size_t len, uint32_t rp_hci_baud) {
    g->precheck_ok = false;
    const pl_px_err_t e = pl_precheck_app(blk, len, rp_hci_baud);
    if (e == PL_PX_OK) {
        memcpy(g->precheck_blk, blk, PL_PRECHECK_LEN);
        g->precheck_ok = true;
    }
    return e;
}

// ---- ROM response ----
// Decoded response: dir=0x01, op, size(le16), value(le32), data[size]. The ESP32
// ROM ends the data with FOUR status bytes [fail, err, junk, junk] (only the first
// two are initialised; after an SPI_FLASH_MD5 the junk holds stale digest ASCII);
// a stub ends with two [fail, err]. So with >=4 data bytes status is at len-4.
typedef struct {
    bool valid;
    uint8_t op;
    uint32_t value;
    bool status_ok;
} pl_rom_resp_t;

static inline pl_rom_resp_t pl_rom_parse_response(const uint8_t *f, size_t len) {
    pl_rom_resp_t r = {false, 0, 0, false};
    if (len < PL_ROM_HDR_LEN || f[0] != 0x01u) {
        return r;
    }
    const uint16_t dlen = pl_rom_rd16(f + 2);
    if ((size_t)dlen + PL_ROM_HDR_LEN != len || dlen < 2u) {
        return r;
    }
    r.valid = true;
    r.op = f[1];
    r.value = pl_rom_rd32(f + 4);
    r.status_ok = (dlen >= 4u ? f[len - 4] : f[len - 2]) == 0;
    return r;
}

// Per-command ROM response deadline (ms), after esptool's per-MB timeouts, capped.
static inline uint32_t pl_rom_timeout_ms(uint8_t op, const uint8_t *data, size_t dlen) {
    uint32_t t = 3000u;
    if (op == PL_ROM_OP_SYNC) {
        return 200u; // esptool retries SYNC every ~100 ms
    }
    if (op == PL_ROM_OP_FLASH_BEGIN && dlen >= 4) {
        t += (uint32_t)(((uint64_t)pl_rom_rd32(data) * 30000u) >> 20); // 30 s per MiB erase
    } else if (op == PL_ROM_OP_SPI_FLASH_MD5 && dlen >= 8) {
        t += (uint32_t)(((uint64_t)pl_rom_rd32(data + 4) * 8000u) >> 20); // 8 s per MiB
    }
    return t > 60000u ? 60000u : t;
}

// ---- ROM_RESP wire header (IN transfer): state, err, len(le16), then len bytes of decoded packet.
#define PL_PX_RESP_NONE 0u // no job has run
#define PL_PX_RESP_BUSY 1u // job pending or running; poll again
#define PL_PX_RESP_DONE 2u // finished OK; payload is the decoded ROM response (empty for STRAPS/PRECHECK)
#define PL_PX_RESP_FAIL 3u // refused or failed; err says why; payload present for PL_PX_ROM_STATUS
#define PL_PX_RESP_HDR 4u

// STRAPS modes (wValue of the OUT request).
#define PL_PX_STRAPS_NORMAL 0u   // IO0 released, EN pulse: normal boot
#define PL_PX_STRAPS_DOWNLOAD 1u // IO0 low, EN pulse, IO0 released after the ROM sampled it
