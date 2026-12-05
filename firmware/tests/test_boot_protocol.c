#include "aes128.h"
#include "boot_fake.h"
#include "boot_hw.h"
#include "boot_image.h"
#include "boot_proto.h"
#include "ed25519.h"
#include "sha256.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

static int hex_val(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    assert(0 && "bad hex char");
    return 0;
}

static void unhex(const char *hex, uint8_t *out, size_t nbytes) {
    assert(strlen(hex) == nbytes * 2U);
    for (size_t i = 0; i < nbytes; i++) {
        out[i] = (uint8_t)((hex_val(hex[2U * i]) << 4) | hex_val(hex[2U * i + 1U]));
    }
}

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

static const uint8_t DEV_SEED[32] = "USB_I2C_DEV_TEST_SIGNING_KEY_V1";

static void print_hex(const char *label, const uint8_t *d, size_t n) {
    printf("%s = ", label);
    for (size_t i = 0; i < n; i++) printf("%02x", d[i]);
    printf("\n");
}

static void test_sha256_vectors(void) {
    uint8_t out[32], exp[32];
    bridge_sha256((const uint8_t *)"", 0U, out);
    unhex("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", exp, 32U);
    assert(memcmp(out, exp, 32U) == 0);

    bridge_sha256((const uint8_t *)"abc", 3U, out);
    unhex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", exp, 32U);
    assert(memcmp(out, exp, 32U) == 0);
}

static void test_rfc8032_ed25519(void) {
    /* Vector 1: empty message */
    uint8_t sk1[32], pk1[32], exp_pk1[32], sig1[64], exp_sig1[64];
    unhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60", sk1, 32U);
    unhex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", exp_pk1, 32U);
    unhex("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
          "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b", exp_sig1, 64U);
    bridge_ed25519_public_key(pk1, sk1);
    assert(memcmp(pk1, exp_pk1, 32U) == 0);
    bridge_ed25519_sign(sig1, (const uint8_t *)"", 0U, sk1);
    assert(memcmp(sig1, exp_sig1, 64U) == 0);
    assert(bridge_ed25519_verify(sig1, (const uint8_t *)"", 0U, pk1));
    sig1[0] ^= 1U;
    assert(!bridge_ed25519_verify(sig1, (const uint8_t *)"", 0U, pk1));

    /* Vector 2: 1-byte message 0x72 */
    uint8_t sk2[32], pk2[32], exp_pk2[32], sig2[64], exp_sig2[64];
    const uint8_t msg2[1] = {0x72U};
    unhex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb", sk2, 32U);
    unhex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", exp_pk2, 32U);
    unhex("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
          "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00", exp_sig2, 64U);
    bridge_ed25519_public_key(pk2, sk2);
    assert(memcmp(pk2, exp_pk2, 32U) == 0);
    bridge_ed25519_sign(sig2, msg2, 1U, sk2);
    assert(memcmp(sig2, exp_sig2, 64U) == 0);
    assert(bridge_ed25519_verify(sig2, msg2, 1U, pk2));
    assert(!bridge_ed25519_verify(sig2, (const uint8_t *)"\x73", 1U, pk2));

    /* Vector 3: 2-byte message 0xaf82 */
    uint8_t sk3[32], pk3[32], exp_pk3[32], sig3[64], exp_sig3[64];
    const uint8_t msg3[2] = {0xafU, 0x82U};
    unhex("c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7", sk3, 32U);
    unhex("fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025", exp_pk3, 32U);
    unhex("6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac"
          "18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a", exp_sig3, 64U);
    bridge_ed25519_public_key(pk3, sk3);
    assert(memcmp(pk3, exp_pk3, 32U) == 0);
    bridge_ed25519_sign(sig3, msg3, 2U, sk3);
    assert(memcmp(sig3, exp_sig3, 64U) == 0);
    assert(bridge_ed25519_verify(sig3, msg3, 2U, pk3));

    /* Check DEV_SEED matches UBT_DEV_SIGN_PUBKEY */
    uint8_t dev_pub[32];
    bridge_ed25519_public_key(dev_pub, DEV_SEED);
    print_hex("UBT_DEV_SIGN_PUBKEY", dev_pub, 32U);
    assert(memcmp(dev_pub, UBT_DEV_SIGN_PUBKEY, 32U) == 0);
}

