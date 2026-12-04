/* Shared HPM6360 / HPM6260 board HAL: GPTMR2 CH1 PC09 output, CH0 PC06 capture; SPI3 PC18..21.
 * HDMA channels 0/1 belong exclusively to this module. USB uses its own DMA.
 */
#include "multibus.h"
#include "i2c_port.h"
#include "board.h"
#include "hpm_gptmr_drv.h"
#include "hpm_spi_drv.h"
#include "hpm_dma_drv.h"
#include "hpm_dmamux_drv.h"
#include "hpm_mchtmr_drv.h"
#include "hpm_gpio_drv.h"
#include "pwm_capture.h"
#include <string.h>

ATTR_PLACE_AT_NONCACHEABLE_WITH_ALIGNMENT(32) static uint8_t spi_tx[MB_MAX_SPI];
ATTR_PLACE_AT_NONCACHEABLE_WITH_ALIGNMENT(32) static uint8_t spi_rx[MB_MAX_SPI];
static uint32_t timer_hz, spi_clock, dma_rx_status, dma_tx_status;
static volatile bool capture_started, capture_active, capture_ready;
static volatile uint32_t captured_period, captured_high, captured_ms;
static uint32_t capture_next_ms;
static uint8_t capture_tries;
static pwm_capture_pair_t capture_pair;

