#include "boot_hw.h"
#include "boot_image.h"
#include "sha256.h"

#include "board.h"
#include "hpm_bgpr_drv.h"
#include "hpm_clock_drv.h"
#include "hpm_keym_regs.h"
#include "hpm_l1c_drv.h"
#include "hpm_mchtmr_drv.h"
#include "hpm_otp_table.h"
#include "hpm_ppor_drv.h"
#include "hpm_rng_drv.h"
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
#define UBT_KEYM_SDP_IDX    0x20U        /* kman_sk0[127:0] from Key Manager */

static xpi_nor_config_t s_nor_cfg;
static bool s_nor_ready = false;
static volatile bool s_reboot_armed = false;

static exip_region_param_t s_active_exip;
static volatile bool s_active_exip_valid = false;
static volatile bool s_exip_enabled = false;
static uint32_t s_prng_ctr = 1U;

ATTR_PLACE_AT_NONCACHEABLE static sdp_aes_ctx_t s_sdp_ctx;
ATTR_PLACE_AT_NONCACHEABLE static uint8_t s_sdp_in[16];
ATTR_PLACE_AT_NONCACHEABLE static uint8_t s_sdp_out[16];

ATTR_ALWAYS_INLINE static inline uint32_t le32_read(const uint8_t *p) {
    return (uint32_t)p[0] |
           ((uint32_t)p[1] << 8U) |
           ((uint32_t)p[2] << 16U) |
           ((uint32_t)p[3] << 24U);
}

ATTR_ALWAYS_INLINE static inline uint32_t align_up_4k_u32(uint32_t size) {
    return (size + (UBT_SECTOR_SIZE - 1U)) & ~(uint32_t)(UBT_SECTOR_SIZE - 1U);
}

/*
 * Pure RAMFUNC EXIP Region 0 programming matching HPM6360 / HPM6280 ROM API
 * register layout without referencing any Flash .rodata constant stubs.
 */
ATTR_RAMFUNC __attribute__((noinline)) static void xpi_exip_apply_ram(const exip_region_param_t *p) {
    uint32_t xpi_base = (uint32_t)BOARD_APP_XPI_NOR_XPI_BASE;
    uint32_t reg_base = xpi_base + 0xD00UL;
    uint32_t end_addr = (p->start + p->len) & ~0x3FFUL;

    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x00UL) = le32_read(p->key + 0U);
    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x04UL) = le32_read(p->key + 4U);
    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x08UL) = le32_read(p->key + 8U);
    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x0CUL) = le32_read(p->key + 12U);
    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x10UL) = le32_read(p->ctr + 4U);
    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x14UL) = le32_read(p->ctr + 0U);
    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x18UL) = p->start;
    *(volatile uint32_t *)(uintptr_t)(reg_base + 0x1CUL) = end_addr | 0x3UL;

    ROM_API_TABLE_ROOT->xpi_driver_if->software_reset(BOARD_APP_XPI_NOR_XPI_BASE);
    *(volatile uint32_t *)(uintptr_t)(xpi_base + 0xC00UL) |= 0x80000000UL;

    l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
    __asm volatile("fence.i" ::: "memory");
    s_exip_enabled = true;
}

ATTR_RAMFUNC __attribute__((noinline)) static void xpi_exip_clear_ram(void) {
    uint32_t xpi_base = (uint32_t)BOARD_APP_XPI_NOR_XPI_BASE;
    *(volatile uint32_t *)(uintptr_t)(xpi_base + 0xC00UL) &= ~0x80000000UL;
    *(volatile uint32_t *)(uintptr_t)(xpi_base + 0xD1CUL) &= ~0x00000002UL;
    ROM_API_TABLE_ROOT->xpi_driver_if->software_reset(BOARD_APP_XPI_NOR_XPI_BASE);

    l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
    __asm volatile("fence.i" ::: "memory");
    s_exip_enabled = false;
}

