#include "board.h"
#include "boot_hw.h"
#include "boot_image.h"
#include "boot_proto.h"
#include "usb_config.h"
#include "usb_i2c.h"
#include "usbd_core.h"

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#define BL_USB_BUF_SIZE 4608U

static USB_NOCACHE_RAM_SECTION USB_MEM_ALIGNX uint8_t bl_rx_buf[BL_USB_BUF_SIZE];
static USB_NOCACHE_RAM_SECTION USB_MEM_ALIGNX uint8_t bl_tx_buf[BL_USB_BUF_SIZE];
static volatile bool bl_configured = false;
static volatile bool bl_suspended = false;
static volatile uint32_t bl_epoch = 0U;
static volatile bool bl_rx_ready = false;
static volatile bool bl_rx_armed = false;
static volatile uint32_t bl_rx_len = 0U;
static volatile bool bl_tx_busy = false;
static volatile bool bl_tx_done = false;
static volatile uint32_t bl_tx_epoch = 0U;
static uint32_t bl_task_epoch = 0U;

static void put16(uint8_t *b, uint16_t n) {
    b[0] = (uint8_t)n;
    b[1] = (uint8_t)(n >> 8U);
}

static uint16_t get16(const uint8_t *b) {
    return (uint16_t)((uint32_t)b[0] | ((uint32_t)b[1] << 8U));
}

static void put32(uint8_t *b, uint32_t n) {
    put16(b, (uint16_t)n);
    put16(b + 2, (uint16_t)(n >> 16U));
}

static bool bl_session_ready(void) {
    return bl_configured && !bl_suspended && bl_task_epoch == bl_epoch;
}

static void bl_out_cb(uint8_t busid, uint8_t ep, uint32_t nbytes) {
    (void)busid;
    (void)ep;
    if (bl_configured && bl_rx_armed) {
        bl_rx_len = nbytes;
        bl_rx_armed = false;
        bl_rx_ready = !bl_suspended;
    }
}

static void bl_in_cb(uint8_t busid, uint8_t ep, uint32_t nbytes) {
    (void)busid;
    (void)ep;
    (void)nbytes;
    if (bl_configured && bl_tx_busy && bl_tx_epoch == bl_epoch) {
        bl_tx_done = true;
    }
}

static void bl_event_handler(uint8_t busid, uint8_t event) {
    (void)busid;
    switch (event) {
        case USBD_EVENT_RESET:
        case USBD_EVENT_DISCONNECTED:
            bl_configured = false;
            bl_suspended = false;
            bl_rx_ready = false;
            bl_rx_armed = false;
            bl_epoch++;
            break;
        case USBD_EVENT_CONFIGURED:
            bl_configured = true;
            bl_suspended = false;
            bl_rx_ready = false;
            bl_rx_armed = false;
            bl_epoch++;
            break;
        case USBD_EVENT_SUSPEND:
            if (bl_configured) {
                bl_suspended = true;
                bl_rx_ready = false;
            }
            break;
        case USBD_EVENT_RESUME:
            bl_suspended = false;
            break;
        default:
            break;
    }
}

static struct usbd_interface bl_intf;
static struct usbd_endpoint bl_out_ep = {
    .ep_addr = USB_I2C_EP_OUT,
    .ep_cb = bl_out_cb,
};
static struct usbd_endpoint bl_in_ep = {
    .ep_addr = USB_I2C_EP_IN,
    .ep_cb = bl_in_cb,
};

