#ifndef BRIDGE_COMMON_BOOT_IMAGE_H
#define BRIDGE_COMMON_BOOT_IMAGE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Flash partition geometry on HPM6360 XPI0 NOR (16 MiB total, 4 KiB sectors) */
#define UBT_FLASH_BASE         0x80000000UL
#define UBT_SECTOR_SIZE        4096U
#define UBT_BL_OFFSET          0x00000000UL
#define UBT_BL_SIZE            0x00040000UL /* 256 KiB, read-only / never erased via USB */
#define UBT_SLOT_A_OFFSET      0x00040000UL /* 1 MiB Active raw flash_dfu Slot A */
#define UBT_SLOT_B_OFFSET      0x00140000UL /* 1 MiB Staging Slot B ([header][payload]) */
#define UBT_SLOT_C_OFFSET      0x00240000UL /* 1 MiB Confirmed Backup Slot C */
#define UBT_SLOT_SIZE          0x00100000UL
#define UBT_META0_OFFSET       0x00340000UL /* 4 KiB Ping-Pong Meta 0 */
#define UBT_META1_OFFSET       0x00341000UL /* 4 KiB Ping-Pong Meta 1 */
#define UBT_FLASH_WRITE_MIN    UBT_SLOT_A_OFFSET
#define UBT_FLASH_WRITE_END    0x00342000UL

#define UBT_APP_LOAD_ADDR      (UBT_FLASH_BASE + UBT_SLOT_A_OFFSET) /* 0x80040000UL */
#define UBT_HPM_DFU_SIG        0x48504D21U /* "HPM!" header magic of flash_dfu */

#define UBT_FW_MAGIC           0x31464255U /* 'U','B','F','1' little-endian */
#define UBT_FW_HDR_VERSION     1U
#define UBT_FW_HDR_SIZE        256U
#define UBT_FW_SIGN_INPUT_LEN  72U         /* bytes 0x00..0x47 signed by Ed25519 */
#define UBT_TARGET_HPM6360     1U
#define UBT_TARGET_HPM6260     2U
#ifndef UBT_TARGET_CURRENT
#define UBT_TARGET_CURRENT     UBT_TARGET_HPM6360
#endif
#if UBT_TARGET_CURRENT == UBT_TARGET_HPM6260
#define UBT_TARGET_MCU_NAME    "HPM6260"
#else
#define UBT_TARGET_MCU_NAME    "HPM6360"
#endif
#define UBT_PAYLOAD_MAX        (UBT_SLOT_SIZE - UBT_FW_HDR_SIZE)

#define UBT_META_MAGIC         0x4D544255U /* 'U','B','T','M' little-endian */
#define UBT_META_VERSION       2U
#define UBT_META_SIZE          128U
#define UBT_MAX_TRIAL_ATTEMPTS 3U

/* Per-device Flash encryption mode & capability flags */
#define UBT_ENC_MODE_NONE      0U
#define UBT_ENC_MODE_EXIP_V1   1U

#define UBT_ENC_FLAG_SLOT_A_ENC  0x01U
#define UBT_ENC_FLAG_STAGING_ENC 0x02U
#define UBT_ENC_FLAG_HW_KEYM     0x04U
#define UBT_ENC_FLAG_OTP_MK      0x08U
#define UBT_ENC_FLAG_EXIP_ACTIVE 0x10U

#define UBT_OTP_SEC_PKH        0x01U
#define UBT_OTP_SEC_EXIP0      0x02U
#define UBT_OTP_SEC_JTAG_LOCK  0x04U
#define UBT_OTP_SEC_LIFECYCLE  0x08U

/* Boot modes reported by CMD_BOOT_INFO (0x60) */
enum {
    UBT_MODE_STANDALONE = 0,
    UBT_MODE_BOOTLOADER = 1,
    UBT_MODE_SLOT_APP   = 2
};

/* Power-fail-safe 3-slot FSM states */
enum {
    UBT_STATE_EMPTY          = 0,
    UBT_STATE_CONFIRMED      = 1,
    UBT_STATE_COPY_B_TO_A    = 2,
    UBT_STATE_TRIAL          = 3,
    UBT_STATE_ROLLBACK_C_TO_A = 4
};

