/*
 * Shared HPM6360 / HPM6260 board-level GPIO (8 pins) and UART1 (PC24/PC25).
 *
 * GPIO pins (all on HPM_GPIO0):
 *   D0 = PA07 (J28[11], onboard LED)
 *   D1 = PA24 (J28[16])
 *   D2 = PC08 (J28[35])
 *   D3 = PC10 (J28[38])
 *   D4 = PC11 (J28[27])
 *   D5 = PC12 (J28[28])
 *   D6 = PC26 (J28[18])
 *   D7 = PC27 (J28[22])
 *
 * UART1:
 *   TXD = PC24, RXD = PC25, IRQ = IRQn_UART1 (priority 2)
 */
#include "io_hw.h"
#include "io_uart.h"
#include "board.h"
#include "hpm_clock_drv.h"
#include "hpm_gpio_drv.h"
#include "hpm_interrupt.h"
#include "hpm_mchtmr_drv.h"
#include "hpm_uart_drv.h"

typedef struct {
    uint16_t pad;
    uint8_t di_port;
    uint8_t do_port;
    uint8_t pin;
} io_gpio_map_t;

static const io_gpio_map_t gpio_map[IO_GPIO_PIN_COUNT] = {
    { IOC_PAD_PA07, GPIO_DI_GPIOA, GPIO_DO_GPIOA, 7  },
    { IOC_PAD_PA24, GPIO_DI_GPIOA, GPIO_DO_GPIOA, 24 },
    { IOC_PAD_PC08, GPIO_DI_GPIOC, GPIO_DO_GPIOC, 8  },
    { IOC_PAD_PC10, GPIO_DI_GPIOC, GPIO_DO_GPIOC, 10 },
    { IOC_PAD_PC11, GPIO_DI_GPIOC, GPIO_DO_GPIOC, 11 },
    { IOC_PAD_PC12, GPIO_DI_GPIOC, GPIO_DO_GPIOC, 12 },
    { IOC_PAD_PC26, GPIO_DI_GPIOC, GPIO_DO_GPIOC, 26 },
    { IOC_PAD_PC27, GPIO_DI_GPIOC, GPIO_DO_GPIOC, 27 },
};

static uint32_t io_timer_hz;

static uint8_t rx_ring[IO_UART_RX_BUF_SIZE];
static volatile uint16_t rx_head;
static volatile uint16_t rx_tail;
static volatile uint32_t rx_dropped;
static volatile uint32_t rx_errors;

uint32_t io_hw_ms(void)
{
    if (!io_timer_hz) return 0;
    uint64_t ticks = mchtmr_get_count(HPM_MCHTMR);
    return (uint32_t)(ticks / io_timer_hz * 1000ULL + ticks % io_timer_hz * 1000ULL / io_timer_hz);
}

void io_hw_gpio_init(void)
{
    io_timer_hz = clock_get_frequency(clock_mchtmr0);
    clock_add_to_group(clock_gpio, 0);
    io_hw_gpio_apply(IO_GPIO_VALID_MASK, 0, 0, 0, 0);
}

void io_hw_gpio_apply(uint32_t apply_mask, uint32_t dir_mask, uint32_t out_mask,
                      uint32_t pu_mask, uint32_t pd_mask)
{
    for (uint8_t i = 0; i < IO_GPIO_PIN_COUNT; ++i) {
        uint32_t bit = 1U << i;
        if (!(apply_mask & bit)) continue;
        const io_gpio_map_t *m = &gpio_map[i];
        /* Keep loopback enabled so gpio_read_pin reflects the pad level even in output mode. */
        HPM_IOC->PAD[m->pad].FUNC_CTL =
            IOC_PAD_FUNC_CTL_ALT_SELECT_SET(0) | IOC_PAD_FUNC_CTL_LOOP_BACK_MASK;
        uint32_t pad_ctl = IOC_PAD_PAD_CTL_HYS_SET(1);
        if (pu_mask & bit) {
            pad_ctl |= IOC_PAD_PAD_CTL_PE_SET(1) | IOC_PAD_PAD_CTL_PS_SET(1) |
                       IOC_PAD_PAD_CTL_PRS_SET(1);
        } else if (pd_mask & bit) {
            pad_ctl |= IOC_PAD_PAD_CTL_PE_SET(1);
        }
        HPM_IOC->PAD[m->pad].PAD_CTL = pad_ctl;
        if (dir_mask & bit) {
            gpio_write_pin(HPM_GPIO0, m->do_port, m->pin, (out_mask & bit) ? 1U : 0U);
            gpio_set_pin_output(HPM_GPIO0, m->do_port, m->pin);
        } else {
            gpio_set_pin_input(HPM_GPIO0, m->di_port, m->pin);
        }
    }
}

