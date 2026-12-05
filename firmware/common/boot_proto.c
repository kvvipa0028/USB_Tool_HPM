#include "boot_proto.h"

#include "aes128.h"
#include "boot_hw.h"
#include "boot_image.h"
#include "sha256.h"

#include <string.h>

enum {
    ST_OK           = 0,
    ST_BAD_REQUEST  = 3,
    ST_IO_ERROR     = 4,
    ST_BUSY         = 5,
    ST_UNSUPPORTED  = 6,
    ST_CONFLICT     = 7,
    ST_WRONG_ROLE   = 8
};

typedef struct {
    bool upload_active;
    bool staging_verified;
    bool binding_mismatch;
    uint32_t expected_total;
    uint32_t received;
    uint8_t hw_enc_flags;
    uint8_t dek_a[16];
    uint8_t dek_staging[16];
    uint8_t key_fp[8];
    uint8_t slot_b_nonce[8];
    uint8_t header_raw[UBT_FW_HDR_SIZE];
    ubt_fw_header_t header;
} boot_proto_state_t;

typedef struct {
    uint32_t base_offset;
    const uint8_t *nonce;
} flash_decrypt_ctx_t;

static boot_proto_state_t g_boot;
static uint8_t s_ks_buf[UBT_SECTOR_SIZE];
static uint8_t s_xfer_buf[UBT_SECTOR_SIZE];
static uint8_t s_enc_chunk[4096];

static uint32_t get32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8U) |
           ((uint32_t)p[2] << 16U) | ((uint32_t)p[3] << 24U);
}

static void put32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8U);
    p[2] = (uint8_t)(v >> 16U);
    p[3] = (uint8_t)(v >> 24U);
}

static bool slot_decrypt_read_cb(void *ctx, uint32_t rel_offset, uint8_t *buf, uint32_t len) {
    const flash_decrypt_ctx_t *rc = (const flash_decrypt_ctx_t *)ctx;
    uint8_t enc_buf[512];
    uint32_t done = 0U;
    while (done < len) {
        uint32_t chunk = len - done;
        if (chunk > (uint32_t)sizeof(enc_buf)) chunk = (uint32_t)sizeof(enc_buf);
        if (!boot_hw_flash_read(rc->base_offset + rel_offset + done, enc_buf, chunk)) {
            memset(enc_buf, 0, sizeof(enc_buf));
            return false;
        }
        bridge_aes128_ctr_xor(g_boot.dek_staging,
                              rc->nonce,
                              rel_offset + done,
                              enc_buf,
                              buf + done,
                              chunk);
        done += chunk;
    }
    memset(enc_buf, 0, sizeof(enc_buf));
    return true;
}

static uint32_t align_up_sector(uint32_t size) {
    return ((size + (UBT_SECTOR_SIZE - 1U)) / UBT_SECTOR_SIZE) * UBT_SECTOR_SIZE;
}

static bool erase_span(uint32_t start_offset, uint32_t byte_len) {
    if (byte_len == 0U) return true;
    uint32_t aligned = align_up_sector(byte_len);
    if (start_offset < UBT_FLASH_WRITE_MIN || start_offset + aligned > UBT_FLASH_WRITE_END) {
        return false;
    }
    for (uint32_t off = 0U; off < aligned; off += UBT_SECTOR_SIZE) {
        if (!boot_hw_flash_erase_sector(start_offset + off)) return false;
    }
    return true;
}

static bool copy_flash_span(uint32_t dst_offset, uint32_t src_offset, uint32_t total_bytes) {
    uint8_t buf[512];
    if (!erase_span(dst_offset, total_bytes)) return false;
    uint32_t done = 0U;
    while (done < total_bytes) {
        uint32_t chunk = total_bytes - done;
        if (chunk > (uint32_t)sizeof(buf)) chunk = (uint32_t)sizeof(buf);
        if (!boot_hw_flash_read(src_offset + done, buf, chunk)) return false;
        if (!boot_hw_flash_write(dst_offset + done, buf, chunk)) return false;
        done += chunk;
    }
    return true;
}

static bool nonce_is_zero(const uint8_t n[8]) {
    uint8_t acc = 0U;
    for (uint32_t i = 0U; i < 8U; i++) acc |= n[i];
    return acc == 0U;
}

