#include "i2c_int_fake.h"
#include "i2c_int_hw.h"

bool i2c_int_fake_enabled;
uint8_t i2c_int_fake_edge_mode;
uint8_t i2c_int_fake_pull;
bool i2c_int_fake_level;
uint64_t i2c_int_fake_time_us;
unsigned i2c_int_fake_lock_depth;

void i2c_int_fake_reset(void)
{
    i2c_int_fake_enabled = false;
    i2c_int_fake_edge_mode = I2C_INT_EDGE_NONE;
    i2c_int_fake_pull = I2C_INT_PULL_NONE;
    i2c_int_fake_level = true;
    i2c_int_fake_time_us = 1000ULL;
    i2c_int_fake_lock_depth = 0U;
}

void i2c_int_hw_init(void)
{
    i2c_int_fake_reset();
}

void i2c_int_hw_configure(bool enable, uint8_t edge_mode, uint8_t pull)
{
    i2c_int_fake_enabled = enable && (edge_mode != I2C_INT_EDGE_NONE);
    i2c_int_fake_edge_mode = i2c_int_fake_enabled ? edge_mode : I2C_INT_EDGE_NONE;
    i2c_int_fake_pull = pull;
}

bool i2c_int_hw_read_level(void)
{
    return i2c_int_fake_level;
}

uint64_t i2c_int_hw_now_us(void)
{
    return i2c_int_fake_time_us;
}

void i2c_int_hw_irq_lock(void)
{
    ++i2c_int_fake_lock_depth;
}

void i2c_int_hw_irq_unlock(void)
{
    if (i2c_int_fake_lock_depth > 0U) {
        --i2c_int_fake_lock_depth;
    }
}

void i2c_int_fake_fire_edge(uint64_t ts_us, bool rising)
{
    i2c_int_fake_time_us = ts_us;
    i2c_int_fake_level = rising;
    if (!i2c_int_fake_enabled) {
        return;
    }
    if ((i2c_int_fake_edge_mode == I2C_INT_EDGE_FALLING && !rising) ||
        (i2c_int_fake_edge_mode == I2C_INT_EDGE_RISING && rising) ||
        (i2c_int_fake_edge_mode == I2C_INT_EDGE_BOTH)) {
        i2c_int_on_edge_isr(ts_us, rising);
    }
}
