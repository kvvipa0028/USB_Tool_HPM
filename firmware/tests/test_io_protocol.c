#include "bridge_protocol.h"
#include "io_uart.h"
#include "io_fake.h"
#include "multibus.h"
#include "multibus_fake.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

/* Stub I2C ports so bridge_protocol.c links cleanly. */
void bridge_port_state(uint8_t port, bridge_port_state_t *out) { (void)port; memset(out, 0, sizeof(*out)); }
uint8_t bridge_port_configure(uint8_t port, const bridge_port_config_t *c, bool cas, uint64_t expected)
{ (void)port; (void)c; (void)cas; (void)expected; return BRIDGE_BAD_REQUEST; }
uint8_t bridge_port_table_read(uint8_t port, uint16_t off, uint16_t n, uint8_t *out, uint64_t *gen)
{ (void)port; (void)off; (void)n; (void)out; (void)gen; return BRIDGE_BAD_REQUEST; }
uint8_t bridge_port_table_write(uint8_t port, uint16_t off, uint16_t n, const uint8_t *in, bool cas, uint64_t expected, uint64_t *gen)
{ (void)port; (void)off; (void)n; (void)in; (void)cas; (void)expected; (void)gen; return BRIDGE_BAD_REQUEST; }
uint8_t bridge_port_transfer_validate(const bridge_transfer_t *t) { (void)t; return BRIDGE_BAD_REQUEST; }
void bridge_port_transfer_start(const bridge_transfer_t *t) { (void)t; }
bool bridge_port_transfer_result(uint8_t port, bridge_result_t *r) { (void)port; (void)r; return false; }
uint8_t bridge_port_recover_start(uint8_t port) { (void)port; return BRIDGE_BAD_REQUEST; }
bool bridge_port_recover_result(uint8_t port, bridge_recovery_result_t *out) { (void)port; (void)out; return false; }
void bridge_ports_init(void) {}
void bridge_ports_poll(void) {}
void bridge_ports_abort(void) {}

static uint16_t get16(const uint8_t *b) { return (uint16_t)(b[0] | ((uint16_t)b[1] << 8)); }
static uint32_t get32(const uint8_t *b) { return (uint32_t)get16(b) | ((uint32_t)get16(b + 2) << 16); }
static void put16(uint8_t *b, uint16_t n) { b[0] = (uint8_t)n; b[1] = (uint8_t)(n >> 8); }
static void put32(uint8_t *b, uint32_t n) { put16(b, (uint16_t)n); put16(b + 2, (uint16_t)(n >> 16)); }

static bridge_protocol_t p;
static uint8_t req[4700], rsp[4700];

static uint32_t build_req(uint8_t cmd, uint8_t seq, uint16_t wlen, uint16_t rlen, uint16_t mps)
{
    memset(req, 0, sizeof(req));
    memset(rsp, 0xCC, sizeof(rsp));
    req[0] = cmd;
    req[1] = seq;
    put16(req + 4, wlen);
    put16(req + 6, rlen);
    uint32_t n = 8U + wlen;
    return n + ((n % mps == 0U) ? 1U : 0U);
}

static void dispatch(uint32_t n, uint16_t mps)
{
    bridge_protocol_start(&p, req, n, mps, rsp);
    assert(rsp[0] == req[0] && rsp[1] == req[1] && rsp[3] == 0);
}

