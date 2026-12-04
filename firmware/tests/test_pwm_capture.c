#include "pwm_capture.h"
#include "multibus.h"
#include <assert.h>
#include <stdio.h>

static uint32_t edge(uint32_t millihz, unsigned cycle_ppm, unsigned phase)
{
    uint64_t n = (uint64_t)cycle_ppm * 100000000000ULL + (uint64_t)phase * millihz * 10000U;
    return (uint32_t)(n / ((uint64_t)millihz * 1000000U));
}
static void accuracy_model(void)
{
    const uint32_t rates[] = {1000, 1001, 1500, 10123, 123456, 1000000, 123456789,
        333333333, 450123456, 498753117, 499123450, 499999999, 500000000};
    unsigned count = 0;
    const uint32_t fractional_duties[] = {10001, 10010, 12345, 333333, 987654, 989999};
    for (unsigned f = 0; f < sizeof(rates) / sizeof(rates[0]); ++f) {
        for (unsigned d = 0; d < 99U + sizeof(fractional_duties) / sizeof(fractional_duties[0]); ++d) {
            uint32_t duty = d < 99U ? (d + 1U) * 10000U : fractional_duties[d - 99U];
            for (unsigned phase = 0; phase < 100; ++phase) {
                for (unsigned level = 0; level < 2; ++level) {
                    pwm_capture_pair_t pair;
                    pwm_capture_pair_reset(&pair);
                    uint32_t p = 0, h = 0;
                    for (unsigned cycle = 0; cycle < 3; ++cycle) {
                        uint32_t rising = edge(rates[f], cycle * 1000000U, phase);
                        unsigned high_cycle = level && cycle ? cycle - 1U : cycle;
                        uint32_t high = edge(rates[f], high_cycle * 1000000U + duty, phase) -
                            edge(rates[f], high_cycle * 1000000U, phase);
                        pwm_capture_snapshot_t v = {rising, cycle ? rising - edge(rates[f], (cycle - 1U) * 1000000U, phase) : 1U, high, level != 0};
                        bool ready = pwm_capture_pair(&pair, &v, &p, &h);
                        assert(ready == (cycle != 0));
                        if (!ready) continue;
                        uint64_t represented = (uint64_t)p * rates[f];
                        uint64_t wanted = 100000000000ULL;
                        uint64_t error = wanted > represented ? wanted - represented : represented - wanted;
                        assert(error * 100U <= represented); /* 1% frequency */
                        int64_t duty_error = (int64_t)h * 1000000 - (int64_t)duty * p;
                        if (duty_error < 0) duty_error = -duty_error;
                        assert((uint64_t)duty_error <= (uint64_t)p * 10000U); /* 1 percentage point */
                        ++count;
                    }
                }
            }
        }
    }
    printf("PASS %u coherent capture accuracy cases (1 Hz..500 kHz, 1..99%% including fractional duties, 100 phases)\n", count);
}
int main(void)
{
    pwm_capture_pair_t pair;
    uint32_t p = 0, h = 0;
    pwm_capture_pair_reset(&pair);
    pwm_capture_snapshot_t first = {100, 99, 2, false};
    pwm_capture_snapshot_t next = {300, 200, 198, false};
    assert(!pwm_capture_pair(&pair, &first, &p, &h));
    assert(pwm_capture_pair(&pair, &next, &p, &h) && p == 200 && h == 2);
    next = (pwm_capture_snapshot_t){900, 200, 2, false};
    assert(!pwm_capture_pair(&pair, &next, &p, &h)); /* skipped cycles cannot pair */
    pwm_capture_pair_reset(&pair); /* reload / stop / restart */
    assert(!pwm_capture_pair(&pair, &next, &p, &h));
    next = (pwm_capture_snapshot_t){1100, 200, 198, true};
    assert(pwm_capture_pair(&pair, &next, &p, &h) && p == 200 && h == 198);
    accuracy_model();
    for (uint32_t duty = 0; duty <= 1000000U; duty += 100U) {
        assert(mb_pwm_plan_millihz(100000000U, 500000000U, duty, &p, &h));
        assert(p == 200U && h <= p);
        if (duty && duty < 1000000U) assert(h && h < p);
    }
    assert(mb_pwm_plan_millihz(100000000U, 1500U, 500000U, &p, &h) && p == 66666667U);
    assert(!mb_pwm_plan_millihz(100000000U, 999U, 500000U, &p, &h));
    assert(!mb_pwm_plan_millihz(100000000U, 500000001U, 500000U, &p, &h));
    assert(!mb_pwm_plan_millihz(24000000U, 500000000U, 500000U, &p, &h));
    puts("PASS fractional output, nonconstant endpoints, request and resolution bounds");
}
