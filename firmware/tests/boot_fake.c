#include "boot_fake.h"

#include "aes128.h"
#include "boot_hw.h"
#include "boot_image.h"
#include "sha256.h"

#include <string.h>

uint8_t boot_fake_flash[BOOT_FAKE_FLASH_SIZE];
uint8_t boot_fake_mode = UBT_MODE_BOOTLOADER;
uint32_t boot_fake_running_ver = 0x00000100U;
bool boot_fake_stay_flag = false;
bool boot_fake_reboot_pending = false;
bool boot_fake_reboot_to_bl = false;
uint32_t boot_fake_jumped_addr = 0U;
uint8_t boot_fake_uid[16];
uint8_t boot_fake_hw_secret[16];
uint8_t boot_fake_otp_sec_flags = 0U;

static bool boot_fake_exip_enabled = false;
static bool boot_fake_exip_captured = false;
static uint32_t boot_fake_exip_end = 0U;
static uint8_t boot_fake_exip_key[16];
static uint8_t boot_fake_exip_ctr[8];
static uint32_t fake_prng_ctr = 1U;

static uint32_t align_up_4k(uint32_t len) {
    return (len + (UBT_SECTOR_SIZE - 1U)) & ~(uint32_t)(UBT_SECTOR_SIZE - 1U);
}

void boot_fake_reset(void) {
    memset(boot_fake_flash, 0xFF, sizeof(boot_fake_flash));
    boot_fake_mode = UBT_MODE_BOOTLOADER;
    boot_fake_running_ver = ubt_pack_ver(0U, 1U, 0U);
    boot_fake_stay_flag = false;
    boot_fake_reboot_pending = false;
    boot_fake_reboot_to_bl = false;
    boot_fake_jumped_addr = 0U;
    for (uint8_t i = 0U; i < 16U; i++) {
        boot_fake_uid[i] = (uint8_t)(0xA0U + i);
        boot_fake_hw_secret[i] = (uint8_t)(0x50U + i);
    }
    boot_fake_otp_sec_flags = 0U;
    boot_fake_exip_enabled = false;
    boot_fake_exip_captured = false;
    boot_fake_exip_end = 0U;
    memset(boot_fake_exip_key, 0, sizeof(boot_fake_exip_key));
    memset(boot_fake_exip_ctr, 0, sizeof(boot_fake_exip_ctr));
    fake_prng_ctr = 1U;
}

void boot_fake_set_device(const uint8_t uid[16], const uint8_t hw_secret[16]) {
    memcpy(boot_fake_uid, uid, 16U);
    memcpy(boot_fake_hw_secret, hw_secret, 16U);
    boot_fake_exip_enabled = false;
    boot_fake_exip_captured = false;
    boot_fake_exip_end = 0U;
}

void boot_fake_set_meta_raw(uint8_t idx, const uint8_t raw[UBT_META_SIZE]) {
    uint32_t off = (idx == 0U) ? UBT_META0_OFFSET : UBT_META1_OFFSET;
    memcpy(&boot_fake_flash[off], raw, UBT_META_SIZE);
}

void boot_fake_corrupt_byte(uint32_t flash_offset) {
    if (flash_offset < BOOT_FAKE_FLASH_SIZE) {
        boot_fake_flash[flash_offset] ^= 0x5AU;
    }
}

uint8_t boot_hw_mode(void) {
    return boot_fake_mode;
}

uint32_t boot_hw_running_ver_packed(void) {
    return boot_fake_running_ver;
}

void boot_hw_read_uid(uint8_t uid[16]) {
    memcpy(uid, boot_fake_uid, 16U);
}

void boot_hw_derive_device_keys(uint8_t dek_a[16],
                                uint8_t dek_staging[16],
                                uint8_t *out_enc_flags) {
    static const uint8_t DOM[11] = { 'F', 'A', 'K', 'E', '_', 'D', 'E', 'K', '_', 'V', '1' };
    uint32_t target_le = (uint32_t)UBT_TARGET_CURRENT;
    uint8_t tb[4] = {
        (uint8_t)target_le,
        (uint8_t)(target_le >> 8U),
        (uint8_t)(target_le >> 16U),
        (uint8_t)(target_le >> 24U)
    };
    bridge_sha256_t sha;
    bridge_sha256_init(&sha);
    bridge_sha256_update(&sha, DOM, sizeof(DOM));
    bridge_sha256_update(&sha, tb, 4U);
    bridge_sha256_update(&sha, boot_fake_uid, 16U);
    bridge_sha256_update(&sha, boot_fake_hw_secret, 16U);
    uint8_t out[32];
    bridge_sha256_final(&sha, out);
    memcpy(dek_a, out, 16U);
    memcpy(dek_staging, out + 16U, 16U);
    if (out_enc_flags != NULL) *out_enc_flags = UBT_ENC_FLAG_HW_KEYM;
}

void boot_hw_random(uint8_t *buf, uint32_t len) {
    if (buf == NULL || len == 0U) return;
    uint32_t done = 0U;
    while (done < len) {
        fake_prng_ctr += 1U;
        uint8_t inp[20];
        memcpy(inp, boot_fake_uid, 16U);
        inp[16] = (uint8_t)fake_prng_ctr;
        inp[17] = (uint8_t)(fake_prng_ctr >> 8U);
        inp[18] = (uint8_t)(fake_prng_ctr >> 16U);
        inp[19] = (uint8_t)(fake_prng_ctr >> 24U);
        uint8_t digest[32];
        bridge_sha256(inp, sizeof(inp), digest);
        uint32_t take = len - done;
        if (take > 32U) take = 32U;
        memcpy(buf + done, digest, take);
        done += take;
    }
}

