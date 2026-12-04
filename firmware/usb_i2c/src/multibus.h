#ifndef MULTIBUS_H
#define MULTIBUS_H
#include <stdbool.h>
#include <stdint.h>

#define MB_MAX_SPI 480U
#define MB_PWM_MAX_HZ 500000U
#define MB_PWM_MIN_MILLIHZ 1000U
#define MB_PWM_MAX_MILLIHZ 500000000U
#define MB_SPI_MIN_HZ 100000U
#define MB_SPI_MAX_HZ 8000000U
#define MB_LEASE_MS 2000U
#define MB_PENDING 255U
enum { MB_CAPS = 0x20, MB_STATE, MB_PWM, MB_CAPTURE, MB_SPI, MB_KEEPALIVE, MB_STOP, MB_PWM_MILLIHZ };
enum { MB_STOPPED, MB_WAITING, MB_VALID, MB_NO_SIGNAL, MB_OUT_OF_RANGE };
typedef struct {
    bool pwm_enabled, capture_enabled;
    uint8_t capture_status;
    uint32_t pwm_millihz, period, high, clock_hz;
    uint32_t capture_period, capture_high, sequence, sample_ms, timeout_ms;
} mb_state_t;

void mb_init(void);
void mb_abort(void);
void mb_poll(void);
uint8_t mb_start(uint8_t cmd, const uint8_t *data, uint16_t wlen, uint16_t rlen,
                 uint8_t *out, uint16_t *out_len, uint32_t *detail);
bool mb_result(uint8_t *out, uint16_t *out_len, uint8_t *status, uint32_t *detail);
bool mb_pwm_plan(uint32_t clock, uint32_t hz, uint32_t duty_ppm, uint32_t *period, uint32_t *high);
bool mb_pwm_plan_millihz(uint32_t clock, uint32_t millihz, uint32_t duty_ppm,
                        uint32_t *period, uint32_t *high);

/* Board-owned hardware boundary. No USB buffer is passed to DMA. */
uint32_t mb_hw_init(void);
uint32_t mb_hw_ms(void);
void mb_hw_pwm(uint32_t period, uint32_t high);
void mb_hw_pwm_stop(void);
void mb_hw_capture(bool enable);
bool mb_hw_sample(uint32_t *period, uint32_t *high, uint32_t *sample_ms);
uint32_t mb_hw_level(void);
uint8_t mb_hw_spi_start(uint32_t hz, uint8_t mode, bool lsb, const uint8_t *tx,
                        uint16_t len, uint32_t *actual, uint32_t *detail);
bool mb_hw_spi_result(uint8_t *rx, uint16_t len, uint8_t *status, uint32_t *detail);
void mb_hw_spi_abort(void);
#endif