ATTR_RAMFUNC __attribute__((noinline)) static bool nor_ensure_init(void) {
    if (s_nor_ready) return true;
    xpi_nor_config_option_t opt;
    opt.header.U = BOARD_APP_XPI_NOR_CFG_OPT_HDR;
    opt.option0.U = BOARD_APP_XPI_NOR_CFG_OPT_OPT0;
    opt.option1.U = BOARD_APP_XPI_NOR_CFG_OPT_OPT1;

    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    hpm_stat_t st = rom_xpi_nor_auto_config(BOARD_APP_XPI_NOR_XPI_BASE, &s_nor_cfg, &opt);
    if (s_active_exip_valid) {
        xpi_exip_apply_ram(&s_active_exip);
    } else {
        l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
        __asm volatile("fence.i" ::: "memory");
    }
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    if (st == status_success) {
        s_nor_ready = true;
        return true;
    }
    return false;
}

ATTR_RAMFUNC __attribute__((noinline)) static bool nor_erase_sector_ram(uint32_t offset) {
    if (!nor_ensure_init()) return false;
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    hpm_stat_t st = rom_xpi_nor_erase_sector(BOARD_APP_XPI_NOR_XPI_BASE,
                                             xpi_xfer_channel_auto,
                                             &s_nor_cfg,
                                             offset);
    if (s_active_exip_valid) {
        xpi_exip_apply_ram(&s_active_exip);
    } else {
        l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
        __asm volatile("fence.i" ::: "memory");
    }
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    return st == status_success;
}

ATTR_RAMFUNC __attribute__((noinline)) static bool nor_program_ram(uint32_t offset, const uint32_t *ram_words, uint32_t len) {
    if (!nor_ensure_init()) return false;
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    hpm_stat_t st = rom_xpi_nor_program(BOARD_APP_XPI_NOR_XPI_BASE,
                                        xpi_xfer_channel_auto,
                                        &s_nor_cfg,
                                        ram_words,
                                        offset,
                                        len);
    if (s_active_exip_valid) {
        xpi_exip_apply_ram(&s_active_exip);
    } else {
        l1c_cctl_cmd(HPM_L1C_CCTL_CMD_L1D_WBINVAL_ALL);
        __asm volatile("fence.i" ::: "memory");
    }
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    return st == status_success;
}

uint8_t boot_hw_mode(void) {
    return (uint8_t)USB_I2C_BOOT_MODE;
}

uint32_t boot_hw_running_ver_packed(void) {
    return ubt_pack_ver(USB_I2C_FW_MAJOR, USB_I2C_FW_MINOR, USB_I2C_FW_PATCH);
}

static void read_otp_words_be(uint32_t start_word, uint32_t nwords, uint8_t *out) {
    uint32_t k = 0U;
    for (uint32_t i = 0U; i < nwords; i++) {
        uint32_t w = ROM_API_TABLE_ROOT->otp_driver_if->read_from_shadow(start_word + i);
        out[k++] = (uint8_t)(w >> 24U);
        out[k++] = (uint8_t)(w >> 16U);
        out[k++] = (uint8_t)(w >> 8U);
        out[k++] = (uint8_t)w;
    }
}

void boot_hw_read_uid(uint8_t uid[16]) {
    read_otp_words_be(OTP_TABLE_DIE_TRACE_OFFSET, 4U, uid);
}

static bool otp_words_nonzero(uint32_t start_word, uint32_t nwords) {
    uint32_t acc = 0U;
    for (uint32_t i = 0U; i < nwords; i++) {
        acc |= ROM_API_TABLE_ROOT->otp_driver_if->read_from_shadow(start_word + i);
    }
    return acc != 0U;
}

