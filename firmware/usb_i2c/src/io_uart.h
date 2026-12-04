#ifndef IO_UART_H
#define IO_UART_H

#include <stdbool.h>
#include <stdint.h>

#define IO_PENDING 253U
#define IO_NOT_OPEN 10U

#define IO_GPIO_PIN_COUNT 8U
#define IO_GPIO_VALID_MASK 0x000000FFU

#define IO_UART_PORT_COUNT 1U
#define IO_UART_MIN_BAUD 1200U
#define IO_UART_MAX_BAUD 2000000U
#define IO_UART_MAX_CHUNK 1024U
#define IO_UART_RX_BUF_SIZE 4096U

enum {
    CMD_GPIO_CAPS   = 0x50,
    CMD_GPIO_STATE  = 0x51,
    CMD_GPIO_CONFIG = 0x52,
    CMD_GPIO_RESET  = 0x53,
    CMD_UART_CAPS   = 0x58,
    CMD_UART_OPEN   = 0x59,
    CMD_UART_CLOSE  = 0x5A,
    CMD_UART_STATUS = 0x5B,
    CMD_UART_WRITE  = 0x5C,
    CMD_UART_READ   = 0x5D,
    CMD_UART_CLEAR  = 0x5E,
};

void io_init(void);
void io_abort(void);
void io_poll(void);
uint8_t io_start(uint8_t cmd, const uint8_t *data, uint16_t wlen, uint16_t rlen,
                 uint8_t *out, uint16_t *out_len, uint32_t *detail);
bool io_result(uint8_t *out, uint16_t *out_len, uint8_t *status, uint32_t *detail);

#endif
