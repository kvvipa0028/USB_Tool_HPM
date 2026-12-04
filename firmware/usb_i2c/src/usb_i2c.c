/* OUT rearms after IN completion.
 * USB reset changes the epoch and discards pending requests and replies.
 * Suspend leaves submitted USB descriptors owned by the SDK.
 */
#include <string.h>
#include "board.h"
#include "usbd_core.h"
#include "usb_config.h"
#include "usb_i2c.h"
#include "bridge_protocol.h"
#include "multibus.h"
#include "boot_hw.h"
#include "i2c_int.h"
#include "io_uart.h"

_Static_assert(8U + BRIDGE_USB_PAYLOAD_MAX + 1U <= BRIDGE_USB_BUFFER_SIZE,
               "Protocol header, payload and pad must fit in the USB slot");
USB_NOCACHE_RAM_SECTION USB_MEM_ALIGNX static uint8_t rx_buf[BRIDGE_USB_BUFFER_SIZE];
USB_NOCACHE_RAM_SECTION USB_MEM_ALIGNX static uint8_t tx_buf[BRIDGE_USB_BUFFER_SIZE];
static uint8_t s_busid;
static volatile bool configured, rx_ready, rx_armed, tx_done;
static volatile bool suspended;
static volatile uint32_t rx_len, epoch;
static volatile uint32_t suspend_count;
static uint32_t task_epoch;
static uint32_t handled_suspend;
static volatile uint32_t tx_epoch;
static bool active;
static volatile bool tx_busy;
static bridge_protocol_t protocol;

static void usbd_event_handler(uint8_t busid, uint8_t event)
{
    (void)busid;
    switch (event) {
    case USBD_EVENT_RESET:
    case USBD_EVENT_DISCONNECTED:
        configured = false; suspended = false; rx_ready = false; rx_armed = false; ++epoch;
        break;
    case USBD_EVENT_CONFIGURED:
        configured = true; suspended = false; rx_ready = false; rx_armed = false; ++epoch;
        /* Main loop first aborts the preceding epoch, then arms RX. */
        break;
    case USBD_EVENT_SUSPEND:
        if (configured && !suspended) {
            suspended = true;
            rx_ready = false;
            ++suspend_count;
        }
        break;
    case USBD_EVENT_RESUME:
        suspended = false;
        break;
    default: break;
    }
}
static void ep_out_cb(uint8_t busid, uint8_t ep, uint32_t nbytes)
{
    (void)busid; (void)ep;
    if (configured && rx_armed) {
        rx_len = nbytes; rx_armed = false; rx_ready = !suspended;
    }
}
static void ep_in_cb(uint8_t busid, uint8_t ep, uint32_t nbytes)
{
    (void)busid; (void)ep; (void)nbytes;
    /* HPM reset clears ENDPTCOMPLETE and flushes QHD/QTD before reconfigure.
     * Disconnect can still share an IRQ with an old completion: ignore it. */
    if (configured && tx_busy && tx_epoch == epoch) tx_done = true;
}
static struct usbd_endpoint out_ep = { .ep_addr = USB_I2C_EP_OUT, .ep_cb = ep_out_cb };
static struct usbd_endpoint in_ep = { .ep_addr = USB_I2C_EP_IN, .ep_cb = ep_in_cb };
static struct usbd_interface intf;

static bool usb_session_ready(void)
{
    return configured && !suspended && task_epoch == epoch && handled_suspend == suspend_count;
}

void usb_i2c_task(void)
{
    uint32_t current_epoch = epoch;
    uint32_t current_suspend = suspend_count;
    if (task_epoch != current_epoch) {
        i2c_int_abort();
        bridge_ports_abort();
        mb_abort();
        io_abort();
        active = false; tx_busy = false; tx_done = false;
        task_epoch = current_epoch;
        handled_suspend = current_suspend;
    } else if (handled_suspend != current_suspend) {
        handled_suspend = current_suspend;
    }
    bridge_ports_poll();
    i2c_int_poll();
    mb_poll();
    io_poll();
    if (!usb_session_ready()) return;
    if (tx_busy) {
        if (!tx_done) return;
        tx_done = false; tx_busy = false; active = false;
        boot_hw_poll_reboot();
    }
    if (rx_ready && !active) {
        uint32_t len = rx_len;
        rx_ready = false;
        uint16_t mps = usbd_get_port_speed(s_busid) == USB_SPEED_HIGH ? 512 : 64;
        if (!usb_session_ready()) return;
        bridge_protocol_start(&protocol, rx_buf, len, mps, tx_buf);
        active = true; /* The protocol now belongs to this request. */
    }
    if (active && bridge_protocol_poll(&protocol)) {
        /* Exclude USB callbacks only: slave IRQs stay serviceable while the
         * endpoint driver builds/primes its descriptor. */
        intc_m_disable_irq(CONFIG_HPM_USBD_IRQn);
        if (usb_session_ready()) {
            tx_epoch = epoch; tx_done = false;
            tx_busy = true;
            if (usbd_ep_start_write(s_busid, USB_I2C_EP_IN, tx_buf, protocol.response_len) != 0) {
                configured = false; ++epoch;
            }
        }
        intc_m_enable_irq(CONFIG_HPM_USBD_IRQn);
        return;
    }
    if (!active && !rx_armed && !rx_ready) {
        intc_m_disable_irq(CONFIG_HPM_USBD_IRQn);
        if (usb_session_ready() && !rx_armed && !rx_ready) {
            rx_armed = true;
            if (usbd_ep_start_read(s_busid, USB_I2C_EP_OUT, rx_buf, sizeof(rx_buf)) != 0) {
                configured = false; rx_armed = false; ++epoch;
            }
        }
        intc_m_enable_irq(CONFIG_HPM_USBD_IRQn);
    }
}
void usb_i2c_init(uint8_t busid, uint32_t reg_base)
{
    s_busid = busid;
    usb_i2c_fill_serial();
    usbd_desc_register(busid, &usb_i2c_descriptor);
    usbd_add_interface(busid, &intf);
    usbd_add_endpoint(busid, &out_ep);
    usbd_add_endpoint(busid, &in_ep);
    usbd_initialize(busid, reg_base, usbd_event_handler);
}
