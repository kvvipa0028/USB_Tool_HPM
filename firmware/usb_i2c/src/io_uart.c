#include "io_uart.h"
#include "io_hw.h"
#include "i2c_port.h"
#include <string.h>

static uint32_t gpio_dir_mask;
static uint32_t gpio_out_mask;
static uint32_t gpio_pu_mask;
static uint32_t gpio_pd_mask;

static bool uart_open;
static uint8_t uart_data_bits;
static uint8_t uart_parity;
static uint8_t uart_stop_bits;
static uint32_t uart_baud;
static uint32_t uart_tx_total;

static bool tx_busy;
static uint8_t tx_buf[IO_UART_MAX_CHUNK];
static uint16_t tx_len;
static uint16_t tx_pos;
static uint32_t tx_start_ms;
static uint32_t tx_timeout_ms;

static uint16_t get16(const uint8_t *b)
{
    return (uint16_t)(b[0] | ((uint16_t)b[1] << 8));
}

static uint32_t get32(const uint8_t *b)
{
    return (uint32_t)get16(b) | ((uint32_t)get16(b + 2) << 16);
}

static void put16(uint8_t *b, uint16_t n)
{
    b[0] = (uint8_t)n;
    b[1] = (uint8_t)(n >> 8);
}

static void put32(uint8_t *b, uint32_t n)
{
    put16(b, (uint16_t)n);
    put16(b + 2, (uint16_t)(n >> 16));
}

static bool zeros(const uint8_t *b, unsigned n)
{
    for (unsigned i = 0; i < n; ++i) {
        if (b[i]) return false;
    }
    return true;
}

static void gpio_state_encode(uint8_t *out)
{
    memset(out, 0, 24);
    out[0] = 1;
    out[1] = IO_GPIO_PIN_COUNT;
    put32(out + 4, gpio_dir_mask);
    put32(out + 8, gpio_out_mask);
    put32(out + 12, io_hw_gpio_read() & IO_GPIO_VALID_MASK);
    put32(out + 16, gpio_pu_mask);
    put32(out + 20, gpio_pd_mask);
}

static void gpio_reset_state(void)
{
    gpio_dir_mask = 0;
    gpio_out_mask = 0;
    gpio_pu_mask = 0;
    gpio_pd_mask = 0;
    io_hw_gpio_apply(IO_GPIO_VALID_MASK, 0, 0, 0, 0);
}

static void uart_reset_state(void)
{
    tx_busy = false;
    tx_len = 0;
    tx_pos = 0;
    uart_open = false;
    uart_data_bits = 8;
    uart_parity = 0;
    uart_stop_bits = 1;
    uart_baud = 115200U;
    uart_tx_total = 0;
    io_hw_uart_close();
}

void io_init(void)
{
    io_hw_gpio_init();
    io_hw_uart_init();
    gpio_reset_state();
    uart_reset_state();
}

void io_abort(void)
{
    uart_reset_state();
    gpio_reset_state();
}

void io_poll(void)
{
    if (!tx_busy || !uart_open) return;
    if (tx_pos < tx_len) {
        uint16_t space = io_hw_uart_tx_space();
        while (space && tx_pos < tx_len) {
            io_hw_uart_tx_byte(tx_buf[tx_pos++]);
            --space;
        }
    }
}

