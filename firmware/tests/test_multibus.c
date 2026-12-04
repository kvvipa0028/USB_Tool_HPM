#include "multibus.h"
#include "multibus_fake.h"
#include "i2c_port.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
static void put32(uint8_t *b, uint32_t v)
{ for (unsigned i = 0; i < 4; ++i) b[i] = (uint8_t)(v >> (8U * i)); }
int main(void)
{
    uint8_t b[512] = {0}, out[512] = {0}, status;
    uint16_t n; uint32_t detail, p, h;
    assert(mb_pwm_plan(24000000, 1, 1000000, &p, &h) && p == 24000000 && h == p);
    assert(mb_pwm_plan(24000000, 100000, 0, &p, &h) && p == 240 && !h);
    assert(!mb_pwm_plan(24000000, 0, 0, &p, &h));
    assert(mb_pwm_plan(100000000, 500000, 500000, &p, &h) && p == 200 && h == 100);
    assert(!mb_pwm_plan(24000000, 500001, 0, &p, &h));
    assert(!mb_pwm_plan(24000000, 1000, 1000001, &p, &h));
    mb_init();
    assert(mb_start(MB_CAPS, b, 0, 32, out, &n, &detail) == 0 && n == 32);
    assert(out[0] == 2);
    b[0] = 1; put32(b + 4, 1500); put32(b + 8, 500000);
    assert(mb_start(MB_PWM_MILLIHZ, b, 12, 48, out, &n, &detail) == 0 && out[0] == 2);
    assert(out[4] == 0xdc && out[5] == 5);
    put32(b + 4, 999);
    unsigned rejected_starts = mb_fake_starts;
    assert(mb_start(MB_PWM_MILLIHZ, b, 12, 48, out, &n, &detail) == BRIDGE_BAD_REQUEST);
    assert(mb_fake_starts == rejected_starts);
    b[0] = 1; put32(b + 4, 1000); put32(b + 8, 400000);
    assert(mb_start(MB_PWM, b, 12, 48, out, &n, &detail) == 0 && mb_fake_pwm);
    unsigned starts = mb_fake_starts;
    b[1] = 1;
    assert(mb_start(MB_PWM, b, 12, 48, out, &n, &detail) == BRIDGE_BAD_REQUEST && starts == mb_fake_starts);
    b[1] = 0; mb_fake_ms = 1999; mb_poll(); assert(mb_fake_pwm);
    assert(mb_start(MB_KEEPALIVE, b, 0, 0, out, &n, &detail) == 0);
    mb_fake_ms = 3999; mb_poll(); assert(!mb_fake_pwm);
    mb_fake_ms=5000;
    assert(mb_start(MB_PWM,b,12,48,out,&n,&detail)==0);
    mb_fake_ms=6999;mb_fake_ms_step=1;
    assert(mb_start(MB_STATE,b,0,48,out,&n,&detail)==0 && !out[1]);
    mb_fake_ms_step=0;
    mb_fake_ms = UINT32_MAX - 100U;
    assert(mb_start(MB_PWM, b, 12, 48, out, &n, &detail) == 0);
    mb_fake_ms = 1900; mb_poll(); assert(!mb_fake_pwm); /* wrapping clock */
    memset(b, 0, sizeof(b)); b[0] = 1; put32(b + 4, 3000);
    assert(mb_start(MB_CAPTURE, b, 8, 48, out, &n, &detail) == 0 && out[3] == MB_WAITING);
    mb_fake_sample = true; mb_fake_period = 24000; mb_fake_high = 9600;
    assert(mb_start(MB_STATE, b, 0, 48, out, &n, &detail) == 0 && out[3] == MB_VALID);
    mb_fake_ms += 2999;mb_fake_ms_step=1;
    assert(mb_start(MB_STATE, b, 0, 48, out, &n, &detail) == 0 && out[3] == MB_NO_SIGNAL);
    mb_fake_ms_step=0;
    for (unsigned i = 20; i < 28; ++i) assert(out[i] == 0);
    memset(b, 0xA5, sizeof(b)); put32(b, 1000000); b[4] = 3; b[5] = 1;
    b[6] = (uint8_t)MB_MAX_SPI; b[7] = (uint8_t)(MB_MAX_SPI >> 8);
    assert(mb_start(MB_SPI, b, 488, 484, out, &n, &detail) == MB_PENDING);
    assert(mb_fake_cs && !mb_result(out, &n, &status, &detail));
    mb_fake_spi_done = true;
    assert(mb_result(out, &n, &status, &detail) && status == 0 && n == 484 && !mb_fake_cs);
    assert(memcmp(out + 4, b + 8, MB_MAX_SPI) == 0);
    mb_fake_spi_done = false;
    assert(mb_start(MB_SPI, b, 488, 484, out, &n, &detail) == MB_PENDING);
    mb_fake_ms += 100;
    assert(mb_result(out, &n, &status, &detail) && status == BRIDGE_TIMEOUT && !n && !mb_fake_cs);
    b[4] = 4; starts = mb_fake_starts;
    assert(mb_start(MB_SPI, b, 488, 484, out, &n, &detail) == BRIDGE_BAD_REQUEST && starts == mb_fake_starts);
    mb_abort(); assert(!mb_fake_pwm && !mb_fake_capture && !mb_fake_cs);
    puts("PASS multibus validation, quantization, lease/wrap, stale capture, SPI bounds/timeout/abort");
}
