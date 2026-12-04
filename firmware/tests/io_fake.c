#include "io_fake.h"
#include "io_hw.h"
#include "io_uart.h"
#include <string.h>

uint32_t io_fake_now_ms;
uint32_t io_fake_ext_input_mask;
uint32_t io_fake_dir_mask;
uint32_t io_fake_out_mask;
uint32_t io_fake_pu_mask;
uint32_t io_fake_pd_mask;

bool io_fake_uart_is_open;
bool io_fake_uart_loopback = true;
bool io_fake_uart_open_fail;
uint32_t io_fake_uart_open_fail_detail;
bool io_fake_uart_tx_stalled;
uint16_t io_fake_uart_tx_space_val = 16U;

static uint8_t rx_ring[IO_UART_RX_BUF_SIZE];
static uint16_t rx_head, rx_tail;
static uint32_t rx_dropped, rx_errors;

void io_fake_reset(void)
{
    io_fake_now_ms = 0;
    io_fake_ext_input_mask = 0;
    io_fake_dir_mask = 0;
    io_fake_out_mask = 0;
    io_fake_pu_mask = 0;
    io_fake_pd_mask = 0;
    io_fake_uart_is_open = false;
    io_fake_uart_loopback = true;
    io_fake_uart_open_fail = false;
    io_fake_uart_open_fail_detail = 0;
    io_fake_uart_tx_stalled = false;
    io_fake_uart_tx_space_val = 16U;
    rx_head = 0;
    rx_tail = 0;
    rx_dropped = 0;
    rx_errors = 0;
}

void io_fake_uart_inject_rx(const uint8_t *data, uint16_t len)
{
    for (uint16_t i = 0; i < len; ++i) {
        uint16_t next = (uint16_t)((rx_head + 1U) % IO_UART_RX_BUF_SIZE);
        if (next == rx_tail) {
            ++rx_dropped;
        } else {
            rx_ring[rx_head] = data[i];
            rx_head = next;
        }
    }
}

void io_fake_uart_inject_error(uint32_t count)
{
    rx_errors += count;
}

uint32_t io_hw_ms(void) { return io_fake_now_ms; }

void io_hw_gpio_init(void) {}

void io_hw_gpio_apply(uint32_t apply_mask, uint32_t dir_mask, uint32_t out_mask,
                      uint32_t pu_mask, uint32_t pd_mask)
{
    io_fake_dir_mask = (io_fake_dir_mask & ~apply_mask) | (dir_mask & apply_mask);
    io_fake_out_mask = (io_fake_out_mask & ~apply_mask) | (out_mask & apply_mask);
    io_fake_pu_mask = (io_fake_pu_mask & ~apply_mask) | (pu_mask & apply_mask);
    io_fake_pd_mask = (io_fake_pd_mask & ~apply_mask) | (pd_mask & apply_mask);
}

uint32_t io_hw_gpio_read(void)
{
    uint32_t in_pull = (io_fake_pu_mask & ~io_fake_dir_mask);
    return (io_fake_out_mask & io_fake_dir_mask) |
           ((io_fake_ext_input_mask | in_pull) & ~io_fake_dir_mask & ~io_fake_pd_mask);
}

void io_hw_uart_init(void)
{
    io_fake_uart_is_open = false;
    io_hw_uart_rx_clear();
}

bool io_hw_uart_open(uint8_t data_bits, uint8_t parity, uint8_t stop_bits,
                     uint32_t baud, uint32_t *actual_baud, uint32_t *clock_hz,
                     uint32_t *detail)
{
    (void)data_bits;
    (void)parity;
    (void)stop_bits;
    if (io_fake_uart_open_fail) {
        *detail = io_fake_uart_open_fail_detail;
        return false;
    }
    *detail = 0;
    *clock_hz = 24000000U;
    *actual_baud = baud;
    io_fake_uart_is_open = true;
    io_hw_uart_rx_clear();
    return true;
}

void io_hw_uart_close(void)
{
    io_fake_uart_is_open = false;
    io_hw_uart_rx_clear();
}

uint16_t io_hw_uart_tx_space(void)
{
    return io_fake_uart_tx_stalled ? 0U : io_fake_uart_tx_space_val;
}

void io_hw_uart_tx_byte(uint8_t b)
{
    if (io_fake_uart_loopback) {
        io_fake_uart_inject_rx(&b, 1U);
    }
}

bool io_hw_uart_tx_empty(void)
{
    return !io_fake_uart_tx_stalled;
}

uint16_t io_hw_uart_rx_available(void)
{
    return (rx_head >= rx_tail) ? (uint16_t)(rx_head - rx_tail)
                                : (uint16_t)(IO_UART_RX_BUF_SIZE - rx_tail + rx_head);
}

uint16_t io_hw_uart_rx_pop(uint8_t *dst, uint16_t max_len)
{
    uint16_t n = 0;
    while (n < max_len && rx_head != rx_tail) {
        dst[n++] = rx_ring[rx_tail];
        rx_tail = (uint16_t)((rx_tail + 1U) % IO_UART_RX_BUF_SIZE);
    }
    return n;
}

void io_hw_uart_rx_clear(void)
{
    rx_head = 0;
    rx_tail = 0;
    rx_dropped = 0;
    rx_errors = 0;
}

uint32_t io_hw_uart_rx_dropped(void) { return rx_dropped; }
uint32_t io_hw_uart_rx_errors(void) { return rx_errors; }