uint8_t io_start(uint8_t cmd, const uint8_t *b, uint16_t wlen, uint16_t rlen,
                 uint8_t *out, uint16_t *n, uint32_t *detail)
{
    *n = 0;
    *detail = 0;
    if (cmd == CMD_GPIO_CAPS) {
        if (wlen || rlen != 16) return BRIDGE_BAD_REQUEST;
        memset(out, 0, 16);
        out[0] = 1;
        out[1] = IO_GPIO_PIN_COUNT;
        out[2] = 0x03; /* pull-up + pull-down supported */
        put32(out + 4, IO_GPIO_VALID_MASK);
        *n = 16;
        return BRIDGE_OK;
    }
    if (cmd == CMD_GPIO_STATE) {
        if (wlen || rlen != 24) return BRIDGE_BAD_REQUEST;
        gpio_state_encode(out);
        *n = 24;
        return BRIDGE_OK;
    }
    if (cmd == CMD_GPIO_CONFIG) {
        if (wlen != 20 || rlen != 24) return BRIDGE_BAD_REQUEST;
        uint32_t apply = get32(b);
        uint32_t dir = get32(b + 4);
        uint32_t level = get32(b + 8);
        uint32_t pu = get32(b + 12);
        uint32_t pd = get32(b + 16);
        if (!apply || ((apply | dir | level | pu | pd) & ~IO_GPIO_VALID_MASK) != 0) {
            return BRIDGE_BAD_REQUEST;
        }
        if ((pu & pd & apply) != 0) {
            return BRIDGE_BAD_REQUEST;
        }
        gpio_dir_mask = (gpio_dir_mask & ~apply) | (dir & apply);
        gpio_out_mask = (gpio_out_mask & ~apply) | (level & apply);
        gpio_pu_mask = (gpio_pu_mask & ~apply) | (pu & apply);
        gpio_pd_mask = (gpio_pd_mask & ~apply) | (pd & apply);
        io_hw_gpio_apply(apply, dir, level, pu, pd);
        gpio_state_encode(out);
        *n = 24;
        return BRIDGE_OK;
    }
    if (cmd == CMD_GPIO_RESET) {
        if (wlen || rlen != 24) return BRIDGE_BAD_REQUEST;
        gpio_reset_state();
        gpio_state_encode(out);
        *n = 24;
        return BRIDGE_OK;
    }

    if (cmd == CMD_UART_CAPS) {
        if (wlen || rlen != 24) return BRIDGE_BAD_REQUEST;
        memset(out, 0, 24);
        out[0] = 1;
        out[1] = IO_UART_PORT_COUNT;
        out[2] = 0x0F; /* 7-bit, 8-bit, parity, 2-stop; RTS/CTS bit4 = 0 */
        put32(out + 4, IO_UART_MIN_BAUD);
        put32(out + 8, IO_UART_MAX_BAUD);
        put16(out + 12, IO_UART_MAX_CHUNK);
        put16(out + 14, IO_UART_MAX_CHUNK);
        put32(out + 16, IO_UART_RX_BUF_SIZE);
        *n = 24;
        return BRIDGE_OK;
    }
    if (cmd == CMD_UART_OPEN) {
        if (wlen != 12 || rlen != 16) return BRIDGE_BAD_REQUEST;
        if (tx_busy) return BRIDGE_BUSY;
        uint8_t ch = b[0], db = b[1], par = b[2], sb = b[3];
        uint32_t baud = get32(b + 4), flags = get32(b + 8);
        if (ch >= IO_UART_PORT_COUNT || (db != 7 && db != 8) || par > 2 ||
            (sb != 1 && sb != 2) || baud < IO_UART_MIN_BAUD || baud > IO_UART_MAX_BAUD) {
            return BRIDGE_BAD_REQUEST;
        }
        if ((flags & ~1U) != 0) return BRIDGE_BAD_REQUEST;
        if ((flags & 1U) != 0) return BRIDGE_UNSUPPORTED;
        uint32_t actual = 0, clk = 0;
        if (!io_hw_uart_open(db, par, sb, baud, &actual, &clk, detail)) {
            return *detail ? BRIDGE_I2C_ERROR : BRIDGE_BAD_REQUEST;
        }
        uart_open = true;
        uart_data_bits = db;
        uart_parity = par;
        uart_stop_bits = sb;
        uart_baud = baud;
        uart_tx_total = 0;
        memset(out, 0, 16);
        out[0] = ch;
        out[1] = 1;
        put32(out + 4, actual);
        put32(out + 8, clk);
        *n = 16;
        return BRIDGE_OK;
    }
    if (cmd == CMD_UART_CLOSE) {
        if (wlen != 4 || rlen != 0 || b[0] >= IO_UART_PORT_COUNT || !zeros(b + 1, 3)) {
            return BRIDGE_BAD_REQUEST;
        }
        if (tx_busy) return BRIDGE_BUSY;
        uart_reset_state();
        return BRIDGE_OK;
    }
    if (cmd == CMD_UART_STATUS) {
        if (wlen != 4 || rlen != 28 || b[0] >= IO_UART_PORT_COUNT || !zeros(b + 1, 3)) {
            return BRIDGE_BAD_REQUEST;
        }
        memset(out, 0, 28);
        out[0] = b[0];
        out[1] = uart_open ? 1 : 0;
        out[2] = uart_data_bits;
        out[3] = uart_parity;
        out[4] = uart_stop_bits;
        put32(out + 8, uart_open ? uart_baud : 0);
        put32(out + 12, uart_open ? io_hw_uart_rx_available() : 0);
        put32(out + 16, uart_open ? io_hw_uart_rx_dropped() : 0);
        put32(out + 20, uart_open ? io_hw_uart_rx_errors() : 0);
        put32(out + 24, uart_tx_total);
        *n = 28;
        return BRIDGE_OK;
    }
    if (cmd == CMD_UART_WRITE) {
        if (wlen < 5 || b[0] >= IO_UART_PORT_COUNT || b[1] != 0 || rlen != 8) {
            return BRIDGE_BAD_REQUEST;
        }
        uint16_t len = get16(b + 2);
        if (!len || len > IO_UART_MAX_CHUNK || wlen != 4U + len) {
            return BRIDGE_BAD_REQUEST;
        }
        if (!uart_open) return IO_NOT_OPEN;
        if (tx_busy) return BRIDGE_BUSY;
        memcpy(tx_buf, b + 4, len);
        tx_len = len;
        tx_pos = 0;
        tx_start_ms = io_hw_ms();
        uint32_t wire_ms = ((uint32_t)len * 15000U) / uart_baud + 500U;
        tx_timeout_ms = wire_ms < 500U ? 500U : wire_ms;
        tx_busy = true;
        io_poll();
        return IO_PENDING;
    }
    if (cmd == CMD_UART_READ) {
        if (wlen != 4 || b[0] >= IO_UART_PORT_COUNT || b[1] != 0) {
            return BRIDGE_BAD_REQUEST;
        }
        uint16_t max_len = get16(b + 2);
        if (!max_len || max_len > IO_UART_MAX_CHUNK || rlen != 12U + max_len) {
            return BRIDGE_BAD_REQUEST;
        }
        if (!uart_open) return IO_NOT_OPEN;
        uint16_t count = io_hw_uart_rx_pop(out + 12, max_len);
        uint16_t rem = io_hw_uart_rx_available();
        put16(out, count);
        put16(out + 2, rem);
        put32(out + 4, io_hw_uart_rx_dropped());
        put32(out + 8, io_hw_uart_rx_errors());
        *n = (uint16_t)(12U + count);
        return BRIDGE_OK;
    }
    if (cmd == CMD_UART_CLEAR) {
        if (wlen != 4 || rlen != 0 || b[0] >= IO_UART_PORT_COUNT || !zeros(b + 1, 3)) {
            return BRIDGE_BAD_REQUEST;
        }
        if (!uart_open) return IO_NOT_OPEN;
        if (tx_busy) return BRIDGE_BUSY;
        io_hw_uart_rx_clear();
        return BRIDGE_OK;
    }
    return BRIDGE_BAD_REQUEST;
}

bool io_result(uint8_t *out, uint16_t *n, uint8_t *status, uint32_t *detail)
{
    *n = 0;
    *detail = 0;
    if (!tx_busy) {
        *status = BRIDGE_BAD_REQUEST;
        return true;
    }
    io_poll();
    if (tx_pos >= tx_len && io_hw_uart_tx_empty()) {
        uart_tx_total += tx_len;
        put32(out, tx_len);
        put32(out + 4, io_hw_uart_rx_available());
        *n = 8;
        *status = BRIDGE_OK;
        tx_busy = false;
        return true;
    }
    if ((uint32_t)(io_hw_ms() - tx_start_ms) >= tx_timeout_ms) {
        uart_tx_total += tx_pos;
        tx_busy = false;
        *status = BRIDGE_TIMEOUT;
        return true;
    }
    return false;
}