uint32_t io_hw_gpio_read(void)
{
    uint32_t v = 0;
    for (uint8_t i = 0; i < IO_GPIO_PIN_COUNT; ++i) {
        const io_gpio_map_t *m = &gpio_map[i];
        if (gpio_read_pin(HPM_GPIO0, m->di_port, m->pin)) {
            v |= (1U << i);
        }
    }
    return v;
}

static void ring_push(uint8_t b)
{
    uint16_t next = (uint16_t)((rx_head + 1U) % IO_UART_RX_BUF_SIZE);
    if (next == rx_tail) {
        ++rx_dropped;
        return;
    }
    rx_ring[rx_head] = b;
    __asm__ __volatile__("fence iorw, iorw" ::: "memory");
    rx_head = next;
}

static uint32_t uart_read_lsr_and_drain(void)
{
    uint32_t lsr = HPM_UART1->LSR;
    if (lsr & (UART_LSR_OE_MASK | UART_LSR_PE_MASK | UART_LSR_FE_MASK | UART_LSR_LBREAK_MASK)) {
        ++rx_errors;
    }
    while (lsr & UART_LSR_DR_MASK) {
        uint8_t b = uart_read_byte(HPM_UART1);
        ring_push(b);
        lsr = HPM_UART1->LSR;
        if (lsr & (UART_LSR_OE_MASK | UART_LSR_PE_MASK | UART_LSR_FE_MASK | UART_LSR_LBREAK_MASK)) {
            ++rx_errors;
        }
    }
    return lsr;
}

SDK_DECLARE_EXT_ISR_M(IRQn_UART1, io_uart1_isr)
void io_uart1_isr(void)
{
    (void)uart_get_irq_id(HPM_UART1);
    (void)uart_read_lsr_and_drain();
}

void io_hw_uart_init(void)
{
    if (!io_timer_hz) io_timer_hz = clock_get_frequency(clock_mchtmr0);
    clock_add_to_group(clock_gpio, 0);
    (void)board_init_uart_clock(HPM_UART1);
    io_hw_uart_close();
}

bool io_hw_uart_open(uint8_t data_bits, uint8_t parity, uint8_t stop_bits,
                     uint32_t baud, uint32_t *actual_baud, uint32_t *clock_hz,
                     uint32_t *detail)
{
    *detail = 0;
    io_hw_uart_close();

    /* Configure pins before enabling UART clock to prevent a spurious RX edge. */
    init_uart1_pins();
    HPM_IOC->PAD[IOC_PAD_PC25].PAD_CTL =
        IOC_PAD_PAD_CTL_HYS_SET(1) | IOC_PAD_PAD_CTL_PE_SET(1) | IOC_PAD_PAD_CTL_PS_SET(1);

    uint32_t clk = board_init_uart_clock(HPM_UART1);
    if (!clk) {
        *detail = 1;
        return false;
    }

    uart_config_t cfg;
    uart_default_config(HPM_UART1, &cfg);
    cfg.src_freq_in_hz = clk;
    cfg.baudrate = baud;
    cfg.word_length = (data_bits == 7) ? word_length_7_bits : word_length_8_bits;
    cfg.parity = (parity == 1) ? parity_odd : (parity == 2) ? parity_even : parity_none;
    cfg.num_of_stop_bits = (stop_bits == 2) ? stop_bits_2 : stop_bits_1;
    cfg.fifo_enable = true;
    cfg.rx_fifo_level = uart_rx_fifo_trg_not_empty;

    hpm_stat_t st = uart_init(HPM_UART1, &cfg);
    if (st != status_success) {
        *detail = (uint32_t)st;
        io_hw_uart_close();
        return false;
    }

    /* Read back actual programmed divider before enabling interrupts. */
    uint32_t osc = UART_OSCR_OSC_GET(HPM_UART1->OSCR);
    if (osc == 0) osc = 32U;
    HPM_UART1->LCR |= UART_LCR_DLAB_MASK;
    uint32_t div = ((uint32_t)UART_DLM_DLM_GET(HPM_UART1->DLM) << 8) |
                   (uint32_t)UART_DLL_DLL_GET(HPM_UART1->DLL);
    HPM_UART1->LCR &= ~UART_LCR_DLAB_MASK;
    *clock_hz = clk;
    *actual_baud = (div && osc) ? (clk / (div * osc)) : baud;

    uart_reset_all_fifo(HPM_UART1);
    (void)HPM_UART1->LSR;
    io_hw_uart_rx_clear();

    uart_enable_irq(HPM_UART1, uart_intr_rx_data_avail_or_timeout | uart_intr_rx_line_stat);
    intc_m_enable_irq_with_priority(IRQn_UART1, 2);
    return true;
}