void boot_hw_derive_device_keys(uint8_t dek_a[16],
                                uint8_t dek_staging[16],
                                uint8_t *out_enc_flags) {
    static const uint32_t SEED_WORDS[8] = {
        0x55425431UL, 0x4B45594DUL, 0x44455631UL, 0x48504D36UL,
        0x33363036UL, 0x32363053UL, 0x45435552UL, 0x454B4446UL
    };
    static const uint8_t PROBE_DOM[17] = "UBT_KEYM_PROBE_V1";
    static const uint8_t KDF_PRE[10] = "UBT_DEK_V1";
    static const uint8_t KDF_POST[13] = "EXIP_SLOT_KEY";

    uint8_t flags = 0U;
    uint8_t uid[16];
    uint8_t uuid[16];
    uint8_t hw_mac[16];
    memset(hw_mac, 0, sizeof(hw_mac));

    read_otp_words_be(OTP_TABLE_DIE_TRACE_OFFSET, 4U, uid);
    read_otp_words_be(OTP_TABLE_UUID_OFFSET, 4U, uuid);
    if (otp_words_nonzero(OTP_TABLE_MASTER_KEY_OFFSET, 8U)) {
        flags |= UBT_ENC_FLAG_OTP_MK;
    }

    /* Program sequential domain seed into KEYM SOFTMKEY to activate per-chip scrambled key */
    for (uint32_t i = 0U; i < 8U; i++) {
        HPM_KEYM->SOFTMKEY[i] = SEED_WORDS[i];
    }

    /* KEY_SEL=5 mixes fuse master key (if programmed) XOR scrambled SOFTMKEY; fallback KEY_SEL=4 */
    if ((HPM_KEYM->NSC_KEY_CTL & KEYM_NSC_KEY_CTL_LOCK_NSC_CTL_MASK) == 0U) {
        HPM_KEYM->NSC_KEY_CTL = KEYM_NSC_KEY_CTL_KEY_SEL_SET(5U);
        if ((HPM_KEYM->NSC_KEY_CTL & KEYM_NSC_KEY_CTL_SK_VAL_MASK) == 0U) {
            HPM_KEYM->NSC_KEY_CTL = KEYM_NSC_KEY_CTL_KEY_SEL_SET(4U);
        }
    }
    if ((HPM_KEYM->SEC_KEY_CTL & KEYM_SEC_KEY_CTL_LOCK_SEC_CTL_MASK) == 0U) {
        HPM_KEYM->SEC_KEY_CTL = KEYM_SEC_KEY_CTL_KEY_SEL_SET(5U) | KEYM_SEC_KEY_CTL_SMK_SEL_SET(1U);
        if ((HPM_KEYM->SEC_KEY_CTL & KEYM_SEC_KEY_CTL_SK_VAL_MASK) == 0U) {
            HPM_KEYM->SEC_KEY_CTL = KEYM_SEC_KEY_CTL_KEY_SEL_SET(4U) | KEYM_SEC_KEY_CTL_SMK_SEL_SET(1U);
        }
    }

    if (((HPM_KEYM->NSC_KEY_CTL & KEYM_NSC_KEY_CTL_SK_VAL_MASK) != 0U) ||
        ((HPM_KEYM->SEC_KEY_CTL & KEYM_SEC_KEY_CTL_SK_VAL_MASK) != 0U)) {
        uint8_t probe_digest[32];
        bridge_sha256_t psha;
        bridge_sha256_init(&psha);
        bridge_sha256_update(&psha, uid, 16U);
        bridge_sha256_update(&psha, uuid, 16U);
        bridge_sha256_update(&psha, PROBE_DOM, sizeof(PROBE_DOM));
        bridge_sha256_final(&psha, probe_digest);

        memcpy(s_sdp_in, probe_digest, 16U);
        memset(s_sdp_out, 0, sizeof(s_sdp_out));

        clock_add_to_group(clock_sdp, 0U);
        rom_sdp_init();

        sdp_aes_ctx_t *p_ctx = (sdp_aes_ctx_t *)core_local_mem_to_sys_address(HPM_CORE0, (uint32_t)(uintptr_t)&s_sdp_ctx);
        uint8_t *p_in = (uint8_t *)core_local_mem_to_sys_address(HPM_CORE0, (uint32_t)(uintptr_t)s_sdp_in);
        uint8_t *p_out = (uint8_t *)core_local_mem_to_sys_address(HPM_CORE0, (uint32_t)(uintptr_t)s_sdp_out);

        if (rom_sdp_aes_set_key(p_ctx, NULL, sdp_aes_keybits_128, UBT_KEYM_SDP_IDX) == status_success &&
            rom_sdp_aes_crypt_ecb(p_ctx, sdp_aes_op_encrypt, 16U, p_in, p_out) == status_success) {
            uint8_t acc = 0U;
            for (uint32_t i = 0U; i < 16U; i++) acc |= s_sdp_out[i];
            if (acc != 0U && memcmp(s_sdp_out, s_sdp_in, 16U) != 0) {
                memcpy(hw_mac, s_sdp_out, 16U);
                flags |= UBT_ENC_FLAG_HW_KEYM;
            }
        }
        rom_sdp_deinit();
        memset(s_sdp_in, 0, sizeof(s_sdp_in));
        memset(s_sdp_out, 0, sizeof(s_sdp_out));
        memset(probe_digest, 0, sizeof(probe_digest));
    }

    uint32_t target_le = (uint32_t)UBT_TARGET_CURRENT;
    uint8_t target_bytes[4] = {
        (uint8_t)target_le,
        (uint8_t)(target_le >> 8U),
        (uint8_t)(target_le >> 16U),
        (uint8_t)(target_le >> 24U)
    };

    bridge_sha256_t sha;
    bridge_sha256_init(&sha);
    bridge_sha256_update(&sha, KDF_PRE, sizeof(KDF_PRE));
    bridge_sha256_update(&sha, target_bytes, 4U);
    bridge_sha256_update(&sha, uid, 16U);
    bridge_sha256_update(&sha, uuid, 16U);
    bridge_sha256_update(&sha, hw_mac, 16U);
    bridge_sha256_update(&sha, KDF_POST, sizeof(KDF_POST));

    uint8_t key_mat[32];
    bridge_sha256_final(&sha, key_mat);
    memcpy(dek_a, key_mat, 16U);
    memcpy(dek_staging, key_mat + 16U, 16U);

    memset(key_mat, 0, sizeof(key_mat));
    memset(hw_mac, 0, sizeof(hw_mac));
    memset(uid, 0, sizeof(uid));
    memset(uuid, 0, sizeof(uuid));

    if (out_enc_flags != NULL) *out_enc_flags = flags;
}

