#include "pwm_capture.h"
#include <string.h>

void pwm_capture_pair_reset(pwm_capture_pair_t *pair)
{ memset(pair, 0, sizeof(*pair)); }

bool pwm_capture_pair(pwm_capture_pair_t *pair, const pwm_capture_snapshot_t *sample,
                      uint32_t *period, uint32_t *high)
{
    bool ready = false;
    if (!pair->seen) {
        pair->seen = true;
        pair->first_rising = sample->rising;
    } else if (sample->rising != pair->first_rising) {
        pair->primed = true;
    }
    if (pair->primed && sample->input_high) {
        *period = sample->period;
        *high = sample->high;
        ready = true;
    } else if (pair->primed && pair->pending &&
               sample->rising > pair->pending_rising &&
               sample->rising - pair->pending_rising == sample->period) {
        /* LOW may be the only long enough phase for a narrow HIGH pulse.
         * Save that HIGH and pair it only with the immediately next rise.
         * Never combine it with a later period after skipped input cycles. */
        *period = sample->period;
        *high = pair->pending_high;
        ready = true;
    }
    if (!sample->input_high) {
        pair->pending = true;
        pair->pending_rising = sample->rising;
        pair->pending_high = sample->high;
    }
    return ready;
}