static void gpio_tests(void)
{
    io_fake_reset();
    io_init();

    uint32_t n = build_req(CMD_GPIO_CAPS, 1, 0, 16, 64);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK && p.response_len == 24);
    assert(rsp[8] == 1 && rsp[9] == 8 && rsp[10] == 3);
    assert(get32(rsp + 12) == 0xFFU);

    io_fake_ext_input_mask = 0x55U;
    n = build_req(CMD_GPIO_STATE, 2, 0, 24, 64);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK && p.response_len == 32);
    assert(get32(rsp + 12) == 0U && get32(rsp + 16) == 0U && get32(rsp + 20) == 0x55U);

    /* Reject apply=0, out-of-range bit, or simultaneous pull-up + pull-down. */
    n = build_req(CMD_GPIO_CONFIG, 3, 20, 24, 64);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_BAD_REQUEST);

    n = build_req(CMD_GPIO_CONFIG, 4, 20, 24, 64);
    put32(req + 8, 0x101U);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_BAD_REQUEST);

    n = build_req(CMD_GPIO_CONFIG, 5, 20, 24, 64);
    put32(req + 8, 0x01U);
    put32(req + 20, 0x01U);
    put32(req + 24, 0x01U);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_BAD_REQUEST);

    /* Configure D0..D3 as outputs (0b1010) and D4 pull-up, D5 pull-down. */
    io_fake_ext_input_mask = 0x00U;
    n = build_req(CMD_GPIO_CONFIG, 6, 20, 24, 64);
    put32(req + 8, 0x3FU);   /* apply D0..D5 */
    put32(req + 12, 0x0FU);  /* D0..D3 output */
    put32(req + 16, 0x0AU);  /* D1, D3 high */
    put32(req + 20, 0x10U);  /* D4 pull-up */
    put32(req + 24, 0x20U);  /* D5 pull-down */
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK && p.response_len == 32);
    assert(get32(rsp + 12) == 0x0FU);
    assert(get32(rsp + 16) == 0x0AU);
    assert(get32(rsp + 20) == 0x1AU); /* outputs D1,D3 + pull-up D4 */
    assert(get32(rsp + 24) == 0x10U);
    assert(get32(rsp + 28) == 0x20U);

    n = build_req(CMD_GPIO_RESET, 7, 0, 24, 64);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK);
    assert(get32(rsp + 12) == 0U && get32(rsp + 24) == 0U && get32(rsp + 28) == 0U);
}