uint32_t mb_hw_ms(void)
{
    if (!timer_hz) return 0;
    uint64_t ticks = mchtmr_get_count(HPM_MCHTMR);
    return (uint32_t)(ticks / timer_hz * 1000U + ticks % timer_hz * 1000U / timer_hz);
}
void mb_hw_pwm_stop(void)
{
    gptmr_stop_counter(HPM_GPTMR2, 1);
    gpio_write_pin(HPM_GPIO0, GPIO_DO_GPIOC, 9, 0);
    HPM_IOC->PAD[IOC_PAD_PC09].FUNC_CTL = IOC_PC09_FUNC_CTL_GPIO_C_09;
    gpio_set_pin_output(HPM_GPIO0, GPIO_DO_GPIOC, 9);
}
void mb_hw_pwm(uint32_t period, uint32_t high)
{
    if (!high || high == period) {
        gpio_write_pin(HPM_GPIO0, GPIO_DO_GPIOC, 9, high != 0); return;
    }
    gptmr_channel_config_t c;
    gptmr_channel_get_default_config(HPM_GPTMR2, &c);
    c.reload = period; c.cmp[0] = high; c.cmp[1] = period;
    c.cmp_initial_polarity_high = true;
    (void)gptmr_channel_config(HPM_GPTMR2, 1, &c, false);
    gptmr_channel_reset_count(HPM_GPTMR2, 1);
    HPM_IOC->PAD[IOC_PAD_PC09].FUNC_CTL = IOC_PC09_FUNC_CTL_GPTMR2_COMP_1;
    gptmr_start_counter(HPM_GPTMR2, 1);
}
void mb_hw_capture(bool enable)
{
    capture_started = false;
    gptmr_disable_irq(HPM_GPTMR2, GPTMR_CH_CAP_IRQ_MASK(0));
    gptmr_stop_counter(HPM_GPTMR2, 0);
    capture_active = false; capture_ready = false;
    pwm_capture_pair_reset(&capture_pair);
    gptmr_clear_status(HPM_GPTMR2, GPTMR_CH_CAP_STAT_MASK(0) | GPTMR_CH_RLD_STAT_MASK(0));
    if (!enable) return;
    gptmr_channel_config_t c;
    gptmr_channel_get_default_config(HPM_GPTMR2, &c);
    c.mode = gptmr_work_mode_measure_width; c.enable_cmp_output = false;
    (void)gptmr_channel_config(HPM_GPTMR2, 0, &c, false);
    gptmr_channel_reset_count(HPM_GPTMR2, 0);
    gptmr_start_counter(HPM_GPTMR2, 0);
    capture_next_ms = mb_hw_ms();
    capture_started = true;
}
SDK_DECLARE_EXT_ISR_M(IRQn_GPTMR2, multibus_capture_isr)
void multibus_capture_isr(void)
{
    gptmr_clear_status(HPM_GPTMR2, GPTMR_CH_CAP_STAT_MASK(0));
    if (!capture_started || !capture_active) return;
    uint32_t period = 0, high = 0;
    bool ready = false;
    if (gptmr_check_status(HPM_GPTMR2, GPTMR_CH_RLD_STAT_MASK(0))) {
        gptmr_clear_status(HPM_GPTMR2, GPTMR_CH_RLD_STAT_MASK(0));
        pwm_capture_pair_reset(&capture_pair);
        ready = true; /* Explicit invalid sample; never publish a wrapped period. */
    } else for (unsigned attempt = 0; attempt < 2U && !ready; ++attempt) {
        pwm_capture_snapshot_t v = {
            .rising = HPM_GPTMR2->CHANNEL[0].CAPPOS,
            .period = HPM_GPTMR2->CHANNEL[0].CAPPRD,
            .high = HPM_GPTMR2->CHANNEL[0].CAPDTY,
            .input_high = false,
        };
        v.input_high = mb_hw_level() != 0;
        __asm__ __volatile__("fence iorw, iorw" ::: "memory");
        uint32_t h2 = HPM_GPTMR2->CHANNEL[0].CAPDTY;
        uint32_t r2 = HPM_GPTMR2->CHANNEL[0].CAPPOS;
        uint32_t sr = HPM_GPTMR2->SR;
        /* Period updates only on a rise. Width is read on both sides of the
         * GPIO phase sample. A falling edge with an identical width is benign:
         * that exact value represents either adjacent HIGH. A new rise or a
         * changed width is rejected. No requirement to fit inside a 20 ns HIGH. */
        bool stable = v.high == h2 && v.rising == r2 && !(sr & GPTMR_CH_RLD_STAT_MASK(0));
        if (stable) {
            ready = pwm_capture_pair(&capture_pair, &v, &period, &high);
            break; /* A priming snapshot must wait for the next interrupt. */
        }
        /* At a fixed input phase the first snapshot may always straddle the
         * falling edge. One bounded retry can use the following long LOW;
         * generation/level checks remain mandatory on both attempts. */
    }
    if (ready || ++capture_tries >= 8U) {
        /* Only a short, bounded burst is armed once per millisecond. No
         * 500 kHz continuous ISR stream, including on an unstable input. */
        gptmr_disable_irq(HPM_GPTMR2, GPTMR_CH_CAP_IRQ_MASK(0));
        capture_active = false;
        if (ready) {
            captured_period = period; captured_high = high; captured_ms = mb_hw_ms();
            __asm__ __volatile__("fence iorw, iorw" ::: "memory");
            capture_ready = true;
        }
    }
}
bool mb_hw_sample(uint32_t *period, uint32_t *high, uint32_t *sample_ms)
{
    if (!capture_started) return false;
    uint32_t now = mb_hw_ms();
    if (capture_ready) {
        __asm__ __volatile__("fence iorw, iorw" ::: "memory");
        *period = captured_period; *high = captured_high; *sample_ms = captured_ms;
        capture_ready = false;
        capture_next_ms = now + 1U;
        return true;
    }
    if (!capture_active && (int32_t)(now - capture_next_ms) >= 0) {
        pwm_capture_pair_reset(&capture_pair);
        capture_tries = 0;
        capture_next_ms = now + 1U;
        capture_active = true;
        gptmr_clear_status(HPM_GPTMR2, GPTMR_CH_CAP_STAT_MASK(0));
        gptmr_enable_irq(HPM_GPTMR2, GPTMR_CH_CAP_IRQ_MASK(0));
    }
    return false;
}
uint32_t mb_hw_level(void)
{ return gpio_read_pin(HPM_GPIO0, GPIO_DI_GPIOC, 6) ? 1U : 0U; }