/* Detailed reason/error codes returned in response detail word / last_error */
enum {
    UBT_ERR_NONE                  = 0,
    UBT_ERR_ROLLBACK_MAX_ATTEMPTS = 1,
    UBT_ERR_ACTIVE_CORRUPT        = 2,
    UBT_ERR_NO_BACKUP             = 3,
    UBT_ERR_BACKUP_CORRUPT        = 4,
    UBT_ERR_BAD_MAGIC             = 10,
    UBT_ERR_BAD_HDR_VER           = 11,
    UBT_ERR_BAD_TARGET            = 12,
    UBT_ERR_BAD_LOAD_ADDR         = 13,
    UBT_ERR_BAD_SIZE              = 14,
    UBT_ERR_BAD_HDR_CRC           = 15,
    UBT_ERR_BAD_SIG               = 16,
    UBT_ERR_BAD_HASH              = 17,
    UBT_ERR_BAD_DFU_SIG           = 18,
    UBT_ERR_FLASH_IO              = 19,
    UBT_ERR_NOT_BOOTLOADER        = 20,
    UBT_ERR_BAD_OFFSET            = 21,
    UBT_ERR_NO_UPLOAD             = 22,
    UBT_ERR_NOT_VERIFIED          = 23,
    UBT_ERR_EMPTY_SLOT            = 24,
    UBT_ERR_BINDING_MISMATCH      = 25,
    UBT_ERR_CRYPTO_HW             = 26
};

/* Wire/flash 256-byte signed firmware header */
typedef struct {
    uint32_t magic;
    uint16_t header_version;
    uint16_t header_size;
    uint32_t target_id;
    uint32_t flags;
    uint32_t load_addr;
    uint32_t payload_size;
    uint32_t fw_major;
    uint32_t fw_minor;
    uint32_t fw_patch;
    uint32_t build_seq;
    uint8_t payload_sha256[32];
    uint8_t signature[64];
    uint8_t reserved[116];
    uint32_t header_crc32;
} ubt_fw_header_t;

/* 128-byte ping-pong boot metadata (v2 with per-device EXIP binding) */
typedef struct {
    uint32_t magic;
    uint32_t format_version;
    uint32_t seq;
    uint8_t state;
    uint8_t boot_attempts;
    uint8_t max_attempts;
    uint8_t last_error;
    uint32_t active_size;
    uint32_t active_ver_packed;
    uint32_t active_build_seq;
    uint8_t active_sha256[32];
    uint8_t enc_mode;
    uint8_t enc_flags;
    uint8_t reserved0[2];
    uint8_t slot_a_nonce[8];
    uint8_t slot_b_nonce[8];
    uint8_t slot_c_nonce[8];
    uint8_t device_binding_tag[16];
    uint8_t reserved1[20];
    uint32_t crc32;
} ubt_boot_meta_t;

typedef bool (*ubt_read_fn)(void *ctx, uint32_t rel_offset, uint8_t *buf, uint32_t len);

/* Non-production bench development Ed25519 public key */
extern const uint8_t UBT_DEV_SIGN_PUBKEY[32];

uint32_t ubt_crc32_ieee(const uint8_t *data, size_t len);
uint32_t ubt_pack_ver(uint32_t major, uint32_t minor, uint32_t patch);

void ubt_fw_header_decode(const uint8_t raw[UBT_FW_HDR_SIZE], ubt_fw_header_t *out);
void ubt_fw_header_encode(const ubt_fw_header_t *hdr, uint8_t raw[UBT_FW_HDR_SIZE]);

/* Verify only the 256-byte header (magic, CRC32, size, load_addr, Ed25519 signature). */
uint32_t ubt_fw_header_verify(const uint8_t raw[UBT_FW_HDR_SIZE],
                              const uint8_t pubkey[32],
                              ubt_fw_header_t *out_hdr);

/* Verify full firmware header + streamed payload (HPM! signature + SHA-256). */
uint32_t ubt_fw_stream_verify(const uint8_t raw_hdr[UBT_FW_HDR_SIZE],
                              const uint8_t pubkey[32],
                              ubt_read_fn read_cb,
                              void *read_ctx,
                              ubt_fw_header_t *out_hdr);

/* Sign a payload in memory for an explicit target_id (used by native unit tests). */
bool ubt_fw_image_sign_target(const uint8_t *payload,
                              uint32_t payload_size,
                              uint32_t target_id,
                              uint32_t major,
                              uint32_t minor,
                              uint32_t patch,
                              uint32_t build_seq,
                              const uint8_t seed[32],
                              uint8_t out_hdr_raw[UBT_FW_HDR_SIZE]);

/* Sign a payload in memory (used by native unit tests & image packing helpers). */
bool ubt_fw_image_sign(const uint8_t *payload,
                       uint32_t payload_size,
                       uint32_t major,
                       uint32_t minor,
                       uint32_t patch,
                       uint32_t build_seq,
                       const uint8_t seed[32],
                       uint8_t out_hdr_raw[UBT_FW_HDR_SIZE]);

bool ubt_meta_decode(const uint8_t raw[UBT_META_SIZE], ubt_boot_meta_t *out);
void ubt_meta_encode(const ubt_boot_meta_t *meta, uint8_t raw[UBT_META_SIZE]);

void ubt_compute_binding_tag(const uint8_t dek_a[16],
                             const ubt_boot_meta_t *meta,
                             uint8_t out_tag[16]);
void ubt_compute_key_fingerprint(const uint8_t dek_a[16], uint8_t out_fp[8]);
bool ubt_consttime_eq(const uint8_t *a, const uint8_t *b, size_t len);

#endif
