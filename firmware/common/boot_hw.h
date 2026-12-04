#ifndef BRIDGE_COMMON_BOOT_HW_H
#define BRIDGE_COMMON_BOOT_HW_H

#include <stdbool.h>
#include <stdint.h>

/* Board-level HAL implemented in firmware/boards/common/boot_board.c and tests/boot_fake.c */
uint8_t boot_hw_mode(void);
uint32_t boot_hw_running_ver_packed(void);
void boot_hw_read_uid(uint8_t uid[16]);

bool boot_hw_flash_read(uint32_t flash_offset, uint8_t *buf, uint32_t len);
bool boot_hw_flash_erase_sector(uint32_t flash_offset);
bool boot_hw_flash_write(uint32_t flash_offset, const uint8_t *buf, uint32_t len);

/* Read and clear persistent stay-in-bootloader request (e.g. HPM_BGPR[0]). */
bool boot_hw_take_stay_flag(void);
void boot_hw_request_reboot(bool to_bootloader);
void boot_hw_poll_reboot(void);
void boot_hw_jump_to_app(uint32_t load_addr);

#endif
