#ifndef BRIDGE_I2C_TIMING_H
#define BRIDGE_I2C_TIMING_H
#include <stdbool.h>
#include <stdint.h>
typedef struct {
    uint8_t multiplier, spike, setup, hold, ratio;
    uint16_t high;
    /* Register-only rate; never an instrument measurement. low_ns includes
     * the configured feedback allowance for the stretch deadline. */
    uint32_t actual_hz, low_ns;
} bridge_i2c_timing_t;
/* feedback_ns is a characterized board/bus delay per SCL period, or zero
 * without calibration. It affects rate selection, not the electrical minima. */
bool bridge_i2c_timing(uint32_t clock_hz, uint32_t requested_hz,
                       uint32_t feedback_ns, bridge_i2c_timing_t *out);
#endif