void boot_hw_random(uint8_t *buf, uint32_t len) {
    if (buf == NULL || len == 0U) return;

    clock_add_to_group(clock_rng, 0U);
    if (rng_init(HPM_RNG) == status_success &&
        rng_rand_wait(HPM_RNG, buf, len) == status_success) {
        uint8_t acc = 0U;
        for (uint32_t i = 0U; i < len; i++) acc |= buf[i];
        if (acc != 0U) return;
    }

    uint8_t uid[16];
    boot_hw_read_uid(uid);
    uint32_t done = 0U;
    while (done < len) {
        uint64_t ticks = mchtmr_get_count(HPM_MCHTMR);
        s_prng_ctr += 1U;
        uint8_t seed_in[28];
        memcpy(seed_in, uid, 16U);
        memcpy(seed_in + 16U, &ticks, 8U);
        memcpy(seed_in + 24U, &s_prng_ctr, 4U);
        uint8_t digest[32];
        bridge_sha256(seed_in, sizeof(seed_in), digest);
        uint32_t take = len - done;
        if (take > 32U) take = 32U;
        memcpy(buf + done, digest, take);
        done += take;
    }
    memset(uid, 0, sizeof(uid));
}

uint8_t boot_hw_otp_security_flags(void) {
    uint8_t flags = 0U;
    if (otp_words_nonzero(OTP_TABLE_PUBLIC_KEY_HASH_OFFSET, 8U)) {
        flags |= UBT_OTP_SEC_PKH;
    }
    if (otp_words_nonzero(OTP_TABLE_EXIP0_KEY_OFFSET, 4U)) {
        flags |= UBT_OTP_SEC_EXIP0;
    }
    uint32_t ctrl = ROM_API_TABLE_ROOT->otp_driver_if->read_from_shadow(OTP_TABLE_LIFECYCLE_A_OFFSET);
    if ((ctrl & (OTP_TABLE_JTAG_DISABLE_MASK | OTP_TABLE_DEBUG_DISABLE_MASK)) != 0U) {
        flags |= UBT_OTP_SEC_JTAG_LOCK;
    }
    if ((ctrl & (OTP_TABLE_LIFECYCLE_A_MASK | OTP_TABLE_LIFECYCLE_B_MASK)) != 0U) {
        flags |= UBT_OTP_SEC_LIFECYCLE;
    }
    return flags;
}

