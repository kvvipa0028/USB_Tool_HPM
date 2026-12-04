/*
 * Copyright (c) 2026 赵建智
 * SPDX-License-Identifier: BSD-3-Clause
 */

#ifndef HPM_CLOCK_H
#define HPM_CLOCK_H

#ifdef __cplusplus
extern "C" {
#endif

void init_board_clock(void);
void init_board_clock_source(void);
void init_uart0_clock(void);
void init_uart1_clock(void);
void init_i2c0_clock(void);
void init_spi3_clock(void);
void init_gptmr0_clock(void);
void init_gptmr2_clock(void);
void init_usb0_clock(void);

#ifdef __cplusplus
}
#endif
#endif /* HPM_CLOCK_H */