static void gen_fresh_nonce(uint8_t out[8], const uint8_t avoid[8]) {
    for (uint32_t attempt = 0U; attempt < 4U; attempt++) {
        boot_hw_random(out, 8U);
        if (!nonce_is_zero(out) && (avoid == NULL || memcmp(out, avoid, 8U) != 0)) {
            return;
        }
    }
    out[0] ^= 0xA5U;
    if (nonce_is_zero(out)) out[7] = 0x01U;
}

static bool meta_binding_ok(const ubt_boot_meta_t *meta) {
    if (meta->enc_mode != UBT_ENC_MODE_EXIP_V1) return false;
    uint8_t expected[16];
    ubt_compute_binding_tag(g_boot.dek_a, meta, expected);
    bool ok = ubt_consttime_eq(expected, meta->device_binding_tag, 16U);
    memset(expected, 0, sizeof(expected));
    return ok;
}

static uint32_t verify_signed_slot(uint32_t slot_offset,
                                   const uint8_t slot_nonce[8],
                                   ubt_fw_header_t *out_hdr) {
    if (nonce_is_zero(slot_nonce)) return UBT_ERR_BINDING_MISMATCH;
    uint8_t hdr_raw[UBT_FW_HDR_SIZE];
    if (!boot_hw_flash_read(slot_offset, hdr_raw, UBT_FW_HDR_SIZE)) {
        return UBT_ERR_FLASH_IO;
    }
    flash_decrypt_ctx_t rctx = { slot_offset + UBT_FW_HDR_SIZE, slot_nonce };
    return ubt_fw_stream_verify(hdr_raw, UBT_DEV_SIGN_PUBKEY, slot_decrypt_read_cb, &rctx, out_hdr);
}

static uint32_t verify_slot_a_payload(uint32_t size,
                                      const uint8_t expected_sha[32],
                                      const uint8_t slot_a_nonce[8]) {
    if (size < 16U || size > UBT_PAYLOAD_MAX) return UBT_ERR_BAD_SIZE;
    if (nonce_is_zero(slot_a_nonce)) return UBT_ERR_BINDING_MISMATCH;
    if (!boot_hw_exip_enable_slot_a(size, g_boot.dek_a, slot_a_nonce)) {
        return UBT_ERR_CRYPTO_HW;
    }

    bridge_sha256_t sha;
    bridge_sha256_init(&sha);
    uint8_t buf[512];
    uint32_t done = 0U;
    bool checked_dfu = false;
    uint32_t err = UBT_ERR_NONE;

    while (done < size) {
        uint32_t chunk = size - done;
        if (chunk > (uint32_t)sizeof(buf)) chunk = (uint32_t)sizeof(buf);
        if (!boot_hw_flash_read(UBT_SLOT_A_OFFSET + done, buf, chunk)) {
            err = UBT_ERR_FLASH_IO;
            break;
        }
        if (!checked_dfu) {
            if (chunk < 4U || get32(buf) != UBT_HPM_DFU_SIG) {
                err = UBT_ERR_BAD_DFU_SIG;
                break;
            }
            checked_dfu = true;
        }
        bridge_sha256_update(&sha, buf, chunk);
        done += chunk;
    }

    boot_hw_exip_disable_slot_a();

    if (err != UBT_ERR_NONE) return err;
    uint8_t digest[32];
    bridge_sha256_final(&sha, digest);
    if (memcmp(digest, expected_sha, 32U) != 0) return UBT_ERR_BAD_HASH;
    return UBT_ERR_NONE;
}

static uint8_t load_meta(ubt_boot_meta_t *out_meta, bool *has0, bool *has1) {
    uint8_t r0[UBT_META_SIZE], r1[UBT_META_SIZE];
    ubt_boot_meta_t m0, m1;
    bool v0 = boot_hw_flash_read(UBT_META0_OFFSET, r0, UBT_META_SIZE) && ubt_meta_decode(r0, &m0);
    bool v1 = boot_hw_flash_read(UBT_META1_OFFSET, r1, UBT_META_SIZE) && ubt_meta_decode(r1, &m1);
    if (has0 != NULL) *has0 = v0;
    if (has1 != NULL) *has1 = v1;

    if (v0 && v1) {
        if (m1.seq >= m0.seq) {
            *out_meta = m1;
            return 1U;
        }
        *out_meta = m0;
        return 0U;
    }
    if (v0) {
        *out_meta = m0;
        return 0U;
    }
    if (v1) {
        *out_meta = m1;
        return 1U;
    }

    memset(out_meta, 0, sizeof(*out_meta));
    out_meta->magic = UBT_META_MAGIC;
    out_meta->format_version = UBT_META_VERSION;
    out_meta->seq = 0U;
    out_meta->state = UBT_STATE_EMPTY;
    out_meta->max_attempts = UBT_MAX_TRIAL_ATTEMPTS;
    return 1U; /* first write will land in sector 0 */
}

