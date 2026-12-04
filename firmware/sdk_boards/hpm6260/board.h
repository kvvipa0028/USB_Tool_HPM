/*
 * Copyright (c) 2026 赵建智
 * SPDX-License-Identifier: BSD-3-Clause
 */

#ifndef _HPM_BOARD_H
#define _HPM_BOARD_H

#include <stdio.h>
#include "hpm_common.h"
#include "hpm_clock_drv.h"
#include "hpm_soc.h"
#include "hpm_soc_feature.h"
#include "pinmux.h"
#if !defined(CONFIG_NDEBUG_CONSOLE) || !CONFIG_NDEBUG_CONSOLE
#include "hpm_debug_console.h"
#endif

#define BOARD_NAME          "hpm6260"
#define BOARD_UF2_SIGNATURE (0x0A4D5048UL)
#define BOARD_DFU_SIGNATURE (0x48504D21UL)

#ifndef BOARD_RUNNING_CORE
#define BOARD_RUNNING_CORE HPM_CORE0
#endif

#ifndef BOARD_SHOW_CLOCK
#define BOARD_SHOW_CLOCK 0
#endif
#ifndef BOARD_SHOW_BANNER
#define BOARD_SHOW_BANNER 0
#endif

/* UART1 (PC24 TXD / PC25 RXD) for bridge USB-UART */
#ifndef BOARD_APP_UART_BASE
#define BOARD_APP_UART_BASE       HPM_UART1
#define BOARD_APP_UART_IRQ        IRQn_UART1
#define BOARD_APP_UART_BAUDRATE   (115200UL)
#define BOARD_APP_UART_CLK_NAME   clock_uart1
#define BOARD_APP_UART_RX_DMA_REQ HPM_DMA_SRC_UART1_RX
#define BOARD_APP_UART_TX_DMA_REQ HPM_DMA_SRC_UART1_TX
#endif

/* Console UART0 (PY06 TXD / PY07 RXD), only active when CONFIG_NDEBUG_CONSOLE=0 */
#if !defined(CONFIG_NDEBUG_CONSOLE) || !CONFIG_NDEBUG_CONSOLE
#ifndef BOARD_CONSOLE_TYPE
#define BOARD_CONSOLE_TYPE CONSOLE_TYPE_UART
#endif
#if BOARD_CONSOLE_TYPE == CONSOLE_TYPE_UART
#ifndef BOARD_CONSOLE_UART_BASE
#define BOARD_CONSOLE_UART_BASE       HPM_UART0
#define BOARD_CONSOLE_UART_CLK_NAME   clock_uart0
#define BOARD_CONSOLE_UART_IRQ        IRQn_UART0
#define BOARD_CONSOLE_UART_TX_DMA_REQ HPM_DMA_SRC_UART0_TX
#define BOARD_CONSOLE_UART_RX_DMA_REQ HPM_DMA_SRC_UART0_RX
#endif
#define BOARD_CONSOLE_UART_BAUDRATE (115200UL)
#endif
#endif

/* External 16 MiB QSPI NOR Flash on XPI0 */
#define BOARD_FLASH_BASE_ADDRESS       (0x80000000UL)
#define BOARD_FLASH_SIZE               (16 * SIZE_1MB)
#define BOARD_APP_XPI_NOR_XPI_BASE     (HPM_XPI0)
#define BOARD_APP_XPI_NOR_CFG_OPT_HDR  (0xfcf90001U)
#define BOARD_APP_XPI_NOR_CFG_OPT_OPT0 (0x00000005U)
#define BOARD_APP_XPI_NOR_CFG_OPT_OPT1 (0x00001000U)

#define BOARD_BGPR HPM_BGPR

/* I2C CH0 (PC13 SCL / PC14 SDA) */
#define BOARD_APP_I2C_BASE       HPM_I2C0
#define BOARD_APP_I2C_IRQ        IRQn_I2C0
#define BOARD_APP_I2C_CLK_NAME   clock_i2c0
#define BOARD_I2C_GPIO_CTRL      HPM_GPIO0
#define BOARD_I2C_SCL_GPIO_INDEX GPIO_DO_GPIOC
#define BOARD_I2C_SCL_GPIO_PIN   13
#define BOARD_I2C_SDA_GPIO_INDEX GPIO_DO_GPIOC
#define BOARD_I2C_SDA_GPIO_PIN   14

/* SPI3 (PC18 CS0 GPIO, PC19 MISO, PC20 SCLK, PC21 MOSI) */
#define BOARD_APP_SPI_BASE              HPM_SPI3
#define BOARD_APP_SPI_CLK_NAME          clock_spi3
#define BOARD_APP_SPI_IRQ               IRQn_SPI3
#define BOARD_APP_SPI_SCLK_FREQ         (20000000UL)
#define BOARD_APP_SPI_ADDR_LEN_IN_BYTES (1U)
#define BOARD_APP_SPI_DATA_LEN_IN_BITS  (8U)
#define BOARD_APP_SPI_RX_DMA            HPM_DMA_SRC_SPI3_RX
#define BOARD_APP_SPI_TX_DMA            HPM_DMA_SRC_SPI3_TX
#define BOARD_SPI_CS_GPIO_CTRL          HPM_GPIO0
#define BOARD_SPI_CS_PIN                IOC_PAD_PC18
#define BOARD_SPI_CS_ACTIVE_LEVEL       (0U)

/* Callback / delay timer (kept off GPTMR2 used by multibus PWM/capture) */
#define BOARD_DELAY_TIMER             (HPM_GPTMR0)
#define BOARD_DELAY_TIMER_CH          0
#define BOARD_DELAY_TIMER_CLK_NAME    (clock_gptmr0)
#define BOARD_CALLBACK_TIMER          (HPM_GPTMR0)
#define BOARD_CALLBACK_TIMER_CH       1
#define BOARD_CALLBACK_TIMER_IRQ      IRQn_GPTMR0
#define BOARD_CALLBACK_TIMER_CLK_NAME (clock_gptmr0)

#if defined(__cplusplus)
extern "C" {
#endif

typedef void (*board_timer_cb)(void);

void board_init(void);
void board_init_console(void);
void board_init_clock(void);
void board_init_pmp(void);

void board_delay_us(uint32_t us);
void board_delay_ms(uint32_t ms);

void board_init_usb(USB_Type *ptr);
uint32_t board_init_i2c_clock(I2C_Type *ptr);
uint32_t board_init_spi_clock(SPI_Type *ptr);
void board_init_spi_pins_with_gpio_as_cs(SPI_Type *ptr);
uint32_t board_init_gptmr_clock(GPTMR_Type *ptr);
uint32_t board_init_uart_clock(UART_Type *ptr);

void init_uart_pins(UART_Type *ptr);
void init_spi_pins_with_gpio_as_cs(SPI_Type *ptr);
void init_usb_pins(USB_Type *ptr);

#if defined(__cplusplus)
}
#endif
#endif /* _HPM_BOARD_H */
