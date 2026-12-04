#include "multibus.h"
#include "i2c_port.h"
#include <string.h>

static mb_state_t s;
static uint32_t lease_ms, spi_ms, spi_hz;
static uint16_t spi_len;
static uint32_t get32(const uint8_t *b)
{ return (uint32_t)b[0] | ((uint32_t)b[1] << 8) | ((uint32_t)b[2] << 16) | ((uint32_t)b[3] << 24); }
static void put32(uint8_t *b, uint32_t n)
{ for (unsigned i = 0; i < 4; ++i) b[i] = (uint8_t)(n >> (8U * i)); }
static bool zeros(const uint8_t *b, unsigned n)
{ for (unsigned i = 0; i < n; ++i) if (b[i]) return false; return true; }

bool mb_pwm_plan(uint32_t clock, uint32_t hz, uint32_t duty, uint32_t *period, uint32_t *high)
{
    if (!hz || hz > MB_PWM_MAX_HZ) return false;
    return mb_pwm_plan_millihz(clock, hz * 1000U, duty, period, high);
}
bool mb_pwm_plan_millihz(uint32_t clock, uint32_t millihz, uint32_t duty,
                        uint32_t *period, uint32_t *high)
{
    if (!clock || millihz < MB_PWM_MIN_MILLIHZ || millihz > MB_PWM_MAX_MILLIHZ ||
        duty > 1000000U) return false;
    uint64_t scaled_clock = (uint64_t)clock * 1000U;
    uint64_t p = (scaled_clock + millihz / 2U) / millihz;
    if (p < 2U || p > UINT32_MAX - 1U) return false;
    /* Require enough resolution for the advertised 1% / 1 percentage point
     * contract, including a nonzero pulse for every nonconstant request. */
    if (p < 100U) return false;
    *period = (uint32_t)p;
    *high = (uint32_t)((p * duty + 500000U) / 1000000U);
    if (duty && duty < 1000000U) {
        if (!*high) *high = 1U;
        if (*high == *period) --*high;
    }
    uint64_t represented = p * millihz;
    uint64_t error = represented > scaled_clock ? represented - scaled_clock : scaled_clock - represented;
    if (error * 100U > represented) return false;
    uint64_t wanted_high = p * duty, actual_high = (uint64_t)*high * 1000000U;
    error = actual_high > wanted_high ? actual_high - wanted_high : wanted_high - actual_high;
    if (error > p * 10000U) return false;
    return true;
}
void mb_abort(void)
{
    mb_hw_pwm_stop(); mb_hw_capture(false); mb_hw_spi_abort();
    s.pwm_enabled = false; s.capture_enabled = false;
    s.pwm_millihz = 0; s.period = 0; s.high = 0;
    s.capture_status = MB_STOPPED; s.capture_period = 0; s.capture_high = 0;
    s.sequence = 0; spi_len = 0;
}
void mb_init(void)
{
    memset(&s, 0, sizeof(s)); s.clock_hz = mb_hw_init();
    s.timeout_ms = 3000U; mb_abort();
}
static void expire_output(uint32_t now)
{
    if (s.pwm_enabled && now - lease_ms >= MB_LEASE_MS) {
        mb_hw_pwm_stop(); s.pwm_enabled = false;
    }
}
static void expire_capture(uint32_t now)
{
    if (s.capture_enabled && now - s.sample_ms >= s.timeout_ms) {
        s.capture_status = MB_NO_SIGNAL; s.capture_period = 0; s.capture_high = 0;
    }
}
void mb_poll(void)
{
    uint32_t now = mb_hw_ms();
    expire_output(now);
    if (!s.capture_enabled) return;
    uint32_t period, high, sample_ms;
    if (mb_hw_sample(&period, &high, &sample_ms)) {
        s.sample_ms = sample_ms; ++s.sequence;
        bool valid = period && high && high < period &&
            (uint64_t)period <= (uint64_t)s.clock_hz + 1U &&
            ((uint64_t)period + 1U) * MB_PWM_MAX_HZ >= s.clock_hz;
        s.capture_status = valid ? MB_VALID : MB_OUT_OF_RANGE;
        s.capture_period = valid ? period : 0;
        s.capture_high = valid ? high : 0;
    }
    now = mb_hw_ms();
    expire_capture(now);
}
static void state(uint8_t *out)
{
    mb_poll(); uint32_t now = mb_hw_ms();
    expire_output(now);
    expire_capture(now);
    memset(out, 0, 48); out[0] = 2; out[1] = s.pwm_enabled; out[2] = s.capture_enabled; out[3] = s.capture_status;
    put32(out + 4, s.pwm_millihz); put32(out + 8, s.period); put32(out + 12, s.high);
    put32(out + 16, s.clock_hz); put32(out + 20, s.capture_period); put32(out + 24, s.capture_high);
    put32(out + 28, s.sequence); put32(out + 32, s.capture_enabled ? now - s.sample_ms : 0);
    put32(out + 36, mb_hw_level());
    put32(out + 40, s.pwm_enabled ? MB_LEASE_MS - (now - lease_ms) : 0);
    put32(out + 44, s.timeout_ms);
}
uint8_t mb_start(uint8_t cmd, const uint8_t *b, uint16_t wlen, uint16_t rlen,
                 uint8_t *out, uint16_t *n, uint32_t *detail)
{
    *n = 0; *detail = 0;
    if (cmd < MB_CAPS || cmd > MB_PWM_MILLIHZ) return BRIDGE_UNSUPPORTED;
    if (spi_len) return BRIDGE_BUSY;
    if (cmd == MB_CAPS) {
        if (wlen || rlen != 32) return BRIDGE_BAD_REQUEST;
        if (!s.clock_hz) return BRIDGE_UNSUPPORTED;
        memset(out, 0, 32); out[0] = 2; out[1] = 1; out[2] = 1; out[3] = 1;
        out[4] = (uint8_t)MB_MAX_SPI; out[5] = (uint8_t)(MB_MAX_SPI >> 8);
        put32(out + 8, 1); put32(out + 12, MB_PWM_MAX_HZ);
        put32(out + 16, MB_SPI_MIN_HZ); put32(out + 20, MB_SPI_MAX_HZ);
        put32(out + 24, MB_LEASE_MS); put32(out + 28, MB_PWM_MAX_HZ); *n = 32;
        return BRIDGE_OK;
    }
    if (!s.clock_hz) return BRIDGE_UNSUPPORTED;
    if (cmd == MB_KEEPALIVE) {
        if (wlen || rlen) return BRIDGE_BAD_REQUEST;
        lease_ms = mb_hw_ms(); return BRIDGE_OK;
    }
    if (cmd == MB_SPI) {
        if (wlen < 9 || b[4] > 3 || b[5] > 1) return BRIDGE_BAD_REQUEST;
        uint16_t len = (uint16_t)(b[6] | ((uint16_t)b[7] << 8));
        uint32_t hz = get32(b);
        if (!len || len > MB_MAX_SPI || wlen != 8U + len || rlen != 4U + len ||
            hz < MB_SPI_MIN_HZ || hz > MB_SPI_MAX_HZ) return BRIDGE_BAD_REQUEST;
        uint8_t st = mb_hw_spi_start(hz, b[4], b[5] != 0, b + 8, len, &spi_hz, detail);
        if (st != BRIDGE_OK) { mb_hw_spi_abort(); return st; }
        spi_len = len; spi_ms = mb_hw_ms(); return MB_PENDING;
    }
    if (rlen != 48) return BRIDGE_BAD_REQUEST;
    if (cmd == MB_STATE || cmd == MB_STOP) {
        if (wlen) return BRIDGE_BAD_REQUEST;
        if (cmd == MB_STOP) mb_abort();
    } else if (cmd == MB_PWM || cmd == MB_PWM_MILLIHZ) {
        if (wlen != 12 || b[0] > 1 || !zeros(b + 1, 3)) return BRIDGE_BAD_REQUEST;
        uint32_t frequency = get32(b + 4), duty = get32(b + 8), period = 0, high = 0;
        if (cmd == MB_PWM && frequency > MB_PWM_MAX_HZ) return BRIDGE_BAD_REQUEST;
        uint32_t millihz = cmd == MB_PWM ? frequency * 1000U : frequency;
        if (b[0] ? !mb_pwm_plan_millihz(s.clock_hz, millihz, duty, &period, &high) : (frequency || duty)) return BRIDGE_BAD_REQUEST;
        mb_hw_pwm_stop();
        if (b[0]) mb_hw_pwm(period, high);
        s.pwm_enabled = b[0] != 0; s.pwm_millihz = millihz; s.period = period; s.high = high; lease_ms = mb_hw_ms();
    } else if (cmd == MB_CAPTURE) {
        if (wlen != 8 || b[0] > 1 || !zeros(b + 1, 3)) return BRIDGE_BAD_REQUEST;
        uint32_t timeout = get32(b + 4);
        if (b[0] ? (timeout < 2000 || timeout > 10000) : timeout != 0) return BRIDGE_BAD_REQUEST;
        s.capture_enabled = b[0] != 0; mb_hw_capture(s.capture_enabled);
        s.capture_status = b[0] ? MB_WAITING : MB_STOPPED;
        if (b[0]) s.timeout_ms = timeout;
        s.sequence = 0; s.capture_period = 0; s.capture_high = 0; s.sample_ms = mb_hw_ms();
    }
    state(out); *n = 48; return BRIDGE_OK;
}
bool mb_result(uint8_t *out, uint16_t *n, uint8_t *status, uint32_t *detail)
{
    *n = 0; *detail = 0;
    if (!spi_len) { *status = BRIDGE_BAD_REQUEST; return true; }
    if (mb_hw_ms() - spi_ms >= 100U) {
        mb_hw_spi_abort(); spi_len = 0; *status = BRIDGE_TIMEOUT; return true;
    }
    if (!mb_hw_spi_result(out + 4, spi_len, status, detail)) return false;
    if (*status == BRIDGE_OK) { put32(out, spi_hz); *n = (uint16_t)(spi_len + 4U); }
    spi_len = 0; return true;
}