static bool save_meta(uint8_t *active_idx, ubt_boot_meta_t *meta) {
    uint8_t next_idx = (*active_idx == 0U) ? 1U : 0U;
    uint32_t sector_off = (next_idx == 0U) ? UBT_META0_OFFSET : UBT_META1_OFFSET;
    uint8_t raw[UBT_META_SIZE];
    uint8_t verify_buf[UBT_META_SIZE];

    meta->magic = UBT_META_MAGIC;
    meta->format_version = UBT_META_VERSION;
    if (meta->max_attempts == 0U) meta->max_attempts = UBT_MAX_TRIAL_ATTEMPTS;
    meta->enc_mode = UBT_ENC_MODE_EXIP_V1;
    meta->enc_flags = (uint8_t)(UBT_ENC_FLAG_SLOT_A_ENC | UBT_ENC_FLAG_STAGING_ENC | g_boot.hw_enc_flags);
    ubt_compute_binding_tag(g_boot.dek_a, meta, meta->device_binding_tag);
    meta->seq += 1U;
    ubt_meta_encode(meta, raw);

    if (!boot_hw_flash_erase_sector(sector_off)) return false;
    if (!boot_hw_flash_write(sector_off, raw, UBT_META_SIZE)) return false;
    if (!boot_hw_flash_read(sector_off, verify_buf, UBT_META_SIZE)) return false;
    if (memcmp(raw, verify_buf, UBT_META_SIZE) != 0) return false;

    *active_idx = next_idx;
    return true;
}

static bool backup_confirmed_b_to_c(ubt_boot_meta_t *meta) {
    if (meta->state != UBT_STATE_CONFIRMED || meta->active_size == 0U) return true;

    ubt_fw_header_t c_hdr;
    if (verify_signed_slot(UBT_SLOT_C_OFFSET, meta->slot_c_nonce, &c_hdr) == UBT_ERR_NONE &&
        memcmp(c_hdr.payload_sha256, meta->active_sha256, 32U) == 0) {
        return true;
    }

    ubt_fw_header_t b_hdr;
    if (verify_signed_slot(UBT_SLOT_B_OFFSET, meta->slot_b_nonce, &b_hdr) == UBT_ERR_NONE &&
        memcmp(b_hdr.payload_sha256, meta->active_sha256, 32U) == 0) {
        if (!copy_flash_span(UBT_SLOT_C_OFFSET, UBT_SLOT_B_OFFSET,
                             UBT_FW_HDR_SIZE + b_hdr.payload_size)) {
            return false;
        }
        memcpy(meta->slot_c_nonce, meta->slot_b_nonce, 8U);
        if (verify_signed_slot(UBT_SLOT_C_OFFSET, meta->slot_c_nonce, &c_hdr) != UBT_ERR_NONE) {
            return false;
        }
    } else {
        memset(meta->slot_c_nonce, 0, 8U);
    }
    return true;
}

static void apply_hdr_to_meta(ubt_boot_meta_t *meta, const ubt_fw_header_t *hdr) {
    meta->active_size = hdr->payload_size;
    meta->active_ver_packed = ubt_pack_ver(hdr->fw_major, hdr->fw_minor, hdr->fw_patch);
    meta->active_build_seq = hdr->build_seq;
    memcpy(meta->active_sha256, hdr->payload_sha256, 32U);
}

