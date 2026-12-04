#include "boot_fake.h"

#include "boot_hw.h"
#include "boot_image.h"

#include <string.h>

uint8_t boot_fake_flash[BOOT_FAKE_FLASH_SIZE];
uint8_t boot_fake_mode = UBT_MODE_BOOTLOADER;
uint32_t boot_fake_running_ver = 0x00000100U;
bool boot_fake_stay_flag = false;
bool boot_fake_reboot_pending = false;
bool boot_fake_reboot_to_bl = false;
uint32_t boot_fake_jumped_addr = 0U;

void boot_fake_reset(void) {
    memset(boot_fake_flash, 0xFF, sizeof(boot_fake_flash));
    boot_fake_mode = UBT_MODE_BOOTLOADER;
    boot_fake_running_ver = ubt_pack_ver(0U, 1U, 0U);
    boot_fake_stay_flag = false;
    boot_fake_reboot_pending = false;
    boot_fake_reboot_to_bl = false;
    boot_fake_jumped_addr = 0U;
}

void boot_fake_set_meta_raw(uint8_t idx, const uint8_t raw[64]) {
    uint32_t off = (idx == 0U) ? UBT_META0_OFFSET : UBT_META1_OFFSET;
    memcpy(&boot_fake_flash[off], raw, 64U);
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
    for (uint8_t i = 0U; i < 16U; i++) {
        uid[i] = (uint8_t)(0xA0U + i);
    }
}

bool boot_hw_flash_read(uint32_t flash_offset, uint8_t *buf, uint32_t len) {
    if (buf == NULL || len == 0U) return false;
    if (flash_offset < UBT_SLOT_A_OFFSET || flash_offset + len > UBT_FLASH_WRITE_END) return false;
    memcpy(buf, &boot_fake_flash[flash_offset], len);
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
