#include "boot_image.h"

#include "ed25519.h"
#include "sha256.h"

#include <string.h>

_Static_assert(sizeof(ubt_fw_header_t) == UBT_FW_HDR_SIZE, "ubt_fw_header_t must be 256 bytes");
_Static_assert(sizeof(ubt_boot_meta_t) == UBT_META_SIZE, "ubt_boot_meta_t must be 128 bytes");

/* Public key for fixed non-production dev test seed "USB_I2C_DEV_TEST_SIGNING_KEY_V1\0" */
const uint8_t UBT_DEV_SIGN_PUBKEY[32] = {
    0xf1, 0x3b, 0x04, 0x5b, 0x87, 0xfb, 0xf9, 0x6c,
    0xfc, 0x3b, 0x9c, 0xb2, 0x88, 0x08, 0x9b, 0x98,
    0xa8, 0x50, 0xed, 0x8f, 0x78, 0xe4, 0xfb, 0x81,
    0xeb, 0xe6, 0xad, 0x06, 0xcd, 0xb9, 0xe2, 0xad
};

static uint16_t rd16(const uint8_t *p) {
    return (uint16_t)((uint32_t)p[0] | ((uint32_t)p[1] << 8U));
}

static uint32_t rd32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8U) |
           ((uint32_t)p[2] << 16U) | ((uint32_t)p[3] << 24U);
}

static void wr16(uint8_t *p, uint16_t v) {
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8U);
}

static void wr32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8U);
    p[2] = (uint8_t)(v >> 16U);
    p[3] = (uint8_t)(v >> 24U);
}

uint32_t ubt_crc32_ieee(const uint8_t *data, size_t len) {
    uint32_t crc = 0xFFFFFFFFU;
    for (size_t i = 0; i < len; i++) {
        crc ^= (uint32_t)data[i];
        for (int b = 0; b < 8; b++) {
            uint32_t mask = (uint32_t)(-(int32_t)(crc & 1U));
            crc = (crc >> 1U) ^ (0xEDB88320U & mask);
        }
    }
    return ~crc;
}

uint32_t ubt_pack_ver(uint32_t major, uint32_t minor, uint32_t patch) {
    return ((major & 0xFFU) << 16U) | ((minor & 0xFFU) << 8U) | (patch & 0xFFU);
}

void ubt_fw_header_decode(const uint8_t raw[UBT_FW_HDR_SIZE], ubt_fw_header_t *out) {
    out->magic = rd32(raw + 0x00);
    out->header_version = rd16(raw + 0x04);
    out->header_size = rd16(raw + 0x06);
    out->target_id = rd32(raw + 0x08);
    out->flags = rd32(raw + 0x0C);
    out->load_addr = rd32(raw + 0x10);
    out->payload_size = rd32(raw + 0x14);
    out->fw_major = rd32(raw + 0x18);
    out->fw_minor = rd32(raw + 0x1C);
    out->fw_patch = rd32(raw + 0x20);
    out->build_seq = rd32(raw + 0x24);
    memcpy(out->payload_sha256, raw + 0x28, 32U);
    memcpy(out->signature, raw + 0x48, 64U);
    memcpy(out->reserved, raw + 0x88, 116U);
    out->header_crc32 = rd32(raw + 0xFC);
}

void ubt_fw_header_encode(const ubt_fw_header_t *hdr, uint8_t raw[UBT_FW_HDR_SIZE]) {
    memset(raw, 0, UBT_FW_HDR_SIZE);
    wr32(raw + 0x00, hdr->magic);
    wr16(raw + 0x04, hdr->header_version);
    wr16(raw + 0x06, hdr->header_size);
    wr32(raw + 0x08, hdr->target_id);
    wr32(raw + 0x0C, hdr->flags);
    wr32(raw + 0x10, hdr->load_addr);
    wr32(raw + 0x14, hdr->payload_size);
    wr32(raw + 0x18, hdr->fw_major);
    wr32(raw + 0x1C, hdr->fw_minor);
    wr32(raw + 0x20, hdr->fw_patch);
    wr32(raw + 0x24, hdr->build_seq);
    memcpy(raw + 0x28, hdr->payload_sha256, 32U);
    memcpy(raw + 0x48, hdr->signature, 64U);
    memcpy(raw + 0x88, hdr->reserved, 116U);
    wr32(raw + 0xFC, hdr->header_crc32);
}

