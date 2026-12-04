#ifndef I2C_INT_HW_H
#define I2C_INT_HW_H

#include <stdbool.h>
#include <stdint.h>

enum {
    I2C_INT_EDGE_NONE = 0U,
    I2C_INT_EDGE_FALLING = 1U,
    I2C_INT_EDGE_RISING = 2U,
    I2C_INT_EDGE_BOTH = 3U,
};

enum {
    I2C_INT_PULL_NONE = 0U,
    I2C_INT_PULL_UP = 1U,
    I2C_INT_PULL_DOWN = 2U,
};

/* Board-owned hardware boundary for dedicated I2C INT input (PZ06 / J28[8]). */
void i2c_int_hw_init(void);
void i2c_int_hw_configure(bool enable, uint8_t edge_mode, uint8_t pull);
bool i2c_int_hw_read_level(void);
uint64_t i2c_int_hw_now_us(void);
void i2c_int_hw_irq_lock(void);
void i2c_int_hw_irq_unlock(void);

/* Implemented in portable i2c_int.c and invoked from GPIO0_Z ISR (or tests). */
void i2c_int_on_edge_isr(uint64_t timestamp_us, bool rising);

#endif