static uint16_t handle_request(const uint8_t *req, uint32_t len, uint16_t mps, uint8_t *rsp) {
    memset(rsp, 0, 8U);
    if (len < 8U || len > BL_USB_BUF_SIZE) {
        rsp[2] = 3U; /* BRIDGE_BAD_REQUEST */
        return 8U;
    }
    uint8_t cmd = req[0];
    rsp[0] = cmd;
    rsp[1] = req[1];
    rsp[2] = 3U;
    uint16_t wlen = get16(req + 4);
    uint16_t rlen = get16(req + 6);
    if (req[3] != 0U || (mps != 64U && mps != 512U) ||
        wlen > 4592U || rlen > 4592U) {
        return 8U;
    }
    uint32_t frame = 8U + (uint32_t)wlen;
    bool padded = (frame % mps) == 0U;
    if (len != frame + (padded ? 1U : 0U) || (padded && req[frame] != 0U)) {
        return 8U;
    }

    uint8_t st = 3U;
    uint32_t detail = 0U;
    uint16_t data_len = 0U;

    if (cmd == 0x01U) {
        if (req[2] != 0U || wlen != 0U || rlen != 0U) return 8U;
        static const char id[] = "usb_i2c_boot 0.1 (" UBT_TARGET_MCU_NAME ")";
        rsp[8] = 2U;
        memcpy(rsp + 9, id, sizeof(id) - 1U);
        st = 0U;
        data_len = (uint16_t)sizeof(id);
    } else if (cmd == 0x02U) {
        if (req[2] != 0U || wlen != 0U || rlen != 0U) return 8U;
        memset(rsp + 8, 0, 20U);
        rsp[8] = 1U;
        st = 0U;
        data_len = 20U;
    } else if (cmd >= CMD_BOOT_INFO && cmd <= CMD_BOOT_REBOOT) {
        st = boot_proto_handle(cmd, req + 8, wlen, rlen, rsp + 8, &data_len, &detail);
    } else {
        st = 6U; /* BRIDGE_UNSUPPORTED while in Bootloader mode */
    }

    rsp[2] = st;
    put32(rsp + 4, detail);
    uint16_t total = (uint16_t)(8U + (st == 0U ? data_len : 0U));
    if (st == 0U && (cmd == 0x03U || cmd >= 0x13U) && (total % 64U) == 0U) {
        rsp[total++] = 0U;
    }
    return total;
}

int main(void) {
    board_init();
    boot_proto_init();

    if (boot_engine_startup() == BOOT_STARTUP_JUMP_APP) {
        boot_hw_jump_to_app(UBT_APP_LOAD_ADDR);
    }

    board_init_usb((USB_Type *)CONFIG_HPM_USBD_BASE);
    intc_set_irq_priority(CONFIG_HPM_USBD_IRQn, 1U);
    usb_i2c_fill_serial();
    usbd_desc_register(0U, &usb_i2c_descriptor);
    usbd_add_interface(0U, &bl_intf);
    usbd_add_endpoint(0U, &bl_out_ep);
    usbd_add_endpoint(0U, &bl_in_ep);
    usbd_initialize(0U, CONFIG_HPM_USBD_BASE, bl_event_handler);

    while (1) {
        uint32_t cur_epoch = bl_epoch;
        if (bl_task_epoch != cur_epoch) {
            bl_tx_busy = false;
            bl_tx_done = false;
            bl_task_epoch = cur_epoch;
        }
        if (!bl_session_ready()) continue;

        if (bl_tx_busy) {
            if (!bl_tx_done) continue;
            bl_tx_done = false;
            bl_tx_busy = false;
            boot_hw_poll_reboot();
        }

        if (bl_rx_ready) {
            uint32_t len = bl_rx_len;
            bl_rx_ready = false;
            uint16_t mps = usbd_get_port_speed(0U) == USB_SPEED_HIGH ? 512U : 64U;
            if (!bl_session_ready()) continue;
            uint16_t rsp_len = handle_request(bl_rx_buf, len, mps, bl_tx_buf);

            intc_m_disable_irq(CONFIG_HPM_USBD_IRQn);
            if (bl_session_ready()) {
                bl_tx_epoch = bl_epoch;
                bl_tx_done = false;
                bl_tx_busy = true;
                if (usbd_ep_start_write(0U, USB_I2C_EP_IN, bl_tx_buf, rsp_len) != 0) {
                    bl_configured = false;
                    bl_epoch++;
                }
            }
            intc_m_enable_irq(CONFIG_HPM_USBD_IRQn);
            continue;
        }

        if (!bl_rx_armed && !bl_rx_ready) {
            intc_m_disable_irq(CONFIG_HPM_USBD_IRQn);
            if (bl_session_ready() && !bl_rx_armed && !bl_rx_ready) {
                bl_rx_armed = true;
                if (usbd_ep_start_read(0U, USB_I2C_EP_OUT, bl_rx_buf, sizeof(bl_rx_buf)) != 0) {
                    bl_configured = false;
                    bl_rx_armed = false;
                    bl_epoch++;
                }
            }
            intc_m_enable_irq(CONFIG_HPM_USBD_IRQn);
        }
    }
    return 0;
}