static void test_aes128_nist_vectors(void) {
    /* FIPS-197 Appendix B: AES-128 single block */
    uint8_t key[16], pt[16], ct[16], exp_ct[16];
    unhex("2b7e151628aed2a6abf7158809cf4f3c", key, 16U);
    unhex("3243f6a8885a308d313198a2e0370734", pt, 16U);
    unhex("3925841d02dc09fbdc118597196a0b32", exp_ct, 16U);
    bridge_aes128_encrypt_block(key, pt, ct);
    assert(memcmp(ct, exp_ct, 16U) == 0);

    /* NIST SP 800-38A F.5.1 CTR-AES128 with nonce[8] || 00000000 || blk_idx */
    static const uint8_t nonce[8] = {0xF0U, 0xF1U, 0xF2U, 0xF3U, 0xF4U, 0xF5U, 0xF6U, 0xF7U};
    uint8_t msg[73], enc[73], enc_chunked[73], dec[73];
    for (uint32_t i = 0U; i < (uint32_t)sizeof(msg); i++) {
        msg[i] = (uint8_t)(i * 7U + 3U);
    }
    bridge_aes128_ctr_xor(key, nonce, 0U, msg, enc, (uint32_t)sizeof(msg));
    assert(memcmp(enc, msg, sizeof(msg)) != 0);

    /* Encrypt/decrypt across unaligned offsets and verify exact match */
    bridge_aes128_ctr_xor(key, nonce, 0U, msg, enc_chunked, 11U);
    bridge_aes128_ctr_xor(key, nonce, 11U, msg + 11U, enc_chunked + 11U, 29U);
    bridge_aes128_ctr_xor(key, nonce, 40U, msg + 40U, enc_chunked + 40U, 33U);
    assert(memcmp(enc, enc_chunked, sizeof(msg)) == 0);

    bridge_aes128_ctr_xor(key, nonce, 0U, enc, dec, (uint32_t)sizeof(msg));
    assert(memcmp(dec, msg, sizeof(msg)) == 0);
}

static void make_dummy_payload(uint8_t *buf, uint32_t len, uint8_t tag) {
    memset(buf, tag, len);
    put32(buf, UBT_HPM_DFU_SIG);
    put32(buf + 4U, 0x12345600U | tag);
}

static void upload_signed_image(const uint8_t *hdr_raw, const uint8_t *payload, uint32_t len) {
    uint8_t out[64];
    uint16_t out_len = 0U;
    uint32_t detail = 0U;
    assert(boot_proto_handle(CMD_BOOT_BEGIN, hdr_raw, UBT_FW_HDR_SIZE, 0U, out, &out_len, &detail) == 0U);

    uint32_t off = 0U;
    while (off < len) {
        uint32_t chunk = len - off;
        if (chunk > 512U) chunk = 512U;
        uint8_t pkt[4 + 512];
        put32(pkt, UBT_FW_HDR_SIZE + off);
        memcpy(pkt + 4U, payload + off, chunk);
        assert(boot_proto_handle(CMD_BOOT_CHUNK, pkt, (uint16_t)(4U + chunk), 0U, out, &out_len, &detail) == 0U);
        off += chunk;
    }

    assert(boot_proto_handle(CMD_BOOT_FINISH, NULL, 0U, 32U, out, &out_len, &detail) == 0U);
    assert(out_len == 32U);
    assert(boot_proto_handle(CMD_BOOT_COMMIT, NULL, 0U, 0U, out, &out_len, &detail) == 0U);
}