static void uart_tests(void)
{
    io_fake_reset();
    io_init();

    uint32_t n = build_req(CMD_UART_CAPS, 10, 0, 24, 64);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK && p.response_len == 32);
    assert(rsp[8] == 1 && rsp[9] == 1 && rsp[10] == 0x0F);
    assert(get32(rsp + 12) == 1200U && get32(rsp + 16) == 2000000U);
    assert(get16(rsp + 20) == 1024U && get16(rsp + 22) == 1024U);
    assert(get32(rsp + 24) == 4096U);

    /* Write/Read/Clear before Open must return NotOpen (10). */
    n = build_req(CMD_UART_WRITE, 11, 5, 8, 64);
    put16(req + 10, 1);
    req[12] = 0x41;
    dispatch(n, 64);
    assert(rsp[2] == IO_NOT_OPEN);

    n = build_req(CMD_UART_READ, 12, 4, 28, 64);
    put16(req + 10, 16);
    dispatch(n, 64);
    assert(rsp[2] == IO_NOT_OPEN);

    n = build_req(CMD_UART_CLEAR, 13, 4, 0, 64);
    dispatch(n, 64);
    assert(rsp[2] == IO_NOT_OPEN);

    /* Reject bad parameters and RTS/CTS (Unsupported). */
    n = build_req(CMD_UART_OPEN, 14, 12, 16, 64);
    req[9] = 8; req[10] = 0; req[11] = 1; put32(req + 12, 115200U); put32(req + 16, 1U);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_UNSUPPORTED);

    n = build_req(CMD_UART_OPEN, 15, 12, 16, 64);
    req[9] = 6; req[10] = 0; req[11] = 1; put32(req + 12, 115200U);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_BAD_REQUEST);

    /* Valid open. */
    n = build_req(CMD_UART_OPEN, 16, 12, 16, 64);
    req[9] = 8; req[10] = 2; req[11] = 1; put32(req + 12, 115200U);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK && p.response_len == 24);
    assert(rsp[8] == 0 && rsp[9] == 1 && get32(rsp + 12) == 115200U);

    /* Write 44 bytes (so READ of 44 bytes hits 8 + 12 + 44 = 64 B zero-pad boundary!). */
    n = build_req(CMD_UART_WRITE, 17, 4 + 44, 8, 64);
    assert(n == 56U);
    put16(req + 10, 44);
    for (uint8_t i = 0; i < 44; ++i) req[12 + i] = (uint8_t)(0x30 + i);
    dispatch(n, 64);
    while (!bridge_protocol_poll(&p)) {}
    assert(rsp[2] == BRIDGE_OK && p.response_len == 16);
    assert(get32(rsp + 8) == 44U && get32(rsp + 12) == 44U);

    /* Read 44 bytes: 8 + 12 + 44 = 64 -> padded to 65 with trailing 0. */
    n = build_req(CMD_UART_READ, 18, 4, 12 + 44, 64);
    put16(req + 10, 44);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK && p.response_len == 65);
    assert(rsp[64] == 0);
    assert(get16(rsp + 8) == 44U && get16(rsp + 10) == 0U);
    for (uint8_t i = 0; i < 44; ++i) assert(rsp[20 + i] == (uint8_t)(0x30 + i));

    /* Test 52 bytes -> 8 + 12 + 52 = 72 (no pad). */
    n = build_req(CMD_UART_WRITE, 19, 4 + 52, 8, 64);
    assert(n == 65U); /* 8 + 56 = 64, padded request */
    put16(req + 10, 52);
    for (uint8_t i = 0; i < 52; ++i) req[12 + i] = (uint8_t)(0xA0 + i);
    dispatch(n, 64);
    while (!bridge_protocol_poll(&p)) {}
    assert(rsp[2] == BRIDGE_OK && get32(rsp + 8) == 52U);

    n = build_req(CMD_UART_READ, 20, 4, 12 + 52, 64);
    put16(req + 10, 52);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK && p.response_len == 72);
    assert(get16(rsp + 8) == 52U);

    /* Test TX timeout when stalled. */
    io_fake_uart_tx_stalled = true;
    n = build_req(CMD_UART_WRITE, 21, 4 + 4, 8, 64);
    put16(req + 10, 4);
    dispatch(n, 64);
    assert(!bridge_protocol_poll(&p));
    io_fake_now_ms += 600U;
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_TIMEOUT && p.response_len == 8);
    io_fake_uart_tx_stalled = false;

    /* Test ring drop & line error reporting, then clear. */
    uint8_t big[5000];
    memset(big, 0x5AU, sizeof(big));
    io_fake_uart_inject_rx(big, 4200U);
    io_fake_uart_inject_error(3U);

    n = build_req(CMD_UART_STATUS, 22, 4, 28, 64);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p));
    assert(rsp[2] == BRIDGE_OK);
    assert(rsp[9] == 1);
    assert(get32(rsp + 20) == 4095U); /* ring capacity - 1 */
    assert(get32(rsp + 24) == 105U);  /* 4200 - 4095 */
    assert(get32(rsp + 28) == 3U);

    n = build_req(CMD_UART_CLEAR, 23, 4, 0, 64);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_OK);

    n = build_req(CMD_UART_STATUS, 24, 4, 28, 64);
    dispatch(n, 64);
    assert(get32(rsp + 20) == 0U && get32(rsp + 24) == 0U && get32(rsp + 28) == 0U);

    /* io_abort() closes UART and resets GPIO. */
    io_abort();
    assert(!io_fake_uart_is_open);
    n = build_req(CMD_UART_WRITE, 25, 5, 8, 64);
    put16(req + 10, 1);
    dispatch(n, 64);
    assert(rsp[2] == IO_NOT_OPEN);

    /* Close when already closed is idempotent OK. */
    n = build_req(CMD_UART_CLOSE, 26, 4, 0, 64);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_OK);
}

int main(void)
{
    gpio_tests();
    uart_tests();
    puts("PASS io protocol: GPIO config/reset/mask guards + UART1 open/write/read/timeout/clear/abort");
    return 0;
}
