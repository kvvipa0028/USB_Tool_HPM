#include "multibus.h"
#include "multibus_fake.h"
#include "i2c_port.h"
#include <string.h>
uint32_t mb_fake_ms_step;
uint32_t mb_fake_ms, mb_fake_period, mb_fake_high;
unsigned mb_fake_starts, mb_fake_stops;
bool mb_fake_sample, mb_fake_spi_done, mb_fake_pwm, mb_fake_capture, mb_fake_cs;
static uint8_t data[MB_MAX_SPI];
uint32_t mb_hw_init(void) { return 24000000U; }
uint32_t mb_hw_ms(void) { uint32_t now=mb_fake_ms; mb_fake_ms+=mb_fake_ms_step; return now; }
void mb_hw_pwm(uint32_t p, uint32_t h) { (void)p; (void)h; mb_fake_pwm = true; ++mb_fake_starts; }
void mb_hw_pwm_stop(void) { mb_fake_pwm = false; ++mb_fake_stops; }
void mb_hw_capture(bool b) { mb_fake_capture = b; }
bool mb_hw_sample(uint32_t *p, uint32_t *h, uint32_t *sample_ms)
{ if (!mb_fake_sample) return false; mb_fake_sample = false; *p = mb_fake_period; *h = mb_fake_high; *sample_ms = mb_fake_ms; return true; }
uint32_t mb_hw_level(void) { return 0; }
void mb_hw_spi_abort(void) { mb_fake_cs = false; }
uint8_t mb_hw_spi_start(uint32_t hz, uint8_t mode, bool lsb, const uint8_t *tx, uint16_t n,
                        uint32_t *actual, uint32_t *detail)
{ (void)mode; (void)lsb; memcpy(data, tx, n); *actual = hz; *detail = 0; mb_fake_cs = true; ++mb_fake_starts; return BRIDGE_OK; }
bool mb_hw_spi_result(uint8_t *rx, uint16_t n, uint8_t *status, uint32_t *detail)
{ if (!mb_fake_spi_done) return false; memcpy(rx, data, n); *status = BRIDGE_OK; *detail = 0; mb_fake_cs = false; return true; }
