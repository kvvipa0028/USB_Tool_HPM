#ifndef IO_FAKE_H
#define IO_FAKE_H

#include <stdbool.h>
#include <stdint.h>

extern uint32_t io_fake_now_ms;
extern uint32_t io_fake_ext_input_mask;
extern uint32_t io_fake_dir_mask;
extern uint32_t io_fake_out_mask;
extern uint32_t io_fake_pu_mask;
extern uint32_t io_fake_pd_mask;

extern bool io_fake_uart_is_open;
extern bool io_fake_uart_loopback;
extern bool io_fake_uart_open_fail;
extern uint32_t io_fake_uart_open_fail_detail;
extern bool io_fake_uart_tx_stalled;
extern uint16_t io_fake_uart_tx_space_val;

void io_fake_reset(void);
void io_fake_uart_inject_rx(const uint8_t *data, uint16_t len);
void io_fake_uart_inject_error(uint32_t count);

#endif
