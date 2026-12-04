#include <assert.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>
#include "usb_bustool.h"

static void check_struct_sizes(void) {
    assert(sizeof(ubt_error_info_t) == 272);
    assert(sizeof(ubt_device_info_t) == 96);
    assert(sizeof(ubt_capabilities_t) == 24);
    assert(sizeof(ubt_port_config_t) == 16);
    assert(sizeof(ubt_port_state_t) == 40);
    assert(sizeof(ubt_recovery_result_t) == 8);
    assert(sizeof(ubt_multibus_caps_t) == 32);
    assert(sizeof(ubt_multibus_state_t) == 44);
    assert(sizeof(ubt_gpio_caps_t) == 8);
    assert(sizeof(ubt_gpio_state_t) == 24);
    assert(sizeof(ubt_gpio_config_t) == 20);
    assert(sizeof(ubt_uart_caps_t) == 24);
    assert(sizeof(ubt_uart_open_req_t) == 12);
    assert(sizeof(ubt_uart_opened_t) == 12);
    assert(sizeof(ubt_uart_status_t) == 28);
    assert(sizeof(ubt_uart_write_res_t) == 8);
}

static void *worker_thread(void *arg) {
    ubt_device_t *dev = (ubt_device_t *)arg;
    for (int i = 0; i < 20; ++i) {
        ubt_port_state_t st;
        assert(ubt_i2c_port_state(dev, 0, &st) == UBT_OK);
        uint8_t addrs[16] = {0};
        uint32_t count = 0;
        assert(ubt_i2c_scan(dev, 0, addrs, 16, &count) == UBT_OK);
        assert(count == 1 && addrs[0] == 0x50);
    }
    return NULL;
}

static void test_offline(void) {
    assert(ubt_api_version() == UBT_API_VERSION);

    ubt_device_t *dev = NULL;
    assert(ubt_open_offline(&dev) == UBT_OK);
    assert(dev != NULL);

    uint8_t usable = 0, kind = 0;
    assert(ubt_is_usable(dev, &usable) == UBT_OK && usable == 1);
    assert(ubt_backend_kind(dev, &kind) == UBT_OK && kind == UBT_BACKEND_OFFLINE);

    char ping[128] = {0};
    uint32_t ping_len = 0;
    assert(ubt_ping(dev, ping, sizeof(ping), &ping_len) == UBT_OK);
    assert(ping_len > 0 && strstr(ping, "offline") != NULL);

    ubt_capabilities_t caps;
    assert(ubt_get_capabilities(dev, &caps) == UBT_OK);
    assert(caps.port_count == 1 && caps.max_transfer == 256);

    /* I2C 0x50 write + repeated-START read */
    uint8_t wr[4] = {0x10, 0xDE, 0xAD, 0xBE};
    assert(ubt_i2c_transfer(dev, 0, 0x50, 100000, wr, 4, NULL, 0) == UBT_OK);
    uint8_t reg = 0x10;
    uint8_t rd[3] = {0};
    assert(ubt_i2c_transfer(dev, 0, 0x50, 100000, &reg, 1, rd, 3) == UBT_OK);
    assert(rd[0] == 0xDE && rd[1] == 0xAD && rd[2] == 0xBE);

    /* NACK preserves session and leaves result_unknown=0 for pure read/probe miss */
    uint8_t found = 1;
    assert(ubt_i2c_probe(dev, 0, 0x48, &found) == UBT_OK && found == 0);
    ubt_recovery_result_t rec;
    assert(ubt_i2c_recover(dev, 0, &rec) == UBT_OK && rec.reason == 0);

    /* Switch to slave, CAS write + read + conflict diagnostics */
    ubt_port_state_t st;
    assert(ubt_i2c_port_state(dev, 0, &st) == UBT_OK);
    ubt_port_config_t cfg = st.config;
    cfg.role = 1;
    assert(ubt_i2c_configure_port(dev, 0, &cfg, 1, st.config_generation, &st) == UBT_OK);
    assert(st.config_generation == 1 && st.config.role == 1);

    uint8_t pat[2] = {0x5A, 0xC3};
    uint64_t tbl_gen = 0;
    assert(ubt_i2c_table_write(dev, 0, 0x20, pat, 2, 1, 0, &tbl_gen) == UBT_OK);
    assert(tbl_gen == 1);

    uint8_t tbl_rd[2] = {0};
    uint64_t rd_gen = 0;
    assert(ubt_i2c_table_read(dev, 0, 0x20, 2, tbl_rd, &rd_gen) == UBT_OK);
    assert(rd_gen == 1 && tbl_rd[0] == 0x5A && tbl_rd[1] == 0xC3);

    assert(ubt_i2c_table_write(dev, 0, 0x20, pat, 2, 1, 0, &tbl_gen) == UBT_ERR_OPERATION);
    ubt_error_info_t err;
    assert(ubt_last_error(&err) == UBT_OK);
    assert(err.has_status == 1 && err.status == 7 && err.result_unknown == 0);

    cfg.role = 0;
    assert(ubt_i2c_configure_port(dev, 0, &cfg, 1, st.config_generation, &st) == UBT_OK);

    /* Concurrent threads against one offline handle */
    pthread_t th[4];
    for (int i = 0; i < 4; ++i) {
        assert(pthread_create(&th[i], NULL, worker_thread, dev) == 0);
    }
    for (int i = 0; i < 4; ++i) {
        assert(pthread_join(th[i], NULL) == 0);
    }

    /* Unsupported checks */
    ubt_gpio_caps_t gcaps;
    assert(ubt_gpio_caps(dev, &gcaps) == UBT_ERR_UNSUPPORTED);
    assert(ubt_is_usable(NULL, &usable) == UBT_ERR_NULL_HANDLE);

    ubt_close(dev);
    printf("c_api_test offline: PASS\n");
}

