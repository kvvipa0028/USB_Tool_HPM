#ifndef IO_HW_H
#define IO_HW_H

#include <stdbool.h>
#include <stdint.h>

/* Board-owned hardware boundary for GPIO (8 safe EVK pins) and UART1. */
uint32_t io_hw_ms(void);

void io_hw_gpio_init(void);
void io_hw_gpio_apply(uint32_t apply_mask, uint32_t dir_mask, uint32_t out_mask,
                      uint32_t pu_mask, uint32_t pd_mask);
uint32_t io_hw_gpio_read(void);

void io_hw_uart_init(void);
bool io_hw_uart_open(uint8_t data_bits, uint8_t parity, uint8_t stop_bits,
                     uint32_t baud, uint32_t *actual_baud, uint32_t *clock_hz,
                     uint32_t *detail);
void io_hw_uart_close(void);
uint16_t io_hw_uart_tx_space(void);
void io_hw_uart_tx_byte(uint8_t b);
bool io_hw_uart_tx_empty(void);
uint16_t io_hw_uart_rx_available(void);
uint16_t io_hw_uart_rx_pop(uint8_t *dst, uint16_t max_len);
void io_hw_uart_rx_clear(void);
uint32_t io_hw_uart_rx_dropped(void);
uint32_t io_hw_uart_rx_errors(void);

#endif