static bool perform_copy_slot_to_a(uint32_t src_slot_offset,
                                   const uint8_t src_nonce[8],
                                   const ubt_fw_header_t *hdr,
                                   const uint8_t slot_a_nonce[8]) {
    if (nonce_is_zero(src_nonce) || nonce_is_zero(slot_a_nonce)) return false;

    uint32_t total = hdr->payload_size;
    uint32_t done = 0U;
    bool ok = true;

    while (done < total) {
        uint32_t chunk = total - done;
        if (chunk > UBT_SECTOR_SIZE) chunk = UBT_SECTOR_SIZE;

        uint32_t dst_off = UBT_SLOT_A_OFFSET + done;
        if (!boot_hw_flash_erase_sector(dst_off)) {
            ok = false;
            break;
        }
        if (!boot_hw_exip_keystream_sector(dst_off, total, g_boot.dek_a, slot_a_nonce, s_ks_buf)) {
            ok = false;
            break;
        }
        if (!boot_hw_flash_read(src_slot_offset + UBT_FW_HDR_SIZE + done, s_xfer_buf, chunk)) {
            ok = false;
            break;
        }
        bridge_aes128_ctr_xor(g_boot.dek_staging, src_nonce, done, s_xfer_buf, s_xfer_buf, chunk);
        for (uint32_t i = 0U; i < chunk; i++) {
            s_xfer_buf[i] ^= s_ks_buf[i];
        }
        if (!boot_hw_flash_write(dst_off, s_xfer_buf, chunk)) {
            ok = false;
            break;
        }
        done += chunk;
    }

    memset(s_ks_buf, 0, sizeof(s_ks_buf));
    memset(s_xfer_buf, 0, sizeof(s_xfer_buf));
    if (!ok) return false;

    return verify_slot_a_payload(hdr->payload_size, hdr->payload_sha256, slot_a_nonce) == UBT_ERR_NONE;
}

static void enter_rollback_c_to_a(uint8_t *active_idx, ubt_boot_meta_t *meta, uint8_t reason_err,
                                  bool *ok_restored) {
    *ok_restored = false;
    meta->state = UBT_STATE_ROLLBACK_C_TO_A;
    meta->last_error = reason_err;
    if (!save_meta(active_idx, meta)) return;

    ubt_fw_header_t c_hdr;
    uint32_t cerr = verify_signed_slot(UBT_SLOT_C_OFFSET, meta->slot_c_nonce, &c_hdr);
    if (cerr != UBT_ERR_NONE) {
        uint8_t raw_hdr[UBT_FW_HDR_SIZE];
        bool bad_magic = (cerr == UBT_ERR_BAD_MAGIC) ||
                         (boot_hw_flash_read(UBT_SLOT_C_OFFSET, raw_hdr, UBT_FW_HDR_SIZE) &&
                          get32(raw_hdr) != UBT_FW_MAGIC);
        meta->state = UBT_STATE_EMPTY;
        meta->active_size = 0U;
        meta->boot_attempts = 0U;
        meta->last_error = bad_magic ? UBT_ERR_NO_BACKUP : UBT_ERR_BACKUP_CORRUPT;
        (void)save_meta(active_idx, meta);
        return;
    }

    gen_fresh_nonce(meta->slot_a_nonce, meta->slot_c_nonce);
    if (!save_meta(active_idx, meta)) {
        meta->state = UBT_STATE_EMPTY;
        meta->last_error = UBT_ERR_FLASH_IO;
        (void)save_meta(active_idx, meta);
        return;
    }

    if (!perform_copy_slot_to_a(UBT_SLOT_C_OFFSET, meta->slot_c_nonce, &c_hdr, meta->slot_a_nonce)) {
        meta->state = UBT_STATE_EMPTY;
        meta->last_error = UBT_ERR_FLASH_IO;
        (void)save_meta(active_idx, meta);
        return;
    }

    apply_hdr_to_meta(meta, &c_hdr);
    meta->state = UBT_STATE_CONFIRMED;
    meta->boot_attempts = 0U;
    meta->last_error = reason_err;
    if (save_meta(active_idx, meta)) *ok_restored = true;
}

static boot_startup_action_t jump_to_slot_a_with_exip(const ubt_boot_meta_t *meta) {
    if (!boot_hw_exip_enable_slot_a(meta->active_size, g_boot.dek_a, meta->slot_a_nonce)) {
        return BOOT_STARTUP_STAY;
    }
    return BOOT_STARTUP_JUMP_APP;
}