uint32_t ubt_fw_header_verify(const uint8_t raw[UBT_FW_HDR_SIZE],
                              const uint8_t pubkey[32],
                              ubt_fw_header_t *out_hdr) {
    ubt_fw_header_t hdr;
    ubt_fw_header_decode(raw, &hdr);

    if (hdr.magic != UBT_FW_MAGIC) return UBT_ERR_BAD_MAGIC;
    if (hdr.header_version != UBT_FW_HDR_VERSION || hdr.header_size != UBT_FW_HDR_SIZE) {
        return UBT_ERR_BAD_HDR_VER;
    }
    if (hdr.target_id != UBT_TARGET_CURRENT) return UBT_ERR_BAD_TARGET;
    if (hdr.load_addr != UBT_APP_LOAD_ADDR) return UBT_ERR_BAD_LOAD_ADDR;
    if (hdr.payload_size < 16U || hdr.payload_size > UBT_PAYLOAD_MAX) return UBT_ERR_BAD_SIZE;

    uint32_t crc = ubt_crc32_ieee(raw, UBT_FW_HDR_SIZE - 4U);
    if (crc != hdr.header_crc32) return UBT_ERR_BAD_HDR_CRC;

    if (!bridge_ed25519_verify(hdr.signature, raw, UBT_FW_SIGN_INPUT_LEN, pubkey)) {
        return UBT_ERR_BAD_SIG;
    }

    if (out_hdr != NULL) *out_hdr = hdr;
    return UBT_ERR_NONE;
}

uint32_t ubt_fw_stream_verify(const uint8_t raw_hdr[UBT_FW_HDR_SIZE],
                              const uint8_t pubkey[32],
                              ubt_read_fn read_cb,
                              void *read_ctx,
                              ubt_fw_header_t *out_hdr) {
    ubt_fw_header_t hdr;
    uint32_t err = ubt_fw_header_verify(raw_hdr, pubkey, &hdr);
    if (err != UBT_ERR_NONE) return err;

    bridge_sha256_t sha;
    bridge_sha256_init(&sha);

    uint8_t buf[512];
    uint32_t done = 0U;
    bool checked_dfu_sig = false;

    while (done < hdr.payload_size) {
        uint32_t chunk = hdr.payload_size - done;
        if (chunk > (uint32_t)sizeof(buf)) chunk = (uint32_t)sizeof(buf);
        if (!read_cb(read_ctx, done, buf, chunk)) return UBT_ERR_FLASH_IO;
        if (!checked_dfu_sig) {
            if (chunk < 4U || rd32(buf) != UBT_HPM_DFU_SIG) return UBT_ERR_BAD_DFU_SIG;
            checked_dfu_sig = true;
        }
        bridge_sha256_update(&sha, buf, chunk);
        done += chunk;
    }

    uint8_t digest[32];
    bridge_sha256_final(&sha, digest);
    if (memcmp(digest, hdr.payload_sha256, 32U) != 0) return UBT_ERR_BAD_HASH;

    if (out_hdr != NULL) *out_hdr = hdr;
    return UBT_ERR_NONE;
}

bool ubt_fw_image_sign_target(const uint8_t *payload,
                              uint32_t payload_size,
                              uint32_t target_id,
                              uint32_t major,
                              uint32_t minor,
                              uint32_t patch,
                              uint32_t build_seq,
                              const uint8_t seed[32],
                              uint8_t out_hdr_raw[UBT_FW_HDR_SIZE]) {
    if (payload == NULL || payload_size < 16U || payload_size > UBT_PAYLOAD_MAX) return false;

    ubt_fw_header_t hdr;
    memset(&hdr, 0, sizeof(hdr));
    hdr.magic = UBT_FW_MAGIC;
    hdr.header_version = UBT_FW_HDR_VERSION;
    hdr.header_size = UBT_FW_HDR_SIZE;
    hdr.target_id = target_id;
    hdr.flags = 0U;
    hdr.load_addr = (uint32_t)UBT_APP_LOAD_ADDR;
    hdr.payload_size = payload_size;
    hdr.fw_major = major;
    hdr.fw_minor = minor;
    hdr.fw_patch = patch;
    hdr.build_seq = build_seq;
    bridge_sha256(payload, payload_size, hdr.payload_sha256);

    ubt_fw_header_encode(&hdr, out_hdr_raw);
    bridge_ed25519_sign(hdr.signature, out_hdr_raw, UBT_FW_SIGN_INPUT_LEN, seed);
    ubt_fw_header_encode(&hdr, out_hdr_raw);
    hdr.header_crc32 = ubt_crc32_ieee(out_hdr_raw, UBT_FW_HDR_SIZE - 4U);
    wr32(out_hdr_raw + 0xFC, hdr.header_crc32);
    return true;
}

bool ubt_fw_image_sign(const uint8_t *payload,
                       uint32_t payload_size,
                       uint32_t major,
                       uint32_t minor,
                       uint32_t patch,
                       uint32_t build_seq,
                       const uint8_t seed[32],
                       uint8_t out_hdr_raw[UBT_FW_HDR_SIZE]) {
    return ubt_fw_image_sign_target(payload, payload_size, UBT_TARGET_CURRENT,
                                    major, minor, patch, build_seq, seed, out_hdr_raw);
}

