/*
 * Shared HPM6360 / HPM6260 board HAL for dedicated I2C INT pin:
 *   PZ06 (HPM6300EVK J28[8]), HPM_GPIO0 port Z pin 6, IRQ IRQn_GPIO0_Z (priority 2).
 *
 * Neither HPM6360 nor HPM6260 defines GPIO_SOC_HAS_EDGE_BOTH_INTERRUPT, so
 * I2C_INT_EDGE_BOTH is emulated by arming the opposite edge of the current level
 * and toggling the hardware edge polarity on each ISR trigger.
 */
#include "i2c_int_hw.h"
#include "board.h"
#include "hpm_clock_drv.h"
#include "hpm_gpio_drv.h"
#include "hpm_interrupt.h"
#include "hpm_mchtmr_drv.h"

#define I2C_INT_PIN 6U

static uint32_t s_timer_hz;
static volatile uint8_t s_edge_mode;
static volatile bool s_armed;
static volatile bool s_expect_rising;

static void apply_pad_pull(uint8_t pull)
{
    HPM_IOC->PAD[IOC_PAD_PZ06].FUNC_CTL = IOC_PZ06_FUNC_CTL_GPIO_Z_06;
#ifdef BIOC_PZ06_FUNC_CTL_SOC_GPIO_Z_06
    HPM_BIOC->PAD[IOC_PAD_PZ06].FUNC_CTL = BIOC_PZ06_FUNC_CTL_SOC_GPIO_Z_06;
#else
    HPM_BIOC->PAD[IOC_PAD_PZ06].FUNC_CTL = BIOC_PZ06_FUNC_CTL_SOC_PZ_06;
#endif
    uint32_t pad_ctl = IOC_PAD_PAD_CTL_HYS_SET(1);
    if (pull == I2C_INT_PULL_UP) {
        pad_ctl |= IOC_PAD_PAD_CTL_PE_SET(1) | IOC_PAD_PAD_CTL_PS_SET(1) |
                   IOC_PAD_PAD_CTL_PRS_SET(1);
    } else if (pull == I2C_INT_PULL_DOWN) {
        pad_ctl |= IOC_PAD_PAD_CTL_PE_SET(1);
    }
    HPM_IOC->PAD[IOC_PAD_PZ06].PAD_CTL = pad_ctl;
    gpio_set_pin_input(HPM_GPIO0, GPIO_DI_GPIOZ, I2C_INT_PIN);
}

void i2c_int_hw_init(void)
{
    s_timer_hz = clock_get_frequency(clock_mchtmr0);
    clock_add_to_group(clock_gpio, 0);
    s_edge_mode = I2C_INT_EDGE_NONE;
    s_armed = false;
    s_expect_rising = false;
    intc_m_disable_irq(IRQn_GPIO0_Z);
    gpio_disable_pin_interrupt(HPM_GPIO0, GPIO_IE_GPIOZ, I2C_INT_PIN);
    apply_pad_pull(I2C_INT_PULL_NONE);
    gpio_clear_pin_interrupt_flag(HPM_GPIO0, GPIO_IF_GPIOZ, I2C_INT_PIN);
}

void i2c_int_hw_configure(bool enable, uint8_t edge_mode, uint8_t pull)
{
    intc_m_disable_irq(IRQn_GPIO0_Z);
    gpio_disable_pin_interrupt(HPM_GPIO0, GPIO_IE_GPIOZ, I2C_INT_PIN);
    apply_pad_pull(pull);
    gpio_clear_pin_interrupt_flag(HPM_GPIO0, GPIO_IF_GPIOZ, I2C_INT_PIN);

    if (!enable || edge_mode == I2C_INT_EDGE_NONE) {
        s_edge_mode = I2C_INT_EDGE_NONE;
        s_armed = false;
        s_expect_rising = false;
        return;
    }

    gpio_interrupt_trigger_t trig = gpio_interrupt_trigger_edge_falling;
    if (edge_mode == I2C_INT_EDGE_RISING) {
        trig = gpio_interrupt_trigger_edge_rising;
        s_expect_rising = true;
    } else if (edge_mode == I2C_INT_EDGE_FALLING) {
        trig = gpio_interrupt_trigger_edge_falling;
        s_expect_rising = false;
    } else {
        bool high = gpio_read_pin(HPM_GPIO0, GPIO_DI_GPIOZ, I2C_INT_PIN) != 0U;
        if (high) {
            trig = gpio_interrupt_trigger_edge_falling;
            s_expect_rising = false;
        } else {
            trig = gpio_interrupt_trigger_edge_rising;
            s_expect_rising = true;
        }
    }

    s_edge_mode = edge_mode;
    s_armed = true;
    gpio_config_pin_interrupt(HPM_GPIO0, GPIO_IE_GPIOZ, I2C_INT_PIN, trig);
    gpio_clear_pin_interrupt_flag(HPM_GPIO0, GPIO_IF_GPIOZ, I2C_INT_PIN);
    gpio_enable_pin_interrupt(HPM_GPIO0, GPIO_IE_GPIOZ, I2C_INT_PIN);
    intc_m_enable_irq_with_priority(IRQn_GPIO0_Z, 2);
}

bool i2c_int_hw_read_level(void)
{
    return gpio_read_pin(HPM_GPIO0, GPIO_DI_GPIOZ, I2C_INT_PIN) != 0U;
}

uint64_t i2c_int_hw_now_us(void)
{
    if (!s_timer_hz) {
        return 0ULL;
    }
    uint64_t ticks = mchtmr_get_count(HPM_MCHTMR);
    return (ticks / s_timer_hz) * 1000000ULL +
           ((ticks % s_timer_hz) * 1000000ULL) / s_timer_hz;
}

void i2c_int_hw_irq_lock(void)
{
    intc_m_disable_irq(IRQn_GPIO0_Z);
}

void i2c_int_hw_irq_unlock(void)
{
    if (s_armed && s_edge_mode != I2C_INT_EDGE_NONE) {
        intc_m_enable_irq(IRQn_GPIO0_Z);
    }
}

SDK_DECLARE_EXT_ISR_M(IRQn_GPIO0_Z, i2c_int_gpioz_isr)
void i2c_int_gpioz_isr(void)
{
    if (!gpio_check_clear_interrupt_flag(HPM_GPIO0, GPIO_IF_GPIOZ, I2C_INT_PIN)) {
        return;
    }
    uint64_t ts = i2c_int_hw_now_us();
    if (!s_armed || s_edge_mode == I2C_INT_EDGE_NONE) {
        return;
    }
    bool rising = s_expect_rising;
    if (s_edge_mode == I2C_INT_EDGE_BOTH) {
        bool high = gpio_read_pin(HPM_GPIO0, GPIO_DI_GPIOZ, I2C_INT_PIN) != 0U;
        gpio_interrupt_trigger_t next = high ? gpio_interrupt_trigger_edge_falling
                                             : gpio_interrupt_trigger_edge_rising;
        s_expect_rising = !high;
        gpio_disable_pin_interrupt(HPM_GPIO0, GPIO_IE_GPIOZ, I2C_INT_PIN);
        gpio_config_pin_interrupt(HPM_GPIO0, GPIO_IE_GPIOZ, I2C_INT_PIN, next);
        gpio_clear_pin_interrupt_flag(HPM_GPIO0, GPIO_IF_GPIOZ, I2C_INT_PIN);
        gpio_enable_pin_interrupt(HPM_GPIO0, GPIO_IE_GPIOZ, I2C_INT_PIN);
    }
    i2c_int_on_edge_isr(ts, rising);
}