void boot_proto_init(void) {
    memset(&g_boot, 0, sizeof(g_boot));
    boot_hw_derive_device_keys(g_boot.dek_a, g_boot.dek_staging, &g_boot.hw_enc_flags);
    ubt_compute_key_fingerprint(g_boot.dek_a, g_boot.key_fp);

    if (boot_hw_mode() == UBT_MODE_SLOT_APP) {
        ubt_boot_meta_t meta;
        (void)load_meta(&meta, NULL, NULL);
        if (meta.state != UBT_STATE_EMPTY && meta_binding_ok(&meta) && meta.active_size > 0U) {
            boot_hw_exip_capture_active(meta.active_size, g_boot.dek_a, meta.slot_a_nonce);
        }
    }
}

boot_startup_action_t boot_engine_startup(void) {
    bool stay = boot_hw_take_stay_flag();
    g_boot.binding_mismatch = false;
    boot_hw_exip_disable_slot_a();

    ubt_boot_meta_t meta;
    uint8_t active_idx = load_meta(&meta, NULL, NULL);

    if (meta.state == UBT_STATE_EMPTY) {
        return BOOT_STARTUP_STAY;
    }

    if (!meta_binding_ok(&meta)) {
        g_boot.binding_mismatch = true;
        boot_hw_exip_disable_slot_a();
        return BOOT_STARTUP_STAY;
    }

    if (meta.state == UBT_STATE_COPY_B_TO_A) {
        ubt_fw_header_t b_hdr;
        if (verify_signed_slot(UBT_SLOT_B_OFFSET, meta.slot_b_nonce, &b_hdr) == UBT_ERR_NONE &&
            memcmp(b_hdr.payload_sha256, meta.active_sha256, 32U) == 0 &&
            perform_copy_slot_to_a(UBT_SLOT_B_OFFSET, meta.slot_b_nonce, &b_hdr, meta.slot_a_nonce)) {
            meta.state = UBT_STATE_TRIAL;
            meta.boot_attempts = 0U;
            meta.max_attempts = UBT_MAX_TRIAL_ATTEMPTS;
            meta.last_error = UBT_ERR_NONE;
            if (!save_meta(&active_idx, &meta)) return BOOT_STARTUP_STAY;
        } else {
            bool restored = false;
            enter_rollback_c_to_a(&active_idx, &meta, UBT_ERR_ACTIVE_CORRUPT, &restored);
            if (!restored || stay) return BOOT_STARTUP_STAY;
            return jump_to_slot_a_with_exip(&meta);
        }
    }

    if (meta.state == UBT_STATE_ROLLBACK_C_TO_A) {
        bool restored = false;
        uint8_t reason = meta.last_error != 0U ? meta.last_error : UBT_ERR_ROLLBACK_MAX_ATTEMPTS;
        enter_rollback_c_to_a(&active_idx, &meta, reason, &restored);
        if (!restored || stay) return BOOT_STARTUP_STAY;
        return jump_to_slot_a_with_exip(&meta);
    }

    if (stay) {
        return BOOT_STARTUP_STAY;
    }

    if (meta.state == UBT_STATE_TRIAL) {
        uint8_t max_att = meta.max_attempts != 0U ? meta.max_attempts : UBT_MAX_TRIAL_ATTEMPTS;
        if (meta.boot_attempts >= max_att) {
            bool restored = false;
            enter_rollback_c_to_a(&active_idx, &meta, UBT_ERR_ROLLBACK_MAX_ATTEMPTS, &restored);
            return restored ? jump_to_slot_a_with_exip(&meta) : BOOT_STARTUP_STAY;
        }
        if (verify_slot_a_payload(meta.active_size, meta.active_sha256, meta.slot_a_nonce) != UBT_ERR_NONE) {
            bool restored = false;
            enter_rollback_c_to_a(&active_idx, &meta, UBT_ERR_ACTIVE_CORRUPT, &restored);
            return restored ? jump_to_slot_a_with_exip(&meta) : BOOT_STARTUP_STAY;
        }
        meta.boot_attempts += 1U;
        if (!save_meta(&active_idx, &meta)) return BOOT_STARTUP_STAY;
        return jump_to_slot_a_with_exip(&meta);
    }

    if (meta.state == UBT_STATE_CONFIRMED) {
        if (verify_slot_a_payload(meta.active_size, meta.active_sha256, meta.slot_a_nonce) == UBT_ERR_NONE) {
            return jump_to_slot_a_with_exip(&meta);
        }
        bool restored = false;
        enter_rollback_c_to_a(&active_idx, &meta, UBT_ERR_ACTIVE_CORRUPT, &restored);
        return restored ? jump_to_slot_a_with_exip(&meta) : BOOT_STARTUP_STAY;
    }

    return BOOT_STARTUP_STAY;
}