void mb_hw_spi_abort(void)
{
    /* Release the target first; stop peripheral requests before disabling DMA. */
    gpio_write_pin(HPM_GPIO0, GPIO_DO_GPIOC, 18, 1);
    spi_disable_rx_dma(HPM_SPI3); spi_disable_tx_dma(HPM_SPI3);
    dma_disable_channel(HPM_HDMA, 0); dma_disable_channel(HPM_HDMA, 1);
    HPM_SPI3->CTRL |= SPI_CTRL_TXFIFORST_MASK | SPI_CTRL_RXFIFORST_MASK | SPI_CTRL_SPIRST_MASK;
}
uint32_t mb_hw_init(void)
{
    timer_hz = clock_get_frequency(clock_mchtmr0);
    (void)board_init_gptmr_clock(HPM_GPTMR2);
    if (clock_set_source_divider(clock_gptmr2, clk_src_pll0_clk0, 4) != status_success) return 0;
    uint32_t clock = clock_get_frequency(clock_gptmr2);
    /* Fast edges and moderate drive for the 20 ns loopback test point.
     * External edge shape still requires independent instrument validation. */
    HPM_IOC->PAD[IOC_PAD_PC09].PAD_CTL = IOC_PAD_PAD_CTL_SR_SET(1) | IOC_PAD_PAD_CTL_DS_SET(3);
    HPM_IOC->PAD[IOC_PAD_PC06].PAD_CTL = IOC_PAD_PAD_CTL_HYS_SET(1);
    HPM_IOC->PAD[IOC_PAD_PC06].FUNC_CTL = IOC_PC06_FUNC_CTL_GPTMR2_CAPT_0;
    intc_m_enable_irq_with_priority(IRQn_GPTMR2, 2);
    (void)board_init_spi_clock(HPM_SPI3);
    /* A fixed 24 MHz source supports 100 kHz without changing any shared PLL. */
    clock_set_source_divider(clock_spi3, clk_src_osc24m, 1);
    spi_clock = clock_get_frequency(clock_spi3);
    gpio_write_pin(HPM_GPIO0, GPIO_DO_GPIOC, 18, 1);
    board_init_spi_pins_with_gpio_as_cs(HPM_SPI3);
    gpio_set_pin_output(HPM_GPIO0, GPIO_DO_GPIOC, 18);
    spi_disable_interrupt(HPM_SPI3, 0xFFFFFFFFU);
    spi_clear_interrupt_status(HPM_SPI3, 0xFFFFFFFFU);
    dmamux_config(HPM_DMAMUX, DMA_SOC_CHN_TO_DMAMUX_CHN(HPM_HDMA, 0), HPM_DMA_SRC_SPI3_RX, true);
    dmamux_config(HPM_DMAMUX, DMA_SOC_CHN_TO_DMAMUX_CHN(HPM_HDMA, 1), HPM_DMA_SRC_SPI3_TX, true);
    return timer_hz && spi_clock && clock == 100000000U ? clock : 0;
}
static hpm_stat_t setup_dma(uint8_t channel, bool receive, uint16_t len)
{
    dma_handshake_config_t c;
    dma_default_handshake_config(HPM_HDMA, &c);
    c.ch_index = channel; c.data_width = DMA_TRANSFER_WIDTH_BYTE; c.size_in_byte = len;
    c.src = receive ? (uint32_t)&HPM_SPI3->DATA : core_local_mem_to_sys_address(BOARD_RUNNING_CORE, (uint32_t)spi_tx);
    c.dst = receive ? core_local_mem_to_sys_address(BOARD_RUNNING_CORE, (uint32_t)spi_rx) : (uint32_t)&HPM_SPI3->DATA;
    c.src_fixed = receive; c.dst_fixed = !receive;
    (void)dma_check_transfer_status(HPM_HDMA, channel);
    return dma_setup_handshake(HPM_HDMA, &c, true);
}
uint8_t mb_hw_spi_start(uint32_t hz, uint8_t mode, bool lsb, const uint8_t *tx,
                        uint16_t len, uint32_t *actual, uint32_t *detail)
{
    mb_hw_spi_abort();
    if (spi_poll_reset_complete(HPM_SPI3, spi_reset_all, 1000) != status_success) return BRIDGE_TIMEOUT;
    /* Do not reuse a buffer while the preceding DMA channel is still enabled. */
    for (unsigned i = 0; i < 1000U && (HPM_HDMA->CHEN & 3U); ++i) { }
    if (HPM_HDMA->CHEN & 3U) return BRIDGE_TIMEOUT;
    uint32_t div = (spi_clock + 2U * hz - 1U) / (2U * hz);
    if (!div || div > 255U) return BRIDGE_BAD_REQUEST;
    *actual = spi_clock / (2U * div);
    HPM_SPI3->TIMING = SPI_TIMING_SCLK_DIV_SET(div - 1U) | SPI_TIMING_CS2SCLK_SET(2) | SPI_TIMING_CSHT_SET(2);
    spi_format_config_t f;
    spi_master_get_default_format_config(&f);
    f.common_config.data_len_in_bits = 8; f.common_config.cpol = mode >> 1;
    f.common_config.cpha = mode & 1U; f.common_config.lsb = lsb;
    spi_format_init(HPM_SPI3, &f);
    memcpy(spi_tx, tx, len); memset(spi_rx, 0, len);
    __asm__ __volatile__("fence iorw, iorw" ::: "memory");
    spi_control_config_t c = {0};
    spi_master_get_default_control_config(&c);
    c.common_config.trans_mode = spi_trans_write_read_together;
    c.common_config.rx_dma_enable = true; c.common_config.tx_dma_enable = true;
    spi_set_tx_fifo_threshold(HPM_SPI3, SPI_SOC_FIFO_DEPTH - 1U);
    spi_set_rx_fifo_threshold(HPM_SPI3, 1);
    spi_clear_interrupt_status(HPM_SPI3, 0xFFFFFFFFU);
    /* INTRST latches these events only when enabled in INTREN. Poll them
     * without enabling SPI3 in the interrupt controller; otherwise a completed
     * DMA transfer never satisfies the end-of-transfer check below.
     */
    spi_enable_interrupt(HPM_SPI3, spi_end_int | spi_rx_fifo_overflow_int | spi_tx_fifo_underflow_int);
    dma_rx_status = 0; dma_tx_status = 0;
    hpm_stat_t st = setup_dma(0, true, len);
    if (st == status_success) st = setup_dma(1, false, len);
    if (st == status_success) {
        gpio_write_pin(HPM_GPIO0, GPIO_DO_GPIOC, 18, 0);
        st = spi_setup_dma_transfer(HPM_SPI3, &c, NULL, NULL, len, len);
    }
    *detail = (uint32_t)st;
    return st == status_success ? BRIDGE_OK : BRIDGE_I2C_ERROR;
}
bool mb_hw_spi_result(uint8_t *rx, uint16_t len, uint8_t *status, uint32_t *detail)
{
    dma_rx_status |= dma_check_transfer_status(HPM_HDMA, 0);
    dma_tx_status |= dma_check_transfer_status(HPM_HDMA, 1);
    uint32_t errors = (dma_rx_status | dma_tx_status) & (DMA_CHANNEL_STATUS_ERROR | DMA_CHANNEL_STATUS_ABORT);
    uint32_t irq = spi_get_interrupt_status(HPM_SPI3);
    errors |= irq & (spi_rx_fifo_overflow_int | spi_tx_fifo_underflow_int);
    if (errors) {
        *status = BRIDGE_I2C_ERROR; *detail = errors; mb_hw_spi_abort(); return true;
    }
    if (!(dma_rx_status & DMA_CHANNEL_STATUS_TC) || !(dma_tx_status & DMA_CHANNEL_STATUS_TC) ||
        !(irq & spi_end_int) || spi_is_active(HPM_SPI3)) return false;
    gpio_write_pin(HPM_GPIO0, GPIO_DO_GPIOC, 18, 1);
    __asm__ __volatile__("fence iorw, iorw" ::: "memory");
    memcpy(rx, spi_rx, len); *status = BRIDGE_OK; *detail = 0;
    mb_hw_spi_abort(); return true;
}
