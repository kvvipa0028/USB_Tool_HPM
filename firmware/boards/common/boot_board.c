#include "boot_hw.h"
#include "boot_image.h"

#include "board.h"
#include "hpm_bgpr_drv.h"
#include "hpm_l1c_drv.h"
#include "hpm_ppor_drv.h"
#include "hpm_romapi.h"
#include "usbd_core.h"

#include <string.h>

#ifndef USB_I2C_BOOT_MODE
#define USB_I2C_BOOT_MODE UBT_MODE_STANDALONE
#endif

#ifndef USB_I2C_FW_MAJOR
#define USB_I2C_FW_MAJOR 0U
#endif
#ifndef USB_I2C_FW_MINOR
#define USB_I2C_FW_MINOR 7U
#endif
#ifndef USB_I2C_FW_PATCH
#define USB_I2C_FW_PATCH 0U
#endif

#define UBT_BGPR_STAY_MAGIC 0x424F4F54UL /* 'BOOT' */

static xpi_nor_config_t s_nor_cfg;
static bool s_nor_ready = false;
static volatile bool s_reboot_armed = false;

ATTR_RAMFUNC static bool nor_ensure_init(void) {
    if (s_nor_ready) return true;
    xpi_nor_config_option_t opt;
    opt.header.U = BOARD_APP_XPI_NOR_CFG_OPT_HDR;
    opt.option0.U = BOARD_APP_XPI_NOR_CFG_OPT_OPT0;
    opt.option1.U = BOARD_APP_XPI_NOR_CFG_OPT_OPT1;

    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    hpm_stat_t st = rom_xpi_nor_auto_config(BOARD_APP_XPI_NOR_XPI_BASE, &s_nor_cfg, &opt);
    l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
    __asm volatile("fence.i" ::: "memory");
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    if (st == status_success) {
        s_nor_ready = true;
        return true;
    }
    return false;
}

ATTR_RAMFUNC static bool nor_erase_sector_ram(uint32_t offset) {
    if (!nor_ensure_init()) return false;
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    hpm_stat_t st = rom_xpi_nor_erase_sector(BOARD_APP_XPI_NOR_XPI_BASE,
                                             xpi_xfer_channel_auto,
                                             &s_nor_cfg,
                                             offset);
    l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
    __asm volatile("fence.i" ::: "memory");
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    return st == status_success;
}

ATTR_RAMFUNC static bool nor_program_ram(uint32_t offset, const uint32_t *ram_words, uint32_t len) {
    if (!nor_ensure_init()) return false;
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    hpm_stat_t st = rom_xpi_nor_program(BOARD_APP_XPI_NOR_XPI_BASE,
                                        xpi_xfer_channel_auto,
                                        &s_nor_cfg,
                                        ram_words,
                                        offset,
                                        len);
    l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
    __asm volatile("fence.i" ::: "memory");
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    return st == status_success;
}

uint8_t boot_hw_mode(void) {
    return (uint8_t)USB_I2C_BOOT_MODE;
}

uint32_t boot_hw_running_ver_packed(void) {
    return ubt_pack_ver(USB_I2C_FW_MAJOR, USB_I2C_FW_MINOR, USB_I2C_FW_PATCH);
}

void boot_hw_read_uid(uint8_t uid[16]) {
    uint32_t k = 0U;
    for (uint32_t i = 0U; i < 4U; i++) {
        uint32_t w = ROM_API_TABLE_ROOT->otp_driver_if->read_from_shadow(8U + i);
        uid[k++] = (uint8_t)(w >> 24U);
        uid[k++] = (uint8_t)(w >> 16U);
        uid[k++] = (uint8_t)(w >> 8U);
        uid[k++] = (uint8_t)w;
    }
}

bool boot_hw_flash_read(uint32_t flash_offset, uint8_t *buf, uint32_t len) {
    if (buf == NULL || len == 0U) return false;
    if (flash_offset < UBT_SLOT_A_OFFSET || flash_offset + len > UBT_FLASH_WRITE_END) return false;
    const uint8_t *src = (const uint8_t *)(uintptr_t)(UBT_FLASH_BASE + flash_offset);
    memcpy(buf, src, len);
    return true;
}

bool boot_hw_flash_erase_sector(uint32_t flash_offset) {
    if ((flash_offset & (UBT_SECTOR_SIZE - 1U)) != 0U) return false;
    if (flash_offset < UBT_FLASH_WRITE_MIN || flash_offset + UBT_SECTOR_SIZE > UBT_FLASH_WRITE_END) {
        return false;
    }
    return nor_erase_sector_ram(flash_offset);
}

bool boot_hw_flash_write(uint32_t flash_offset, const uint8_t *buf, uint32_t len) {
    if (buf == NULL || len == 0U) return false;
    if (flash_offset < UBT_FLASH_WRITE_MIN || flash_offset + len > UBT_FLASH_WRITE_END) {
        return false;
    }
    uint32_t ram_words[128];
    uint32_t done = 0U;
    while (done < len) {
        uint32_t chunk = len - done;
        if (chunk > (uint32_t)sizeof(ram_words)) chunk = (uint32_t)sizeof(ram_words);
        memset(ram_words, 0xFF, sizeof(ram_words));
        memcpy(ram_words, buf + done, chunk);
        uint32_t prog_len = chunk;
        if (((flash_offset + done) & 3U) == 0U && (chunk & 3U) != 0U) {
            uint32_t padded = (chunk + 3U) & ~3U;
            if (flash_offset + done + padded <= UBT_FLASH_WRITE_END) {
                prog_len = padded;
            }
        }
        if (!nor_program_ram(flash_offset + done, ram_words, prog_len)) return false;
        done += chunk;
    }
    return true;
}

bool boot_hw_take_stay_flag(void) {
    uint32_t val = 0U;
    (void)bgpr_read32(BOARD_BGPR, 0U, &val);
    (void)bgpr_write32(BOARD_BGPR, 0U, 0U);
    return val == UBT_BGPR_STAY_MAGIC;
}

void boot_hw_request_reboot(bool to_bootloader) {
    (void)bgpr_write32(BOARD_BGPR, 0U, to_bootloader ? UBT_BGPR_STAY_MAGIC : 0U);
    s_reboot_armed = true;
}

void boot_hw_poll_reboot(void) {
    if (!s_reboot_armed) return;
    s_reboot_armed = false;
    board_delay_ms(10U);
    usbd_deinitialize(0U);
    board_delay_ms(20U);
    ppor_reset_mask_set_source_enable(HPM_PPOR, ppor_reset_software);
    ppor_sw_reset(HPM_PPOR, 24U);
    while (1) {
    }
}

void boot_hw_jump_to_app(uint32_t load_addr) {
    (void)disable_global_irq(CSR_MSTATUS_MIE_MASK);
    l1c_dc_flush_all();
    l1c_dc_disable();
    l1c_ic_disable();
    __asm volatile("fence.i" ::: "memory");
    ((void (*)(void))(uintptr_t)(load_addr + 4U))();
    while (1) {
    }
}