uint8_t boot_proto_handle(uint8_t cmd,
                          const uint8_t *in,
                          uint16_t wlen,
                          uint16_t rlen,
                          uint8_t *out,
                          uint16_t *out_len,
                          uint32_t *detail) {
    *out_len = 0U;
    *detail = UBT_ERR_NONE;
    uint8_t mode = boot_hw_mode();

    switch (cmd) {
        case CMD_BOOT_INFO: {
            if (wlen != 0U || rlen != 64U) return ST_BAD_REQUEST;
            ubt_boot_meta_t meta;
            bool has0 = false, has1 = false;
            (void)load_meta(&meta, &has0, &has1);

            bool binding_ok = (meta.state == UBT_STATE_EMPTY) || meta_binding_ok(&meta);
            ubt_fw_header_t c_hdr;
            bool c_ok = binding_ok &&
                        (verify_signed_slot(UBT_SLOT_C_OFFSET, meta.slot_c_nonce, &c_hdr) == UBT_ERR_NONE);
            uint32_t c_ver = c_ok ? ubt_pack_ver(c_hdr.fw_major, c_hdr.fw_minor, c_hdr.fw_patch) : 0U;

            uint8_t uid[16];
            boot_hw_read_uid(uid);

            uint8_t reported_err = g_boot.binding_mismatch
                                       ? (uint8_t)UBT_ERR_BINDING_MISMATCH
                                       : meta.last_error;

            memset(out, 0, 64U);
            out[0x00] = mode;
            out[0x01] = meta.state;
            out[0x02] = meta.boot_attempts;
            out[0x03] = meta.max_attempts;
            out[0x04] = reported_err;
            out[0x05] = g_boot.upload_active ? 1U : 0U;
            out[0x06] = c_ok ? 1U : 0U;
            out[0x07] = (uint8_t)((has0 ? 1U : 0U) | (has1 ? 2U : 0U) |
                                  (g_boot.staging_verified ? 4U : 0U));
            put32(out + 0x08, meta.active_size);
            put32(out + 0x0C, meta.active_ver_packed);
            put32(out + 0x10, meta.active_build_seq);
            put32(out + 0x14, g_boot.upload_active ? g_boot.received
                              : (g_boot.staging_verified ? (UBT_FW_HDR_SIZE + g_boot.header.payload_size) : 0U));
            put32(out + 0x18, c_ver);
            put32(out + 0x1C, meta.seq);
            memcpy(out + 0x20, uid, 16U);
            put32(out + 0x30, boot_hw_running_ver_packed());

            if (mode == UBT_MODE_STANDALONE) {
                out[0x34] = UBT_ENC_MODE_NONE;
                out[0x35] = 0U;
            } else {
                out[0x34] = UBT_ENC_MODE_EXIP_V1;
                out[0x35] = (uint8_t)(UBT_ENC_FLAG_SLOT_A_ENC |
                                      UBT_ENC_FLAG_STAGING_ENC |
                                      g_boot.hw_enc_flags |
                                      (boot_hw_exip_is_active() ? UBT_ENC_FLAG_EXIP_ACTIVE : 0U));
            }
            out[0x36] = boot_hw_otp_security_flags();
            out[0x37] = 0U;
            memcpy(out + 0x38, g_boot.key_fp, 8U);

            *out_len = 64U;
            return ST_OK;
        }

        case CMD_BOOT_BEGIN: {
            if (mode != UBT_MODE_BOOTLOADER) {
                *detail = UBT_ERR_NOT_BOOTLOADER;
                return ST_WRONG_ROLE;
            }
            if (wlen != UBT_FW_HDR_SIZE || rlen != 0U) return ST_BAD_REQUEST;

            ubt_fw_header_t hdr;
            uint32_t err = ubt_fw_header_verify(in, UBT_DEV_SIGN_PUBKEY, &hdr);
            if (err != UBT_ERR_NONE) {
                *detail = err;
                return ST_BAD_REQUEST;
            }

            ubt_boot_meta_t meta;
            uint8_t active_idx = load_meta(&meta, NULL, NULL);
            if (meta.state != UBT_STATE_EMPTY && !meta_binding_ok(&meta)) {
                /* Transplanted or legacy unencrypted metadata: reset slots cleanly before flashing for this board. */
                uint32_t prev_seq = meta.seq;
                memset(&meta, 0, sizeof(meta));
                meta.seq = prev_seq;
                meta.state = UBT_STATE_EMPTY;
                meta.max_attempts = UBT_MAX_TRIAL_ATTEMPTS;
            } else if (!backup_confirmed_b_to_c(&meta)) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }

            uint8_t new_b_nonce[8];
            gen_fresh_nonce(new_b_nonce, meta.slot_b_nonce);
            memcpy(meta.slot_b_nonce, new_b_nonce, 8U);
            if (!save_meta(&active_idx, &meta)) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }

            g_boot.binding_mismatch = false;
            g_boot.upload_active = false;
            g_boot.staging_verified = false;
            uint32_t total = UBT_FW_HDR_SIZE + hdr.payload_size;
            if (!erase_span(UBT_SLOT_B_OFFSET, total) ||
                !boot_hw_flash_write(UBT_SLOT_B_OFFSET, in, UBT_FW_HDR_SIZE)) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }

            memcpy(g_boot.slot_b_nonce, new_b_nonce, 8U);
            memcpy(g_boot.header_raw, in, UBT_FW_HDR_SIZE);
            g_boot.header = hdr;
            g_boot.expected_total = total;
            g_boot.received = UBT_FW_HDR_SIZE;
            g_boot.upload_active = true;
            *detail = hdr.payload_size;
            return ST_OK;
        }

        case CMD_BOOT_CHUNK: {
            if (mode != UBT_MODE_BOOTLOADER) {
                *detail = UBT_ERR_NOT_BOOTLOADER;
                return ST_WRONG_ROLE;
            }
            if (!g_boot.upload_active) {
                *detail = UBT_ERR_NO_UPLOAD;
                return ST_CONFLICT;
            }
            if (wlen < 5U || rlen != 0U) return ST_BAD_REQUEST;
            uint32_t offset = get32(in);
            uint32_t chunk_len = (uint32_t)(wlen - 4U);
            if (chunk_len > sizeof(s_enc_chunk) || offset != g_boot.received ||
                offset + chunk_len > g_boot.expected_total) {
                *detail = UBT_ERR_BAD_OFFSET;
                return ST_BAD_REQUEST;
            }
            uint32_t rel_off = offset - UBT_FW_HDR_SIZE;
            bridge_aes128_ctr_xor(g_boot.dek_staging,
                                  g_boot.slot_b_nonce,
                                  rel_off,
                                  in + 4U,
                                  s_enc_chunk,
                                  chunk_len);
            bool wr_ok = boot_hw_flash_write(UBT_SLOT_B_OFFSET + offset, s_enc_chunk, chunk_len);
            memset(s_enc_chunk, 0, chunk_len);
            if (!wr_ok) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }
            g_boot.received += chunk_len;
            *detail = g_boot.received;
            return ST_OK;
        }

        case CMD_BOOT_FINISH: {
            if (mode != UBT_MODE_BOOTLOADER) {
                *detail = UBT_ERR_NOT_BOOTLOADER;
                return ST_WRONG_ROLE;
            }
            if (!g_boot.upload_active) {
                *detail = UBT_ERR_NO_UPLOAD;
                return ST_CONFLICT;
            }
            if (wlen != 0U || rlen != 32U) return ST_BAD_REQUEST;
            if (g_boot.received != g_boot.expected_total) {
                *detail = UBT_ERR_BAD_SIZE;
                return ST_BAD_REQUEST;
            }
            g_boot.upload_active = false;

            ubt_fw_header_t verified_hdr;
            uint32_t err = verify_signed_slot(UBT_SLOT_B_OFFSET, g_boot.slot_b_nonce, &verified_hdr);
            if (err != UBT_ERR_NONE) {
                *detail = err;
                return (err == UBT_ERR_FLASH_IO) ? ST_IO_ERROR : ST_BAD_REQUEST;
            }
            g_boot.staging_verified = true;
            memcpy(out, verified_hdr.payload_sha256, 32U);
            *out_len = 32U;
            *detail = verified_hdr.payload_size;
            return ST_OK;
        }

        case CMD_BOOT_COMMIT: {
            if (mode != UBT_MODE_BOOTLOADER) {
                *detail = UBT_ERR_NOT_BOOTLOADER;
                return ST_WRONG_ROLE;
            }
            if (wlen != 0U || rlen != 0U) return ST_BAD_REQUEST;
            if (!g_boot.staging_verified) {
                *detail = UBT_ERR_NOT_VERIFIED;
                return ST_CONFLICT;
            }

            ubt_fw_header_t b_hdr;
            uint32_t err = verify_signed_slot(UBT_SLOT_B_OFFSET, g_boot.slot_b_nonce, &b_hdr);
            if (err != UBT_ERR_NONE) {
                g_boot.staging_verified = false;
                *detail = err;
                return (err == UBT_ERR_FLASH_IO) ? ST_IO_ERROR : ST_BAD_REQUEST;
            }

            ubt_boot_meta_t meta;
            uint8_t active_idx = load_meta(&meta, NULL, NULL);
            memcpy(meta.slot_b_nonce, g_boot.slot_b_nonce, 8U);
            gen_fresh_nonce(meta.slot_a_nonce, meta.slot_c_nonce);
            meta.state = UBT_STATE_COPY_B_TO_A;
            meta.boot_attempts = 0U;
            meta.max_attempts = UBT_MAX_TRIAL_ATTEMPTS;
            meta.last_error = UBT_ERR_NONE;
            apply_hdr_to_meta(&meta, &b_hdr);
            if (!save_meta(&active_idx, &meta)) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }

            if (!perform_copy_slot_to_a(UBT_SLOT_B_OFFSET, meta.slot_b_nonce, &b_hdr, meta.slot_a_nonce)) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }

            meta.state = UBT_STATE_TRIAL;
            meta.boot_attempts = 0U;
            meta.max_attempts = UBT_MAX_TRIAL_ATTEMPTS;
            meta.last_error = UBT_ERR_NONE;
            if (!save_meta(&active_idx, &meta)) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }

            g_boot.staging_verified = false;
            *detail = meta.active_ver_packed;
            return ST_OK;
        }

        case CMD_BOOT_CONFIRM: {
            if (wlen != 0U || rlen != 0U) return ST_BAD_REQUEST;
            if (mode == UBT_MODE_STANDALONE) {
                *detail = UBT_ERR_NOT_BOOTLOADER;
                return ST_UNSUPPORTED;
            }
            ubt_boot_meta_t meta;
            uint8_t active_idx = load_meta(&meta, NULL, NULL);
            if (meta.state == UBT_STATE_EMPTY) {
                *detail = UBT_ERR_EMPTY_SLOT;
                return ST_CONFLICT;
            }
            if (!meta_binding_ok(&meta)) {
                *detail = UBT_ERR_BINDING_MISMATCH;
                return ST_CONFLICT;
            }
            if (meta.state == UBT_STATE_CONFIRMED) {
                *detail = meta.active_ver_packed;
                return ST_OK;
            }
            if (meta.state != UBT_STATE_TRIAL) {
                *detail = UBT_ERR_NOT_VERIFIED;
                return ST_CONFLICT;
            }
            meta.state = UBT_STATE_CONFIRMED;
            meta.boot_attempts = 0U;
            meta.last_error = UBT_ERR_NONE;
            if (!save_meta(&active_idx, &meta)) {
                *detail = UBT_ERR_FLASH_IO;
                return ST_IO_ERROR;
            }
            *detail = meta.active_ver_packed;
            return ST_OK;
        }

        case CMD_BOOT_REBOOT: {
            if (wlen != 1U || rlen != 0U || (in[0] != 0U && in[0] != 1U)) return ST_BAD_REQUEST;
            boot_hw_request_reboot(in[0] == 1U);
            *detail = (uint32_t)in[0];
            return ST_OK;
        }

        default:
            return ST_BAD_REQUEST;
    }
}
