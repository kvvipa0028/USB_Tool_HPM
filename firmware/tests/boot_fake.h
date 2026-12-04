#ifndef BRIDGE_TEST_BOOT_FAKE_H
#define BRIDGE_TEST_BOOT_FAKE_H

#include <stdbool.h>
#include <stdint.h>

#define BOOT_FAKE_FLASH_SIZE (4U * 1024U * 1024U)

extern uint8_t boot_fake_flash[BOOT_FAKE_FLASH_SIZE];
extern uint8_t boot_fake_mode;
extern uint32_t boot_fake_running_ver;
extern bool boot_fake_stay_flag;
extern bool boot_fake_reboot_pending;
extern bool boot_fake_reboot_to_bl;
extern uint32_t boot_fake_jumped_addr;

void boot_fake_reset(void);
void boot_fake_set_meta_raw(uint8_t idx, const uint8_t raw[64]);
void boot_fake_corrupt_byte(uint32_t flash_offset);

#endif