void io_hw_uart_close(void)
{
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    intc_m_disable_irq(IRQn_UART1);
    uart_disable_irq(HPM_UART1, 0xFFFFFFFFU);
    uart_reset_all_fifo(HPM_UART1);
    rx_head = 0;
    rx_tail = 0;
    rx_dropped = 0;
    rx_errors = 0;
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);

    /* Park PC24/PC25 as pulled-up inputs when UART1 is closed. */
    HPM_IOC->PAD[IOC_PAD_PC24].FUNC_CTL = IOC_PC24_FUNC_CTL_GPIO_C_24;
    HPM_IOC->PAD[IOC_PAD_PC24].PAD_CTL =
        IOC_PAD_PAD_CTL_HYS_SET(1) | IOC_PAD_PAD_CTL_PE_SET(1) | IOC_PAD_PAD_CTL_PS_SET(1);
    gpio_set_pin_input(HPM_GPIO0, GPIO_DI_GPIOC, 24);

    HPM_IOC->PAD[IOC_PAD_PC25].FUNC_CTL = IOC_PC25_FUNC_CTL_GPIO_C_25;
    HPM_IOC->PAD[IOC_PAD_PC25].PAD_CTL =
        IOC_PAD_PAD_CTL_HYS_SET(1) | IOC_PAD_PAD_CTL_PE_SET(1) | IOC_PAD_PAD_CTL_PS_SET(1);
    gpio_set_pin_input(HPM_GPIO0, GPIO_DI_GPIOC, 25);
}

uint16_t io_hw_uart_tx_space(void)
{
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    uint32_t lsr = uart_read_lsr_and_drain();
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    return (lsr & UART_LSR_THRE_MASK) ? UART_SOC_FIFO_SIZE : 0U;
}

void io_hw_uart_tx_byte(uint8_t b)
{
    uart_write_byte(HPM_UART1, b);
}

bool io_hw_uart_tx_empty(void)
{
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    uint32_t lsr = uart_read_lsr_and_drain();
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
    return (lsr & UART_LSR_TEMT_MASK) != 0;
}

uint16_t io_hw_uart_rx_available(void)
{
    uint16_t head = rx_head;
    uint16_t tail = rx_tail;
    return (head >= tail) ? (uint16_t)(head - tail)
                          : (uint16_t)(IO_UART_RX_BUF_SIZE - tail + head);
}

uint16_t io_hw_uart_rx_pop(uint8_t *dst, uint16_t max_len)
{
    uint16_t n = 0;
    while (n < max_len) {
        uint16_t head = rx_head;
        uint16_t tail = rx_tail;
        if (head == tail) break;
        __asm__ __volatile__("fence iorw, iorw" ::: "memory");
        dst[n++] = rx_ring[tail];
        rx_tail = (uint16_t)((tail + 1U) % IO_UART_RX_BUF_SIZE);
    }
    return n;
}

void io_hw_uart_rx_clear(void)
{
    uint32_t level = disable_global_irq(CSR_MSTATUS_MIE_MASK);
    uart_reset_rx_fifo(HPM_UART1);
    rx_head = 0;
    rx_tail = 0;
    rx_dropped = 0;
    rx_errors = 0;
    restore_global_irq(level & CSR_MSTATUS_MIE_MASK);
}

uint32_t io_hw_uart_rx_dropped(void)
{
    return rx_dropped;
}

uint32_t io_hw_uart_rx_errors(void)
{
    return rx_errors;
}
