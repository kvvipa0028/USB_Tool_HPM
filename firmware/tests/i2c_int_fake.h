#ifndef I2C_INT_FAKE_H
#define I2C_INT_FAKE_H

#include <stdbool.h>
#include <stdint.h>

extern bool i2c_int_fake_enabled;
extern uint8_t i2c_int_fake_edge_mode;
extern uint8_t i2c_int_fake_pull;
extern bool i2c_int_fake_level;
extern uint64_t i2c_int_fake_time_us;
extern unsigned i2c_int_fake_lock_depth;

void i2c_int_fake_reset(void);
void i2c_int_fake_fire_edge(uint64_t ts_us, bool rising);

#endif
