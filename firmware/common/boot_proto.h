#ifndef BRIDGE_COMMON_BOOT_PROTO_H
#define BRIDGE_COMMON_BOOT_PROTO_H

#include <stdbool.h>
#include <stdint.h>

enum {
    CMD_BOOT_INFO    = 0x60,
    CMD_BOOT_BEGIN   = 0x61,
    CMD_BOOT_CHUNK   = 0x62,
    CMD_BOOT_FINISH  = 0x63,
    CMD_BOOT_COMMIT  = 0x64,
    CMD_BOOT_CONFIRM = 0x65,
    CMD_BOOT_REBOOT  = 0x66
};

typedef enum {
    BOOT_STARTUP_STAY = 0,
    BOOT_STARTUP_JUMP_APP = 1
} boot_startup_action_t;

void boot_proto_init(void);

/* Executed only by firmware/bootloader at power-on / reset before USB startup. */
boot_startup_action_t boot_engine_startup(void);

/* Execute synchronous USB boot command 0x60..0x66 using BRIDGE_* status codes. */
uint8_t boot_proto_handle(uint8_t cmd,
                          const uint8_t *in,
                          uint16_t wlen,
                          uint16_t rlen,
                          uint8_t *out,
                          uint16_t *out_len,
                          uint32_t *detail);

#endif