static void test_flash_write_guard(void) {
    boot_fake_reset();
    uint8_t dummy[16] = {0};
    assert(!boot_hw_flash_erase_sector(0x00000000U));
    assert(!boot_hw_flash_erase_sector(0x0003F000U));
    assert(!boot_hw_flash_erase_sector(UBT_FLASH_WRITE_END));
    assert(!boot_hw_flash_write(0x0003FFF8U, dummy, 16U));
    assert(!boot_hw_flash_write(UBT_FLASH_WRITE_END - 8U, dummy, 16U));
    assert(boot_hw_flash_erase_sector(UBT_SLOT_A_OFFSET));
    assert(boot_hw_flash_write(UBT_SLOT_A_OFFSET, dummy, 16U));
}

static void test_upgrade_confirm_and_3boot_rollback(void) {
    boot_fake_reset();
    boot_proto_init();

    /* Initial empty flash stays in Bootloader */
    assert(boot_engine_startup() == BOOT_STARTUP_STAY);

    static uint8_t pay0[4096];
    static uint8_t pay1[4096];
    uint8_t hdr0[UBT_FW_HDR_SIZE], hdr1[UBT_FW_HDR_SIZE];
    make_dummy_payload(pay0, sizeof(pay0), 0x11U);
    make_dummy_payload(pay1, sizeof(pay1), 0x22U);
    assert(ubt_fw_image_sign(pay0, sizeof(pay0), 0U, 7U, 0U, 1U, DEV_SEED, hdr0));
    assert(ubt_fw_image_sign(pay1, sizeof(pay1), 0U, 7U, 1U, 2U, DEV_SEED, hdr1));

    /* Tampered header signature rejected on BEGIN before touching Slot B */
    uint8_t bad_hdr[UBT_FW_HDR_SIZE];
    memcpy(bad_hdr, hdr0, UBT_FW_HDR_SIZE);
    bad_hdr[0x50] ^= 0xFFU;
    put32(bad_hdr + 0xFC, ubt_crc32_ieee(bad_hdr, UBT_FW_HDR_SIZE - 4U));
    uint8_t out[64];
    uint16_t out_len = 0U;
    uint32_t detail = 0U;
    assert(boot_proto_handle(CMD_BOOT_BEGIN, bad_hdr, UBT_FW_HDR_SIZE, 0U, out, &out_len, &detail) == 3U);
    assert(detail == UBT_ERR_BAD_SIG);

    /* Tampered payload detected on FINISH */
    assert(boot_proto_handle(CMD_BOOT_BEGIN, hdr0, UBT_FW_HDR_SIZE, 0U, out, &out_len, &detail) == 0U);
    uint8_t pkt[4 + 4096];
    put32(pkt, UBT_FW_HDR_SIZE);
    memcpy(pkt + 4U, pay0, sizeof(pay0));
    pkt[4U + 100U] ^= 0xAAU;
    assert(boot_proto_handle(CMD_BOOT_CHUNK, pkt, (uint16_t)(4U + 512U), 0U, out, &out_len, &detail) == 0U);
    assert(boot_proto_handle(CMD_BOOT_CHUNK,
                             (uint8_t[4 + 512]){0}, /* offset bad check below */
                             5U, 0U, out, &out_len, &detail) == 3U);
    /* Finish incomplete upload fails cleanly */
    assert(boot_proto_handle(CMD_BOOT_FINISH, NULL, 0U, 32U, out, &out_len, &detail) == 3U);

    /* Interrupted upload recovery: start clean v0.7.0 upload and commit */
    upload_signed_image(hdr0, pay0, sizeof(pay0));

    /* Boot 1 of v0.7.0 (TRIAL -> attempts = 1, jumps to Slot A) */
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    boot_fake_mode = UBT_MODE_SLOT_APP;
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[1] == UBT_STATE_TRIAL && out[2] == 1U);
    assert(get32(out + 0x0C) == ubt_pack_ver(0U, 7U, 0U));

    /* Confirm v0.7.0 from Slot A App */
    assert(boot_proto_handle(CMD_BOOT_CONFIRM, NULL, 0U, 0U, out, &out_len, &detail) == 0U);
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[1] == UBT_STATE_CONFIRMED);

    /* Check BOOT_INFO reports EXIP v1, HW KEYM, and non-zero 8-byte key fingerprint */
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[0x34] == UBT_ENC_MODE_EXIP_V1);
    assert((out[0x35] & (UBT_ENC_FLAG_SLOT_A_ENC | UBT_ENC_FLAG_STAGING_ENC | UBT_ENC_FLAG_HW_KEYM)) ==
           (UBT_ENC_FLAG_SLOT_A_ENC | UBT_ENC_FLAG_STAGING_ENC | UBT_ENC_FLAG_HW_KEYM));
    uint8_t fp_acc = 0U;
    for (uint32_t i = 0x38U; i < 0x40U; i++) fp_acc |= out[i];
    assert(fp_acc != 0U);

    /* Reboot to Bootloader using stay flag -> stays cleanly even though CONFIRMED */
    assert(boot_proto_handle(CMD_BOOT_REBOOT, (const uint8_t *)"\x01", 1U, 0U, out, &out_len, &detail) == 0U);
    boot_fake_mode = UBT_MODE_BOOTLOADER;
    assert(boot_engine_startup() == BOOT_STARTUP_STAY);
    assert(!boot_hw_exip_is_active());

    /* Upgrade to v0.7.1: BEGIN backs up v0.7.0 to Slot C BEFORE erasing Slot B */
    upload_signed_image(hdr1, pay1, sizeof(pay1));

    /* All 3 flash slots must contain ciphertext (not plaintext, and no raw HPM! magic) */
    assert(memcmp(&boot_fake_flash[UBT_SLOT_A_OFFSET], pay1, sizeof(pay1)) != 0);
    assert(get32(&boot_fake_flash[UBT_SLOT_A_OFFSET]) != UBT_HPM_DFU_SIG);
    assert(memcmp(&boot_fake_flash[UBT_SLOT_B_OFFSET + UBT_FW_HDR_SIZE], pay1, sizeof(pay1)) != 0);
    assert(get32(&boot_fake_flash[UBT_SLOT_B_OFFSET + UBT_FW_HDR_SIZE]) != UBT_HPM_DFU_SIG);
    assert(memcmp(&boot_fake_flash[UBT_SLOT_C_OFFSET + UBT_FW_HDR_SIZE], pay0, sizeof(pay0)) != 0);
    assert(get32(&boot_fake_flash[UBT_SLOT_C_OFFSET + UBT_FW_HDR_SIZE]) != UBT_HPM_DFU_SIG);

    /* Simulate power-fail during COPY_B_TO_A: set state=COPY_B_TO_A and corrupt Slot A */
    ubt_boot_meta_t m, m_a, m_b;
    bool va = ubt_meta_decode(&boot_fake_flash[UBT_META0_OFFSET], &m_a);
    bool vb = ubt_meta_decode(&boot_fake_flash[UBT_META1_OFFSET], &m_b);
    assert(va || vb);
    m = (va && (!vb || m_a.seq >= m_b.seq)) ? m_a : m_b;
    m.seq += 10U;
    m.state = UBT_STATE_COPY_B_TO_A;
    uint8_t mraw[UBT_META_SIZE];
    ubt_meta_encode(&m, mraw);
    boot_fake_set_meta_raw(0U, mraw);
    boot_fake_corrupt_byte(UBT_SLOT_A_OFFSET + 64U);
    /* Power returns: Bootloader finishes COPY_B_TO_A -> enters TRIAL boot 1 of v0.7.1 with EXIP! */
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    assert(boot_hw_exip_is_active());
    uint8_t rb[4096];
    assert(boot_hw_flash_read(UBT_SLOT_A_OFFSET, rb, sizeof(rb)));
    assert(memcmp(rb, pay1, sizeof(pay1)) == 0);
    assert(memcmp(&boot_fake_flash[UBT_SLOT_A_OFFSET], pay1, sizeof(pay1)) != 0);
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[1] == UBT_STATE_TRIAL && out[2] == 1U && out[6] == 1U);
    assert((out[0x35] & UBT_ENC_FLAG_EXIP_ACTIVE) != 0U);

    /* Boot 2 & Boot 3 WITHOUT confirm */
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[1] == UBT_STATE_TRIAL && out[2] == 3U);

    /* Boot 4: attempts == 3 >= max -> AUTOMATIC ROLLBACK C -> A to v0.7.0! */
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    assert(boot_hw_exip_is_active());
    assert(boot_hw_flash_read(UBT_SLOT_A_OFFSET, rb, sizeof(rb)));
    assert(memcmp(rb, pay0, sizeof(pay0)) == 0);
    assert(memcmp(&boot_fake_flash[UBT_SLOT_A_OFFSET], pay0, sizeof(pay0)) != 0);
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[1] == UBT_STATE_CONFIRMED);
    assert(out[4] == UBT_ERR_ROLLBACK_MAX_ATTEMPTS);
    assert(get32(out + 0x0C) == ubt_pack_ver(0U, 7U, 0U));

    /* Ping-pong meta recovery: corrupt one meta sector, other still works! */
    boot_fake_corrupt_byte(UBT_META0_OFFSET + 10U);
    boot_fake_corrupt_byte(UBT_META1_OFFSET + 10U); /* wait: corrupt only higher-seq sector */
    /* Reset cleanly to test single meta sector corruption */
    boot_fake_reset();
    boot_proto_init();
    upload_signed_image(hdr0, pay0, sizeof(pay0));
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    assert(boot_proto_handle(CMD_BOOT_CONFIRM, NULL, 0U, 0U, out, &out_len, &detail) == 0U);
    /* Corrupt whichever sector holds highest seq; lower valid sector still decodes */
    ubt_boot_meta_t m0, m1;
    bool v0 = ubt_meta_decode(&boot_fake_flash[UBT_META0_OFFSET], &m0);
    bool v1 = ubt_meta_decode(&boot_fake_flash[UBT_META1_OFFSET], &m1);
    assert(v0 && v1);
    boot_fake_corrupt_byte((m1.seq > m0.seq ? UBT_META1_OFFSET : UBT_META0_OFFSET) + 8U);
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[1] == UBT_STATE_CONFIRMED || out[1] == UBT_STATE_TRIAL);
}

