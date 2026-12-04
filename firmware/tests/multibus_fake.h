#ifndef MULTIBUS_FAKE_H
#define MULTIBUS_FAKE_H
#include <stdbool.h>
#include <stdint.h>
extern uint32_t mb_fake_ms_step;
extern uint32_t mb_fake_ms, mb_fake_period, mb_fake_high;
extern unsigned mb_fake_starts, mb_fake_stops;
extern bool mb_fake_sample, mb_fake_spi_done, mb_fake_pwm, mb_fake_capture, mb_fake_cs;
#endif
