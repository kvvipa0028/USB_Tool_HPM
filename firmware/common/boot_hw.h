#ifndef BRIDGE_COMMON_BOOT_HW_H
#define BRIDGE_COMMON_BOOT_HW_H

#include "boot_image.h"

#include <stdbool.h>
#include <stdint.h>

/* Board-level HAL implemented in firmware/boards/common/boot_board.c and tests/boot_fake.c */
uint8_t boot_hw_mode(void);
uint32_t boot_hw_running_ver_packed(void);
void boot_hw_read_uid(uint8_t uid[16]);

bool boot_hw_flash_read(uint32_t flash_offset, uint8_t *buf, uint32_t len);
bool boot_hw_flash_erase_sector(uint32_t flash_offset);
bool boot_hw_flash_write(uint32_t flash_offset, const uint8_t *buf, uint32_t len);

/* Per-device encryption, TRNG, OTP read-only flags, and XPI0 EXIP Region 0 HAL */
void boot_hw_derive_device_keys(uint8_t dek_a[16],
                                uint8_t dek_staging[16],
                                uint8_t *out_enc_flags);
void boot_hw_random(uint8_t *buf, uint32_t len);
uint8_t boot_hw_otp_security_flags(void);
bool boot_hw_exip_keystream_sector(uint32_t flash_offset,
                                   uint32_t region_len,
                                   const uint8_t key[16],
                                   const uint8_t ctr[8],
                                   uint8_t out_ks[UBT_SECTOR_SIZE]);
bool boot_hw_exip_enable_slot_a(uint32_t region_len,
                                const uint8_t key[16],
                                const uint8_t ctr[8]);
void boot_hw_exip_disable_slot_a(void);
bool boot_hw_exip_is_active(void);
void boot_hw_exip_capture_active(uint32_t region_len,
                                 const uint8_t key[16],
                                 const uint8_t ctr[8]);

/* Read and clear persistent stay-in-bootloader request (e.g. HPM_BGPR[0]). */
bool boot_hw_take_stay_flag(void);
void boot_hw_request_reboot(bool to_bootloader);
void boot_hw_poll_reboot(void);
void boot_hw_jump_to_app(uint32_t load_addr);

#endif
