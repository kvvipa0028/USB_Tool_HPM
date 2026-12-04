use usb_i2c::io::{GpioConfig, GpioState, UartOpenRequest, UartParity};
use usb_i2c::multibus::{CaptureStatus, Request as MbRequest, Response as MbResponse, State as MbState};

use crate::types::{
    UbtGpioCaps, UbtGpioConfig, UbtGpioState, UbtMultibusCaps, UbtMultibusState, UbtUartCaps,
    UbtUartOpenReq, UbtUartOpened, UbtUartStatus, UbtUartWriteRes,
};
use crate::{
    fail_device, fail_with, guard_ffi, lock_device, opt_write, ubt_device_t,
    UBT_ERR_BUFFER_TOO_SMALL, UBT_ERR_INVALID_ARG, UBT_ERR_OPERATION, UBT_ERR_UNSUPPORTED, UBT_OK,
};

fn convert_mb_state(s: &MbState) -> UbtMultibusState {
    let status = match s.capture_status {
        CaptureStatus::Stopped => 0,
        CaptureStatus::Waiting => 1,
        CaptureStatus::Valid => 2,
        CaptureStatus::NoSignal => 3,
        CaptureStatus::OutOfRange => 4,
    };
    UbtMultibusState {
        pwm_enabled: u8::from(s.pwm_enabled),
        capture_enabled: u8::from(s.capture_enabled),
        capture_status: status,
        input_high: u8::from(s.input_high),
        requested_millihz: s.requested_millihz,
        period: s.period,
        high: s.high,
        clock_hz: s.clock_hz,
        capture_period: s.capture_period,
        capture_high: s.capture_high,
        sequence: s.sequence,
        age_ms: s.age_ms,
        lease_left_ms: s.lease_left_ms,
        timeout_ms: s.timeout_ms,
    }
}

fn convert_gpio_state(s: &GpioState) -> UbtGpioState {
    UbtGpioState {
        version: s.version,
        pin_count: s.pin_count,
        _reserved: [0; 2],
        dir_mask: s.dir_mask,
        out_mask: s.out_mask,
        in_mask: s.in_mask,
        pull_up_mask: s.pull_up_mask,
        pull_down_mask: s.pull_down_mask,
    }
}

