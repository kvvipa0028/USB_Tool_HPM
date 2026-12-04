#ifndef PWM_CAPTURE_H
#define PWM_CAPTURE_H
#include <stdbool.h>
#include <stdint.h>

/* A stable register snapshot in GPTMR PWM-measure mode. In HIGH, high belongs
 * to the preceding complete period; in LOW, it belongs to the current rise.
 * The board must reject mixed generations/widths and counter reloads. */
typedef struct {
    uint32_t rising, period, high;
    bool input_high;
} pwm_capture_snapshot_t;

typedef struct {
    bool seen, primed, pending;
    uint32_t first_rising, pending_rising, pending_high;
} pwm_capture_pair_t;

void pwm_capture_pair_reset(pwm_capture_pair_t *pair);
bool pwm_capture_pair(pwm_capture_pair_t *pair, const pwm_capture_snapshot_t *sample,
                      uint32_t *period, uint32_t *high);
#endif
