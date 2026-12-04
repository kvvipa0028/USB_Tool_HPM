#ifndef USB_BUSTOOL_H
#define USB_BUSTOOL_H

#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32) || defined(__CYGWIN__)
#  if defined(USB_BUSTOOL_EXPORTS)
#    define UBT_API __declspec(dllexport)
#  elif defined(USB_BUSTOOL_STATIC)
#    define UBT_API
#  else
#    define UBT_API __declspec(dllimport)
#  endif
#elif defined(__GNUC__) && __GNUC__ >= 4
#  define UBT_API __attribute__((visibility("default")))
#else
#  define UBT_API
#endif

#ifdef __cplusplus
extern "C" {
#endif

#define UBT_API_VERSION 1U

typedef struct ubt_device ubt_device_t;

typedef enum ubt_error_code {
    UBT_OK = 0,
    UBT_ERR_INVALID_ARG = -1,
    UBT_ERR_NULL_HANDLE = -2,
    UBT_ERR_BUFFER_TOO_SMALL = -3,
    UBT_ERR_OPEN = -4,
    UBT_ERR_PROTOCOL = -5,
    UBT_ERR_SESSION_INVALIDATED = -6,
    UBT_ERR_OPERATION = -7,
    UBT_ERR_UNSUPPORTED = -8,
    UBT_ERR_INTERNAL = -99
} ubt_error_code_t;

typedef enum ubt_backend_kind {
    UBT_BACKEND_USB = 0,
    UBT_BACKEND_OFFLINE = 1
} ubt_backend_kind_t;

typedef struct ubt_error_info {
    int32_t code;
    uint8_t session_invalidated;
    uint8_t result_unknown;
    uint8_t has_status;
    uint8_t status;
    uint8_t has_hpm_stat;
    uint8_t _reserved[3];
    uint32_t hpm_stat;
    char message[256];
} ubt_error_info_t;

typedef struct ubt_device_info {
    char serial[64];
    char speed[32];
} ubt_device_info_t;

typedef struct ubt_capabilities {
    uint8_t has_extension_version;
    uint8_t extension_version;
    uint8_t port_count;
    uint8_t supports_custom_speed;
    uint8_t supports_port_transfer;
    uint8_t _reserved[3];
    uint32_t max_transfer;
    uint32_t fixed_speed_hz;
    uint32_t min_speed_hz;
    uint32_t max_speed_hz;
} ubt_capabilities_t;

typedef struct ubt_port_config {
    uint8_t role;
    uint8_t slave_address;
    uint8_t _reserved[2];
    uint32_t speed_hz;
    uint32_t stretch_timeout_us;
    uint32_t transaction_timeout_us;
} ubt_port_config_t;

typedef struct ubt_port_state {
    uint8_t port;
    uint8_t activity;
    uint8_t _reserved[2];
    uint32_t calculated_speed_hz;
    ubt_port_config_t config;
    uint64_t config_generation;
    uint64_t table_generation;
} ubt_port_state_t;

typedef struct ubt_recovery_result {
    uint8_t port;
    uint8_t clocks_sent;
    uint8_t initial_lines;
    uint8_t final_lines;
    uint32_t reason;
} ubt_recovery_result_t;

typedef struct ubt_multibus_caps {
    uint8_t version;
    uint8_t _reserved[3];
    uint32_t max_spi;
    uint32_t pwm_min_hz;
    uint32_t pwm_max_hz;
    uint32_t spi_min_hz;
    uint32_t spi_max_hz;
    uint32_t lease_ms;
    uint32_t capture_max_hz;
} ubt_multibus_caps_t;

typedef struct ubt_multibus_state {
    uint8_t pwm_enabled;
    uint8_t capture_enabled;
    uint8_t capture_status;
    uint8_t input_high;
    uint32_t requested_millihz;
    uint32_t period;
    uint32_t high;
    uint32_t clock_hz;
    uint32_t capture_period;
    uint32_t capture_high;
    uint32_t sequence;
    uint32_t age_ms;
    uint32_t lease_left_ms;
    uint32_t timeout_ms;
} ubt_multibus_state_t;

typedef struct ubt_gpio_caps {
    uint8_t version;
    uint8_t pin_count;
    uint8_t supports_pull_up;
    uint8_t supports_pull_down;
    uint32_t valid_mask;
} ubt_gpio_caps_t;

typedef struct ubt_gpio_state {
    uint8_t version;
    uint8_t pin_count;
    uint8_t _reserved[2];
    uint32_t dir_mask;
    uint32_t out_mask;
    uint32_t in_mask;
    uint32_t pull_up_mask;
    uint32_t pull_down_mask;
} ubt_gpio_state_t;

typedef struct ubt_gpio_config {
    uint32_t apply_mask;
    uint32_t dir_mask;
    uint32_t out_mask;
    uint32_t pull_up_mask;
    uint32_t pull_down_mask;
} ubt_gpio_config_t;

typedef struct ubt_uart_caps {
    uint8_t version;
    uint8_t port_count;
    uint8_t supports_7bit;
    uint8_t supports_8bit;
    uint8_t supports_parity;
    uint8_t supports_2stop;
    uint8_t supports_rts_cts;
    uint8_t _reserved;
    uint16_t max_tx_chunk;
    uint16_t max_rx_chunk;
    uint32_t min_baud;
    uint32_t max_baud;
    uint32_t rx_buf_size;
} ubt_uart_caps_t;

typedef struct ubt_uart_open_req {
    uint8_t channel;
    uint8_t data_bits;
    uint8_t parity;
    uint8_t stop_bits;
    uint8_t rts_cts;
    uint8_t _reserved[3];
    uint32_t baud;
} ubt_uart_open_req_t;

typedef struct ubt_uart_opened {
    uint8_t channel;
    uint8_t open;
    uint8_t _reserved[2];
    uint32_t actual_baud;
    uint32_t clock_hz;
} ubt_uart_opened_t;

typedef struct ubt_uart_status {
    uint8_t channel;
    uint8_t open;
    uint8_t data_bits;
    uint8_t parity;
    uint8_t stop_bits;
    uint8_t _reserved[3];
    uint32_t baud;
    uint32_t rx_available;
    uint32_t rx_dropped;
    uint32_t rx_errors;
    uint32_t tx_total;
} ubt_uart_status_t;

typedef struct ubt_uart_write_res {
    uint32_t written;
    uint32_t rx_available;
} ubt_uart_write_res_t;

/* Diagnostics (thread-local) */
UBT_API uint32_t ubt_api_version(void);
UBT_API int32_t ubt_last_error(ubt_error_info_t *out_info);
UBT_API const char *ubt_last_error_message(void);

/* Discovery & Session Lifecycle */
UBT_API int32_t ubt_list_devices(ubt_device_info_t *out_list, uint32_t max_count, uint32_t *out_count);
UBT_API int32_t ubt_open_usb(const char *serial_or_null, ubt_device_t **out_dev);
UBT_API int32_t ubt_open_offline(ubt_device_t **out_dev);
UBT_API void ubt_close(ubt_device_t *dev);
UBT_API int32_t ubt_is_usable(ubt_device_t *dev, uint8_t *out_usable);
UBT_API int32_t ubt_backend_kind(ubt_device_t *dev, uint8_t *out_kind);
UBT_API int32_t ubt_ping(ubt_device_t *dev, char *out_buf, uint32_t buf_cap, uint32_t *out_len);
UBT_API int32_t ubt_get_capabilities(ubt_device_t *dev, ubt_capabilities_t *out_caps);

/* I2C & Control Protocol v1 */
UBT_API int32_t ubt_i2c_transfer(
    ubt_device_t *dev,
    uint8_t port,
    uint8_t addr,
    uint32_t speed_hz,
    const uint8_t *wdata,
    uint32_t wlen,
    uint8_t *rdata,
    uint32_t rlen
);
UBT_API int32_t ubt_i2c_port_state(ubt_device_t *dev, uint8_t port, ubt_port_state_t *out_state);
UBT_API int32_t ubt_i2c_configure_port(
    ubt_device_t *dev,
    uint8_t port,
    const ubt_port_config_t *config,
    uint8_t use_cas,
    uint64_t expected_generation,
    ubt_port_state_t *out_state
);
UBT_API int32_t ubt_i2c_table_read(
    ubt_device_t *dev,
    uint8_t port,
    uint16_t offset,
    uint16_t len,
    uint8_t *out_data,
    uint64_t *out_generation
);
UBT_API int32_t ubt_i2c_table_write(
    ubt_device_t *dev,
    uint8_t port,
    uint16_t offset,
    const uint8_t *data,
    uint16_t len,
    uint8_t use_cas,
    uint64_t expected_generation,
    uint64_t *out_generation
);
UBT_API int32_t ubt_i2c_probe(ubt_device_t *dev, uint8_t port, uint8_t addr, uint8_t *out_found);
UBT_API int32_t ubt_i2c_scan(
    ubt_device_t *dev,
    uint8_t port,
    uint8_t *out_addrs,
    uint32_t max_addrs,
    uint32_t *out_count
);
UBT_API int32_t ubt_i2c_recover(ubt_device_t *dev, uint8_t port, ubt_recovery_result_t *out_res);
UBT_API int32_t ubt_i2c_frontend_get(ubt_device_t *dev, uint8_t port, uint32_t *out_vref_mv, uint8_t *out_valid);

/* Multibus: SPI3 / PWM / Capture */
UBT_API int32_t ubt_multibus_caps(ubt_device_t *dev, ubt_multibus_caps_t *out_caps);
UBT_API int32_t ubt_multibus_state(ubt_device_t *dev, ubt_multibus_state_t *out_state);
UBT_API int32_t ubt_multibus_stop(ubt_device_t *dev, ubt_multibus_state_t *out_state_or_null);
UBT_API int32_t ubt_spi_transfer(
    ubt_device_t *dev,
    uint32_t hz,
    uint8_t mode,
    uint8_t lsb_first,
    const uint8_t *tx,
    uint32_t len,
    uint8_t *rx,
    uint32_t *out_actual_hz
);
UBT_API int32_t ubt_pwm_set(
    ubt_device_t *dev,
    uint8_t enabled,
    uint32_t millihz,
    uint32_t duty_ppm,
    ubt_multibus_state_t *out_state_or_null
);
UBT_API int32_t ubt_capture_set(
    ubt_device_t *dev,
    uint8_t enabled,
    uint32_t timeout_ms,
    ubt_multibus_state_t *out_state_or_null
);

/* GPIO (0x50..=0x53) */
UBT_API int32_t ubt_gpio_caps(ubt_device_t *dev, ubt_gpio_caps_t *out_caps);
UBT_API int32_t ubt_gpio_state(ubt_device_t *dev, ubt_gpio_state_t *out_state);
UBT_API int32_t ubt_gpio_config(
    ubt_device_t *dev,
    const ubt_gpio_config_t *cfg,
    ubt_gpio_state_t *out_state_or_null
);
UBT_API int32_t ubt_gpio_reset(ubt_device_t *dev, ubt_gpio_state_t *out_state_or_null);

/* UART1 (0x58..=0x5E) */
UBT_API int32_t ubt_uart_caps(ubt_device_t *dev, ubt_uart_caps_t *out_caps);
UBT_API int32_t ubt_uart_open(
    ubt_device_t *dev,
    const ubt_uart_open_req_t *req,
    ubt_uart_opened_t *out_opened_or_null
);
UBT_API int32_t ubt_uart_close(ubt_device_t *dev, uint8_t channel);
UBT_API int32_t ubt_uart_status(ubt_device_t *dev, uint8_t channel, ubt_uart_status_t *out_status);
UBT_API int32_t ubt_uart_write(
    ubt_device_t *dev,
    uint8_t channel,
    const uint8_t *data,
    uint32_t len,
    uint32_t baud,
    ubt_uart_write_res_t *out_res_or_null
);
UBT_API int32_t ubt_uart_read(
    ubt_device_t *dev,
    uint8_t channel,
    uint16_t max_len,
    uint8_t *out_buf,
    uint32_t buf_cap,
    uint32_t *out_len,
    uint16_t *out_remaining,
    uint32_t *out_dropped,
    uint32_t *out_errors
);
UBT_API int32_t ubt_uart_clear(ubt_device_t *dev, uint8_t channel);

#ifdef __cplusplus
}
#endif

#endif