bool ubt_meta_decode(const uint8_t raw[UBT_META_SIZE], ubt_boot_meta_t *out) {
    ubt_boot_meta_t m;
    memset(&m, 0, sizeof(m));
    m.magic = rd32(raw + 0x00);
    m.format_version = rd32(raw + 0x04);
    m.seq = rd32(raw + 0x08);
    m.state = raw[0x0C];
    m.boot_attempts = raw[0x0D];
    m.max_attempts = raw[0x0E];
    m.last_error = raw[0x0F];
    m.active_size = rd32(raw + 0x10);
    m.active_ver_packed = rd32(raw + 0x14);
    m.active_build_seq = rd32(raw + 0x18);
    memcpy(m.active_sha256, raw + 0x1C, 32U);
    m.enc_mode = raw[0x3C];
    m.enc_flags = raw[0x3D];
    memcpy(m.reserved0, raw + 0x3E, 2U);
    memcpy(m.slot_a_nonce, raw + 0x40, 8U);
    memcpy(m.slot_b_nonce, raw + 0x48, 8U);
    memcpy(m.slot_c_nonce, raw + 0x50, 8U);
    memcpy(m.device_binding_tag, raw + 0x58, 16U);
    memcpy(m.reserved1, raw + 0x68, 20U);
    m.crc32 = rd32(raw + 0x7C);

    if (m.magic != UBT_META_MAGIC || m.format_version != UBT_META_VERSION) return false;
    if (m.state > UBT_STATE_ROLLBACK_C_TO_A) return false;
    if (ubt_crc32_ieee(raw, UBT_META_SIZE - 4U) != m.crc32) return false;

    if (out != NULL) *out = m;
    return true;
}

void ubt_meta_encode(const ubt_boot_meta_t *meta, uint8_t raw[UBT_META_SIZE]) {
    memset(raw, 0, UBT_META_SIZE);
    wr32(raw + 0x00, meta->magic);
    wr32(raw + 0x04, meta->format_version);
    wr32(raw + 0x08, meta->seq);
    raw[0x0C] = meta->state;
    raw[0x0D] = meta->boot_attempts;
    raw[0x0E] = meta->max_attempts;
    raw[0x0F] = meta->last_error;
    wr32(raw + 0x10, meta->active_size);
    wr32(raw + 0x14, meta->active_ver_packed);
    wr32(raw + 0x18, meta->active_build_seq);
    memcpy(raw + 0x1C, meta->active_sha256, 32U);
    raw[0x3C] = meta->enc_mode;
    raw[0x3D] = meta->enc_flags;
    memcpy(raw + 0x40, meta->slot_a_nonce, 8U);
    memcpy(raw + 0x48, meta->slot_b_nonce, 8U);
    memcpy(raw + 0x50, meta->slot_c_nonce, 8U);
    memcpy(raw + 0x58, meta->device_binding_tag, 16U);
    wr32(raw + 0x7C, ubt_crc32_ieee(raw, UBT_META_SIZE - 4U));
}

void ubt_compute_binding_tag(const uint8_t dek_a[16],
                             const ubt_boot_meta_t *meta,
                             uint8_t out_tag[16]) {
    static const uint8_t DOMAIN_TAG[11] = {
        'U', 'B', 'T', '_', 'B', 'I', 'N', 'D', '_', 'V', '1'
    };
    uint8_t le_buf[13];
    bridge_sha256_t sha;
    bridge_sha256_init(&sha);
    bridge_sha256_update(&sha, DOMAIN_TAG, sizeof(DOMAIN_TAG));
    bridge_sha256_update(&sha, dek_a, 16U);
    le_buf[0] = meta->enc_mode;
    wr32(le_buf + 1U, meta->active_size);
    wr32(le_buf + 5U, meta->active_ver_packed);
    wr32(le_buf + 9U, meta->active_build_seq);
    bridge_sha256_update(&sha, le_buf, sizeof(le_buf));
    bridge_sha256_update(&sha, meta->active_sha256, 32U);
    bridge_sha256_update(&sha, meta->slot_a_nonce, 8U);
    bridge_sha256_update(&sha, meta->slot_b_nonce, 8U);
    bridge_sha256_update(&sha, meta->slot_c_nonce, 8U);

    uint8_t digest[32];
    bridge_sha256_final(&sha, digest);
    memcpy(out_tag, digest, 16U);
    memset(digest, 0, sizeof(digest));
}

void ubt_compute_key_fingerprint(const uint8_t dek_a[16], uint8_t out_fp[8]) {
    static const uint8_t DOMAIN_FP[9] = {
        'U', 'B', 'T', '_', 'F', 'P', '_', 'V', '1'
    };
    bridge_sha256_t sha;
    bridge_sha256_init(&sha);
    bridge_sha256_update(&sha, DOMAIN_FP, sizeof(DOMAIN_FP));
    bridge_sha256_update(&sha, dek_a, 16U);

    uint8_t digest[32];
    bridge_sha256_final(&sha, digest);
    memcpy(out_fp, digest, 8U);
    memset(digest, 0, sizeof(digest));
}

bool ubt_consttime_eq(const uint8_t *a, const uint8_t *b, size_t len) {
    uint8_t diff = 0U;
    for (size_t i = 0U; i < len; i++) {
        diff |= (uint8_t)(a[i] ^ b[i]);
    }
    return diff == 0U;
}