#[no_mangle]
pub unsafe extern "C" fn ubt_multibus_caps(
    dev: *mut ubt_device_t,
    out_caps: *mut UbtMultibusCaps,
) -> i32 {
    guard_ffi(|| {
        if out_caps.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_caps is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.multibus(&MbRequest::Capabilities) {
            Ok(MbResponse::Capabilities(Some(c))) => {
                *out_caps = UbtMultibusCaps {
                    version: c.version,
                    _reserved: [0; 3],
                    max_spi: c.max_spi as u32,
                    pwm_min_hz: c.pwm_min_hz,
                    pwm_max_hz: c.pwm_max_hz,
                    spi_min_hz: c.spi_min_hz,
                    spi_max_hz: c.spi_max_hz,
                    lease_ms: c.lease_ms,
                    capture_max_hz: c.capture_max_hz,
                };
                UBT_OK
            }
            Ok(MbResponse::Capabilities(None)) => {
                fail_with(UBT_ERR_UNSUPPORTED, "firmware does not support multibus")
            }
            Ok(_) => fail_with(UBT_ERR_OPERATION, "unexpected multibus response"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_multibus_state(
    dev: *mut ubt_device_t,
    out_state: *mut UbtMultibusState,
) -> i32 {
    guard_ffi(|| {
        if out_state.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_state is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.multibus(&MbRequest::State) {
            Ok(MbResponse::State(s)) => {
                *out_state = convert_mb_state(&s);
                UBT_OK
            }
            Ok(_) => fail_with(UBT_ERR_OPERATION, "unexpected multibus state response"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_multibus_stop(
    dev: *mut ubt_device_t,
    out_state_or_null: *mut UbtMultibusState,
) -> i32 {
    guard_ffi(|| {
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.multibus(&MbRequest::Stop) {
            Ok(MbResponse::State(s)) => {
                opt_write(out_state_or_null, convert_mb_state(&s));
                UBT_OK
            }
            Ok(_) => fail_with(UBT_ERR_OPERATION, "unexpected multibus stop response"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_spi_transfer(
    dev: *mut ubt_device_t,
    hz: u32,
    mode: u8,
    lsb_first: u8,
    tx: *const u8,
    len: u32,
    rx: *mut u8,
    out_actual_hz: *mut u32,
) -> i32 {
    guard_ffi(|| {
        if len == 0 || tx.is_null() || rx.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "SPI transfer requires non-empty tx/rx");
        }
        let tx_vec = std::slice::from_raw_parts(tx, len as usize).to_vec();
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.multibus(&MbRequest::Spi {
            hz,
            mode,
            lsb: lsb_first != 0,
            tx: tx_vec,
        }) {
            Ok(MbResponse::Spi { actual_hz, rx: data }) => {
                if data.len() != len as usize {
                    return fail_with(UBT_ERR_OPERATION, "SPI RX length mismatch");
                }
                std::slice::from_raw_parts_mut(rx, len as usize).copy_from_slice(&data);
                opt_write(out_actual_hz, actual_hz);
                UBT_OK
            }
            Ok(_) => fail_with(UBT_ERR_OPERATION, "unexpected SPI response"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_pwm_set(
    dev: *mut ubt_device_t,
    enabled: u8,
    millihz: u32,
    duty_ppm: u32,
    out_state_or_null: *mut UbtMultibusState,
) -> i32 {
    guard_ffi(|| {
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.multibus(&MbRequest::PwmMilliHz {
            enabled: enabled != 0,
            millihz,
            duty_ppm,
        }) {
            Ok(MbResponse::State(s)) => {
                opt_write(out_state_or_null, convert_mb_state(&s));
                UBT_OK
            }
            Ok(_) => fail_with(UBT_ERR_OPERATION, "unexpected PWM response"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_capture_set(
    dev: *mut ubt_device_t,
    enabled: u8,
    timeout_ms: u32,
    out_state_or_null: *mut UbtMultibusState,
) -> i32 {
    guard_ffi(|| {
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.multibus(&MbRequest::Capture {
            enabled: enabled != 0,
            timeout_ms,
        }) {
            Ok(MbResponse::State(s)) => {
                opt_write(out_state_or_null, convert_mb_state(&s));
                UBT_OK
            }
            Ok(_) => fail_with(UBT_ERR_OPERATION, "unexpected capture response"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_gpio_caps(
    dev: *mut ubt_device_t,
    out_caps: *mut UbtGpioCaps,
) -> i32 {
    guard_ffi(|| {
        if out_caps.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_caps is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.gpio_caps() {
            Ok(Some(c)) => {
                *out_caps = UbtGpioCaps {
                    version: c.version,
                    pin_count: c.pin_count,
                    supports_pull_up: u8::from(c.supports_pull_up),
                    supports_pull_down: u8::from(c.supports_pull_down),
                    valid_mask: c.valid_mask,
                };
                UBT_OK
            }
            Ok(None) => fail_with(UBT_ERR_UNSUPPORTED, "firmware does not support GPIO"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_gpio_state(
    dev: *mut ubt_device_t,
    out_state: *mut UbtGpioState,
) -> i32 {
    guard_ffi(|| {
        if out_state.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_state is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.gpio_state() {
            Ok(s) => {
                *out_state = convert_gpio_state(&s);
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_gpio_config(
    dev: *mut ubt_device_t,
    cfg: *const UbtGpioConfig,
    out_state_or_null: *mut UbtGpioState,
) -> i32 {
    guard_ffi(|| {
        if cfg.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "cfg is NULL");
        }
        let c = &*cfg;
        let rust_cfg = GpioConfig {
            apply_mask: c.apply_mask,
            dir_mask: c.dir_mask,
            out_mask: c.out_mask,
            pull_up_mask: c.pull_up_mask,
            pull_down_mask: c.pull_down_mask,
        };
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.gpio_config(&rust_cfg) {
            Ok(s) => {
                opt_write(out_state_or_null, convert_gpio_state(&s));
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_gpio_reset(
    dev: *mut ubt_device_t,
    out_state_or_null: *mut UbtGpioState,
) -> i32 {
    guard_ffi(|| {
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.gpio_reset() {
            Ok(s) => {
                opt_write(out_state_or_null, convert_gpio_state(&s));
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_uart_caps(
    dev: *mut ubt_device_t,
    out_caps: *mut UbtUartCaps,
) -> i32 {
    guard_ffi(|| {
        if out_caps.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_caps is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.uart_caps() {
            Ok(Some(c)) => {
                *out_caps = UbtUartCaps {
                    version: c.version,
                    port_count: c.port_count,
                    supports_7bit: u8::from(c.supports_7bit),
                    supports_8bit: u8::from(c.supports_8bit),
                    supports_parity: u8::from(c.supports_parity),
                    supports_2stop: u8::from(c.supports_2stop),
                    supports_rts_cts: u8::from(c.supports_rts_cts),
                    _reserved: 0,
                    max_tx_chunk: c.max_tx_chunk,
                    max_rx_chunk: c.max_rx_chunk,
                    min_baud: c.min_baud,
                    max_baud: c.max_baud,
                    rx_buf_size: c.rx_buf_size,
                };
                UBT_OK
            }
            Ok(None) => fail_with(UBT_ERR_UNSUPPORTED, "firmware does not support UART"),
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_uart_open(
    dev: *mut ubt_device_t,
    req: *const UbtUartOpenReq,
    out_opened_or_null: *mut UbtUartOpened,
) -> i32 {
    guard_ffi(|| {
        if req.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "req is NULL");
        }
        let r = &*req;
        let parity = match UartParity::from_u8(r.parity) {
            Ok(p) => p,
            Err(e) => return fail_with(UBT_ERR_INVALID_ARG, &e),
        };
        let rust_req = UartOpenRequest {
            channel: r.channel,
            data_bits: r.data_bits,
            parity,
            stop_bits: r.stop_bits,
            baud: r.baud,
            rts_cts: r.rts_cts != 0,
        };
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.uart_open(&rust_req) {
            Ok(opened) => {
                opt_write(
                    out_opened_or_null,
                    UbtUartOpened {
                        channel: opened.channel,
                        open: u8::from(opened.open),
                        _reserved: [0; 2],
                        actual_baud: opened.actual_baud,
                        clock_hz: opened.clock_hz,
                    },
                );
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_uart_close(dev: *mut ubt_device_t, channel: u8) -> i32 {
    guard_ffi(|| {
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.uart_close(channel) {
            Ok(()) => UBT_OK,
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_uart_status(
    dev: *mut ubt_device_t,
    channel: u8,
    out_status: *mut UbtUartStatus,
) -> i32 {
    guard_ffi(|| {
        if out_status.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_status is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.uart_status(channel) {
            Ok(st) => {
                *out_status = UbtUartStatus {
                    channel: st.channel,
                    open: u8::from(st.open),
                    data_bits: st.data_bits,
                    parity: st.parity as u8,
                    stop_bits: st.stop_bits,
                    _reserved: [0; 3],
                    baud: st.baud,
                    rx_available: st.rx_available,
                    rx_dropped: st.rx_dropped,
                    rx_errors: st.rx_errors,
                    tx_total: st.tx_total,
                };
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_uart_write(
    dev: *mut ubt_device_t,
    channel: u8,
    data: *const u8,
    len: u32,
    baud: u32,
    out_res_or_null: *mut UbtUartWriteRes,
) -> i32 {
    guard_ffi(|| {
        if len == 0 || data.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "UART write requires non-empty data");
        }
        let slice = std::slice::from_raw_parts(data, len as usize);
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.uart_write(channel, slice, baud) {
            Ok(res) => {
                opt_write(
                    out_res_or_null,
                    UbtUartWriteRes {
                        written: res.written,
                        rx_available: res.rx_available,
                    },
                );
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_uart_read(
    dev: *mut ubt_device_t,
    channel: u8,
    max_len: u16,
    out_buf: *mut u8,
    buf_cap: u32,
    out_len: *mut u32,
    out_remaining: *mut u16,
    out_dropped: *mut u32,
    out_errors: *mut u32,
) -> i32 {
    guard_ffi(|| {
        if out_len.is_null() || (buf_cap > 0 && out_buf.is_null()) {
            return fail_with(UBT_ERR_INVALID_ARG, "invalid UART read output buffer");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.uart_read(channel, max_len) {
            Ok(res) => {
                *out_len = res.data.len() as u32;
                opt_write(out_remaining, res.remaining);
                opt_write(out_dropped, res.rx_dropped);
                opt_write(out_errors, res.rx_errors);
                if res.data.len() > buf_cap as usize {
                    return fail_with(UBT_ERR_BUFFER_TOO_SMALL, "UART read buffer too small");
                }
                if !res.data.is_empty() {
                    std::slice::from_raw_parts_mut(out_buf, res.data.len())
                        .copy_from_slice(&res.data);
                }
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_uart_clear(dev: *mut ubt_device_t, channel: u8) -> i32 {
    guard_ffi(|| {
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.uart_clear(channel) {
            Ok(()) => UBT_OK,
            Err(e) => fail_device(e),
        }
    })
}
