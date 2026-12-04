#ifndef I2C_INT_H
#define I2C_INT_H

#include <stdbool.h>
#include <stdint.h>

enum {
    CMD_I2C_INT_CAPS   = 0x1B,
    CMD_I2C_INT_CONFIG = 0x1C,
    CMD_I2C_INT_STATUS = 0x1D,
    CMD_I2C_INT_READ   = 0x1E,
    CMD_I2C_INT_CLEAR  = 0x1F,
};

#define I2C_INT_PENDING 252U

#define I2C_INT_MAX_WRITE         16U
#define I2C_INT_MAX_POST_WRITE    16U
#define I2C_INT_MAX_READ          256U
#define I2C_INT_RING_BYTES        8192U
#define I2C_INT_READ_MAX_BYTES    4096U
#define I2C_INT_REC_HDR           20U
#define I2C_INT_MAX_INTERVAL_US   10000000U

#define I2C_INT_CFG_FLAG_INITIAL_READ (1U << 0)
#define I2C_INT_CFG_FLAG_CLEAR_ON_ARM (1U << 1)

#define I2C_INT_REC_FLAG_RISING    (1U << 0)
#define I2C_INT_REC_FLAG_INITIAL   (1U << 1)
#define I2C_INT_REC_FLAG_POST_ERR  (1U << 2)
#define I2C_INT_REC_FLAG_COALESCED (1U << 3)

void i2c_int_init(void);
void i2c_int_abort(void);
void i2c_int_poll(void);
bool i2c_int_is_armed(void);

uint8_t i2c_int_start(uint8_t cmd, const uint8_t *data, uint16_t wlen, uint16_t rlen,
                      uint8_t *out, uint16_t *out_len, uint32_t *detail);
bool i2c_int_result(uint8_t *out, uint16_t *out_len, uint8_t *status, uint32_t *detail);

#endif