static void test_usb(void) {
    ubt_device_info_t list[8];
    uint32_t count = 0;
    assert(ubt_list_devices(list, 8, &count) == UBT_OK);
    assert(count >= 1);

    ubt_device_t *dev = NULL;
    assert(ubt_open_usb(NULL, &dev) == UBT_OK);
    char ping[128] = {0};
    assert(ubt_ping(dev, ping, sizeof(ping), NULL) == UBT_OK);
    assert(strstr(ping, "usb_i2c 0.7") != NULL);

    /* Read-only ADS1115 0x48 config register */
    uint8_t reg = 0x01;
    uint8_t ads_cfg[2] = {0};
    assert(ubt_i2c_transfer(dev, 0, 0x48, 100000, &reg, 1, ads_cfg, 2) == UBT_OK);

    /* Read-only W25Q128 JEDEC ID */
    uint8_t spi_tx[4] = {0x9F, 0, 0, 0};
    uint8_t spi_rx[4] = {0};
    assert(ubt_spi_transfer(dev, 1000000, 0, 0, spi_tx, 4, spi_rx, NULL) == UBT_OK);
    assert(spi_rx[1] == 0xEF && spi_rx[2] == 0x40 && spi_rx[3] == 0x18);

    /* GPIO D1 out/in/pull check + reset */
    ubt_gpio_caps_t gcaps;
    assert(ubt_gpio_caps(dev, &gcaps) == UBT_OK && gcaps.pin_count == 8);
    ubt_gpio_config_t gcfg = {0x02, 0x02, 0x02, 0x00, 0x00};
    ubt_gpio_state_t gst;
    assert(ubt_gpio_config(dev, &gcfg, &gst) == UBT_OK);
    assert((gst.in_mask & 0x02) != 0);
    assert(ubt_gpio_reset(dev, &gst) == UBT_OK);

    /* UART1 loopback 115200 */
    ubt_uart_open_req_t ureq = {0, 8, 0, 1, 0, {0, 0, 0}, 115200};
    assert(ubt_uart_open(dev, &ureq, NULL) == UBT_OK);
    const uint8_t msg[] = {'C', '-', 'S', 'D', 'K', '-', 'U', 'A', 'R', 'T', '1', '!'};
    assert(ubt_uart_write(dev, 0, msg, sizeof(msg), 115200, NULL) == UBT_OK);
    uint8_t ubuf[64] = {0};
    uint32_t ulen = 0;
    assert(ubt_uart_read(dev, 0, 64, ubuf, sizeof(ubuf), &ulen, NULL, NULL, NULL) == UBT_OK);
    assert(ulen == sizeof(msg) && memcmp(ubuf, msg, sizeof(msg)) == 0);
    assert(ubt_uart_close(dev, 0) == UBT_OK);

    ubt_close(dev);
    printf("c_api_test usb: PASS (%s)\n", ping);
}

int main(int argc, char **argv) {
    check_struct_sizes();
    test_offline();
    if (argc > 1 && strcmp(argv[1], "--usb") == 0) {
        test_usb();
    }
    return 0;
}
