#include <stdio.h>
#include <string.h>
#include "usb_bustool.h"

int main(int argc, char **argv) {
    int use_offline = (argc > 1 && strcmp(argv[1], "--offline") == 0);
    ubt_device_t *dev = NULL;
    int32_t rc = use_offline ? ubt_open_offline(&dev) : ubt_open_usb(NULL, &dev);
    if (rc != UBT_OK) {
        ubt_error_info_t err;
        ubt_last_error(&err);
        fprintf(stderr, "open failed (%d): %s\n", rc, err.message);
        return 1;
    }

    char ping[128] = {0};
    if (ubt_ping(dev, ping, sizeof(ping), NULL) == UBT_OK) {
        printf("connected: %s\n", ping);
    }

    uint8_t addrs[128];
    uint32_t count = 0;
    if (ubt_i2c_scan(dev, 0, addrs, sizeof(addrs), &count) == UBT_OK) {
        printf("i2c scan found %u device(s):", count);
        for (uint32_t i = 0; i < count; ++i) {
            printf(" 0x%02X", addrs[i]);
        }
        printf("\n");
    }

    if (!use_offline) {
        ubt_spi_transfer_demo:;
        uint8_t tx[4] = {0x9F, 0x00, 0x00, 0x00};
        uint8_t rx[4] = {0};
        uint32_t actual_hz = 0;
        if (ubt_spi_transfer(dev, 1000000, 0, 0, tx, 4, rx, &actual_hz) == UBT_OK) {
            printf("SPI JEDEC (%u Hz): %02X %02X %02X\n", actual_hz, rx[1], rx[2], rx[3]);
        }
    }

    ubt_close(dev);
    return 0;
}