ATTR_RAMFUNC bool boot_hw_exip_keystream_sector(uint32_t flash_offset,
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

    exip_region_param_t param;
    param.start = (uint32_t)UBT_APP_LOAD_ADDR;
    param.len = align_up_4k_u32(region_len);
    for (uint32_t i = 0U; i < 16U; i++) param.key[i] = key[i];
    for (uint32_t i = 0U; i < 8U; i++) param.ctr[i] = ctr[i];

    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    xpi_exip_apply_ram(&param);

    const volatile uint32_t *src = (const volatile uint32_t *)(uintptr_t)(UBT_FLASH_BASE + flash_offset);
    for (uint32_t i = 0U; i < UBT_SECTOR_SIZE / 4U; i++) {
        uint32_t w = src[i];
        out_ks[(i * 4U) + 0U] = (uint8_t)w;
        out_ks[(i * 4U) + 1U] = (uint8_t)(w >> 8U);
        out_ks[(i * 4U) + 2U] = (uint8_t)(w >> 16U);
        out_ks[(i * 4U) + 3U] = (uint8_t)(w >> 24U);
    }

    if (s_active_exip_valid) {
        xpi_exip_apply_ram(&s_active_exip);
    } else {
        xpi_exip_clear_ram();
    }
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);

    /* Flash sector was freshly erased to 0xFF, so EXIP read yielded 0xFF ^ keystream. */
    for (uint32_t i = 0U; i < UBT_SECTOR_SIZE; i++) {
        out_ks[i] ^= 0xFFU;
    }
    return true;
}

ATTR_RAMFUNC bool boot_hw_exip_enable_slot_a(uint32_t region_len,
                                             const uint8_t key[16],
                                             const uint8_t ctr[8]) {
    if (key == NULL || ctr == NULL || region_len == 0U || region_len > UBT_SLOT_SIZE) return false;
    exip_region_param_t param;
    param.start = (uint32_t)UBT_APP_LOAD_ADDR;
    param.len = align_up_4k_u32(region_len);
    for (uint32_t i = 0U; i < 16U; i++) param.key[i] = key[i];
    for (uint32_t i = 0U; i < 8U; i++) param.ctr[i] = ctr[i];

    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    xpi_exip_apply_ram(&param);
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    return true;
}

ATTR_RAMFUNC void boot_hw_exip_disable_slot_a(void) {
    if (s_active_exip_valid) return;
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    xpi_exip_clear_ram();
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
}

bool boot_hw_exip_is_active(void) {
    return s_exip_enabled;
}

void boot_hw_exip_capture_active(uint32_t region_len,
                                 const uint8_t key[16],
                                 const uint8_t ctr[8]) {
    if (key == NULL || ctr == NULL || region_len == 0U || region_len > UBT_SLOT_SIZE) return;
    s_active_exip.start = (uint32_t)UBT_APP_LOAD_ADDR;
    s_active_exip.len = align_up_4k_u32(region_len);
    memcpy(s_active_exip.key, key, 16U);
    memcpy(s_active_exip.ctr, ctr, 8U);
    s_active_exip_valid = true;
    s_exip_enabled = ((*(const volatile uint32_t *)(uintptr_t)((uint32_t)BOARD_APP_XPI_NOR_XPI_BASE + 0xC00UL)) & 0x80000000UL) != 0U;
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
