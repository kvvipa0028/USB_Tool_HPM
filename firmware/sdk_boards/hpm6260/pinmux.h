/*
 * Copyright (c) 2026 赵建智
 * SPDX-License-Identifier: BSD-3-Clause
 */

#ifndef HPM_PINMUX_H
#define HPM_PINMUX_H

#ifdef __cplusplus
extern "C" {
#endif

void init_uart0_pins(void);
void init_uart1_pins(void);
void init_spi3_pins_with_gpio_as_cs(void);
void init_usb0_pins(void);

#ifdef __cplusplus
}
#endif
#endif /* HPM_PINMUX_H */