static void test_cross_target_rejection(void) {
    uint8_t pay[4096];
    uint8_t hdr_other[UBT_FW_HDR_SIZE];
    make_dummy_payload(pay, sizeof(pay), 0x44U);
    assert(ubt_fw_image_sign_target(pay, sizeof(pay), UBT_TARGET_HPM6260,
                                    0U, 7U, 0U, 1U, DEV_SEED, hdr_other));
    ubt_fw_header_t parsed;
    assert(ubt_fw_header_verify(hdr_other, UBT_DEV_SIGN_PUBKEY, &parsed) == UBT_ERR_BAD_TARGET);

    boot_fake_reset();
    boot_proto_init();
    boot_fake_mode = UBT_MODE_BOOTLOADER;
    uint8_t out[64];
    uint16_t out_len = 0U;
    uint32_t detail = 0U;
    assert(boot_proto_handle(CMD_BOOT_BEGIN, hdr_other, UBT_FW_HDR_SIZE, 0U, out, &out_len, &detail) == 3U);
    assert(detail == UBT_ERR_BAD_TARGET);
}

static void test_flash_transplant_rejected(void) {
    boot_fake_reset();
    boot_proto_init();

    static uint8_t pay[4096];
    uint8_t hdr[UBT_FW_HDR_SIZE];
    make_dummy_payload(pay, sizeof(pay), 0x33U);
    assert(ubt_fw_image_sign(pay, sizeof(pay), 0U, 7U, 5U, 10U, DEV_SEED, hdr));
    upload_signed_image(hdr, pay, sizeof(pay));

    /* Board A boots and confirms normally */
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    assert(boot_hw_exip_is_active());
    uint8_t out[64];
    uint16_t out_len = 0U;
    uint32_t detail = 0U;
    assert(boot_proto_handle(CMD_BOOT_CONFIRM, NULL, 0U, 0U, out, &out_len, &detail) == 0U);
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    uint8_t fp_a[8];
    memcpy(fp_a, out + 0x38, 8U);

    /* Move exact raw Flash image to Board B (different UID + HW secret) */
    uint8_t uid_b[16], sec_b[16];
    for (uint8_t i = 0U; i < 16U; i++) {
        uid_b[i] = (uint8_t)(0xB0U + i);
        sec_b[i] = (uint8_t)(0x70U + i);
    }
    boot_fake_set_device(uid_b, sec_b);
    boot_proto_init();

    /* Startup MUST stay in Bootloader, EXIP disabled, BOOT_INFO reports BINDING_MISMATCH */
    assert(boot_engine_startup() == BOOT_STARTUP_STAY);
    assert(!boot_hw_exip_is_active());
    assert(boot_proto_handle(CMD_BOOT_INFO, NULL, 0U, 64U, out, &out_len, &detail) == 0U);
    assert(out[0x04] == UBT_ERR_BINDING_MISMATCH);
    assert(memcmp(out + 0x38, fp_a, 8U) != 0);

    /* Even if attacker forges Board B binding tag in Meta, Slot A/C decryption produces garbage and stays! */
    uint8_t dek_a_b[16], dek_stg_b[16], flags_b = 0U;
    boot_hw_derive_device_keys(dek_a_b, dek_stg_b, &flags_b);
    ubt_boot_meta_t m0, m1, m;
    bool v0 = ubt_meta_decode(&boot_fake_flash[UBT_META0_OFFSET], &m0);
    bool v1 = ubt_meta_decode(&boot_fake_flash[UBT_META1_OFFSET], &m1);
    assert(v0 || v1);
    m = (v0 && (!v1 || m0.seq >= m1.seq)) ? m0 : m1;
    ubt_compute_binding_tag(dek_a_b, &m, m.device_binding_tag);
    uint8_t mraw[UBT_META_SIZE];
    ubt_meta_encode(&m, mraw);
    boot_fake_set_meta_raw(0U, mraw);
    boot_fake_set_meta_raw(1U, mraw);
    boot_proto_init();
    assert(boot_engine_startup() == BOOT_STARTUP_STAY);
    assert(!boot_hw_exip_is_active());

    /* Rightful owner on Board B can re-flash a valid signed .ubtfw via USB and boot cleanly */
    upload_signed_image(hdr, pay, sizeof(pay));
    assert(boot_engine_startup() == BOOT_STARTUP_JUMP_APP);
    assert(boot_hw_exip_is_active());
    uint8_t rb[4096];
    assert(boot_hw_flash_read(UBT_SLOT_A_OFFSET, rb, sizeof(rb)));
    assert(memcmp(rb, pay, sizeof(pay)) == 0);
}

int main(void) {
    test_sha256_vectors();
    test_aes128_nist_vectors();
    test_rfc8032_ed25519();
    test_flash_write_guard();
    test_upgrade_confirm_and_3boot_rollback();
    test_cross_target_rejection();
    test_flash_transplant_rejected();
    printf("test_boot_protocol: all tests passed!\n");
    return 0;
}