uint8_t boot_hw_otp_security_flags(void) {
    return boot_fake_otp_sec_flags;
}

bool boot_hw_exip_keystream_sector(uint32_t flash_offset,
                                   uint32_t region_len,
                                   const uint8_t key[16],
                                   const uint8_t ctr[8],
                                   uint8_t out_ks[UBT_SECTOR_SIZE]) {
    if (key == NULL || ctr == NULL || out_ks == NULL) return false;
    if (flash_offset < UBT_SLOT_A_OFFSET ||
        flash_offset + UBT_SECTOR_SIZE > UBT_SLOT_A_OFFSET + UBT_SLOT_SIZE) {
        return false;
    }
    if ((flash_offset & (UBT_SECTOR_SIZE - 1U)) != 0U || region_len == 0U || region_len > UBT_SLOT_SIZE) {
        return false;
    }
    memset(out_ks, 0, UBT_SECTOR_SIZE);
    bridge_aes128_ctr_xor(key, ctr, flash_offset - UBT_SLOT_A_OFFSET, out_ks, out_ks, UBT_SECTOR_SIZE);
    return true;
}

bool boot_hw_exip_enable_slot_a(uint32_t region_len,
                                const uint8_t key[16],
                                const uint8_t ctr[8]) {
    if (key == NULL || ctr == NULL || region_len == 0U || region_len > UBT_SLOT_SIZE) return false;
    memcpy(boot_fake_exip_key, key, 16U);
    memcpy(boot_fake_exip_ctr, ctr, 8U);
    boot_fake_exip_end = UBT_SLOT_A_OFFSET + align_up_4k(region_len);
    boot_fake_exip_enabled = true;
    return true;
}

void boot_hw_exip_disable_slot_a(void) {
    if (!boot_fake_exip_captured) {
        boot_fake_exip_enabled = false;
    }
}

bool boot_hw_exip_is_active(void) {
    return boot_fake_exip_enabled;
}

void boot_hw_exip_capture_active(uint32_t region_len,
                                 const uint8_t key[16],
                                 const uint8_t ctr[8]) {
    if (boot_hw_exip_enable_slot_a(region_len, key, ctr)) {
        boot_fake_exip_captured = true;
    }
}

bool boot_hw_flash_read(uint32_t flash_offset, uint8_t *buf, uint32_t len) {
    if (buf == NULL || len == 0U) return false;
    if (flash_offset < UBT_SLOT_A_OFFSET || flash_offset + len > UBT_FLASH_WRITE_END) return false;
    memcpy(buf, &boot_fake_flash[flash_offset], len);
    if (boot_fake_exip_enabled) {
        uint32_t rd_end = flash_offset + len;
        uint32_t ov_start = flash_offset > UBT_SLOT_A_OFFSET ? flash_offset : UBT_SLOT_A_OFFSET;
        uint32_t ov_end = rd_end < boot_fake_exip_end ? rd_end : boot_fake_exip_end;
        if (ov_end > ov_start) {
            uint32_t buf_off = ov_start - flash_offset;
            uint32_t slot_rel = ov_start - UBT_SLOT_A_OFFSET;
            bridge_aes128_ctr_xor(boot_fake_exip_key,
                                  boot_fake_exip_ctr,
                                  slot_rel,
                                  buf + buf_off,
                                  buf + buf_off,
                                  ov_end - ov_start);
        }
    }
    return true;
}

bool boot_hw_flash_erase_sector(uint32_t flash_offset) {
    if ((flash_offset & (UBT_SECTOR_SIZE - 1U)) != 0U) return false;
    if (flash_offset < UBT_FLASH_WRITE_MIN || flash_offset + UBT_SECTOR_SIZE > UBT_FLASH_WRITE_END) {
        return false;
    }
    memset(&boot_fake_flash[flash_offset], 0xFF, UBT_SECTOR_SIZE);
    return true;
}

bool boot_hw_flash_write(uint32_t flash_offset, const uint8_t *buf, uint32_t len) {
    if (buf == NULL || len == 0U) return false;
    if (flash_offset < UBT_FLASH_WRITE_MIN || flash_offset + len > UBT_FLASH_WRITE_END) {
        return false;
    }
    /* Emulate NOR flash AND semantics (0->1 fails, only 1->0 allowed on un-erased bits). */
    for (uint32_t i = 0U; i < len; i++) {
        uint8_t oldv = boot_fake_flash[flash_offset + i];
        uint8_t newv = buf[i];
        if ((oldv & newv) != newv) return false;
        boot_fake_flash[flash_offset + i] = newv;
    }
    return true;
}

bool boot_hw_take_stay_flag(void) {
    bool stay = boot_fake_stay_flag;
    boot_fake_stay_flag = false;
    return stay;
}

void boot_hw_request_reboot(bool to_bootloader) {
    boot_fake_reboot_pending = true;
    boot_fake_reboot_to_bl = to_bootloader;
    boot_fake_stay_flag = to_bootloader;
}

void boot_hw_poll_reboot(void) {
    if (boot_fake_reboot_pending) {
        boot_fake_reboot_pending = false;
    }
}

void boot_hw_jump_to_app(uint32_t load_addr) {
    boot_fake_jumped_addr = load_addr;
}
