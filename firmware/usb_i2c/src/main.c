/*
 * usb_i2c: USB-to-I2C bridge prototype for HPM6300EVK.
 * CH0 I2C plus independent PWM, capture and SPI3.
 */

#include "board.h"
#include "usb_config.h"
#include "usb_i2c.h"
#include "i2c_port.h"
#include "i2c_int.h"
#include "multibus.h"
#include "io_uart.h"
#include "boot_proto.h"

int main(void)
{
    board_init();
    bridge_ports_init();
    i2c_int_init();
    mb_init();
    io_init();
    boot_proto_init();
    board_init_usb((USB_Type *)CONFIG_HPM_USBD_BASE);
    intc_set_irq_priority(CONFIG_HPM_USBD_IRQn, 1);

    usb_i2c_init(0, CONFIG_HPM_USBD_BASE);

    while (1) {
        usb_i2c_task();
    }
    return 0;
}
