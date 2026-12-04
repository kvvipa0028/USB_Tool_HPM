#![allow(clippy::missing_safety_doc, non_camel_case_types)]

pub mod bus;
pub mod i2c;
pub mod types;

use std::cell::RefCell;
use std::ffi::CStr;
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard};

use usb_i2c::bridge::list_devices;
use usb_i2c::control::ControlStatus;
use usb_i2c::device::{BackendKind, Device, DeviceError};

use crate::types::{UbtCapabilities, UbtDeviceInfo, UbtErrorInfo};

pub const UBT_API_VERSION: u32 = 1;

pub const UBT_OK: i32 = 0;
pub const UBT_ERR_INVALID_ARG: i32 = -1;
pub const UBT_ERR_NULL_HANDLE: i32 = -2;
pub const UBT_ERR_BUFFER_TOO_SMALL: i32 = -3;
pub const UBT_ERR_OPEN: i32 = -4;
pub const UBT_ERR_PROTOCOL: i32 = -5;
pub const UBT_ERR_SESSION_INVALIDATED: i32 = -6;
pub const UBT_ERR_OPERATION: i32 = -7;
pub const UBT_ERR_UNSUPPORTED: i32 = -8;
pub const UBT_ERR_INTERNAL: i32 = -99;

pub struct ubt_device_t {
    inner: Mutex<Device>,
}

thread_local! {
    static LAST_ERROR: RefCell<UbtErrorInfo> = RefCell::new(UbtErrorInfo::default());
}

pub(crate) fn write_c_str(dst: &mut [u8], s: &str) {
    dst.fill(0);
    if dst.is_empty() {
        return;
    }
    let bytes = s.as_bytes();
    let max = dst.len() - 1;
    let mut n = bytes.len().min(max);
    // Avoid splitting a multi-byte UTF-8 sequence when truncating.
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    dst[..n].copy_from_slice(&bytes[..n]);
}

pub(crate) fn clear_last_error() {
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = UbtErrorInfo::default();
    });
}

pub(crate) fn fail_with(code: i32, msg: &str) -> i32 {
    let mut info = UbtErrorInfo {
        code,
        ..Default::default()
    };
    write_c_str(&mut info.message, msg);
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = info;
    });
    code
}

pub(crate) fn fail_device(err: DeviceError) -> i32 {
    let code = if err.session_invalidated {
        UBT_ERR_SESSION_INVALIDATED
    } else if err.status == Some(ControlStatus::Unsupported)
        || (err.status.is_none()
            && err.hpm_stat.is_none()
            && (err.message.contains("仅支持真实 USB")
                || err.message.contains("不支持")
                || err.message.contains("unsupported")))
    {
        UBT_ERR_UNSUPPORTED
    } else {
        UBT_ERR_OPERATION
    };
    let mut info = UbtErrorInfo {
        code,
        session_invalidated: u8::from(err.session_invalidated),
        result_unknown: u8::from(err.result_unknown),
        has_status: u8::from(err.status.is_some()),
        status: err.status.map_or(0, |s| s as u8),
        has_hpm_stat: u8::from(err.hpm_stat.is_some()),
        _reserved: [0; 3],
        hpm_stat: err.hpm_stat.unwrap_or(0),
        message: [0; 256],
    };
    write_c_str(&mut info.message, &err.message);
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = info;
    });
    code
}

pub(crate) fn guard_ffi(f: impl FnOnce() -> i32) -> i32 {
    clear_last_error();
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(rc) => rc,
        Err(_) => fail_with(UBT_ERR_INTERNAL, "internal panic across C FFI boundary"),
    }
}

pub(crate) unsafe fn lock_device<'a>(dev: *mut ubt_device_t) -> Result<MutexGuard<'a, Device>, i32> {
    if dev.is_null() {
        return Err(fail_with(UBT_ERR_NULL_HANDLE, "device handle is NULL"));
    }
    match (*dev).inner.lock() {
        Ok(guard) => Ok(guard),
        Err(_) => Err(fail_with(UBT_ERR_INTERNAL, "device mutex poisoned")),
    }
}

pub(crate) unsafe fn opt_write<T>(ptr: *mut T, value: T) {
    if !ptr.is_null() {
        *ptr = value;
    }
}

#[no_mangle]
pub extern "C" fn ubt_api_version() -> u32 {
    UBT_API_VERSION
}

#[no_mangle]
pub unsafe extern "C" fn ubt_last_error(out_info: *mut UbtErrorInfo) -> i32 {
    if out_info.is_null() {
        return UBT_ERR_INVALID_ARG;
    }
    LAST_ERROR.with(|slot| {
        *out_info = *slot.borrow();
    });
    UBT_OK
}

#[no_mangle]
pub extern "C" fn ubt_last_error_message() -> *const c_char {
    LAST_ERROR.with(|slot| slot.borrow().message.as_ptr() as *const c_char)
}

#[no_mangle]
pub unsafe extern "C" fn ubt_list_devices(
    out_list: *mut UbtDeviceInfo,
    max_count: u32,
    out_count: *mut u32,
) -> i32 {
    guard_ffi(|| {
        if out_count.is_null() || (max_count > 0 && out_list.is_null()) {
            return fail_with(UBT_ERR_INVALID_ARG, "invalid output arguments");
        }
        let devs = match list_devices() {
            Ok(d) => d,
            Err(e) => return fail_with(UBT_ERR_OPERATION, &e.to_string()),
        };
        *out_count = devs.len().min(u32::MAX as usize) as u32;
        let n = devs.len().min(max_count as usize);
        for (i, d) in devs.iter().take(n).enumerate() {
            let mut item = UbtDeviceInfo {
                serial: [0; 64],
                speed: [0; 32],
            };
            write_c_str(&mut item.serial, &d.serial);
            write_c_str(&mut item.speed, &d.speed);
            *out_list.add(i) = item;
        }
        UBT_OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_open_usb(
    serial_or_null: *const c_char,
    out_dev: *mut *mut ubt_device_t,
) -> i32 {
    guard_ffi(|| {
        if out_dev.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_dev is NULL");
        }
        *out_dev = std::ptr::null_mut();
        let serial = if serial_or_null.is_null() {
            None
        } else {
            match CStr::from_ptr(serial_or_null).to_str() {
                Ok("") => None,
                Ok(s) => Some(s),
                Err(_) => return fail_with(UBT_ERR_INVALID_ARG, "serial is not valid UTF-8"),
            }
        };
        match Device::open_usb(serial) {
            Ok(device) => {
                let boxed = Box::new(ubt_device_t {
                    inner: Mutex::new(device),
                });
                *out_dev = Box::into_raw(boxed);
                UBT_OK
            }
            Err(e) => fail_with(UBT_ERR_OPEN, &e.to_string()),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_open_offline(out_dev: *mut *mut ubt_device_t) -> i32 {
    guard_ffi(|| {
        if out_dev.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_dev is NULL");
        }
        let boxed = Box::new(ubt_device_t {
            inner: Mutex::new(Device::offline()),
        });
        *out_dev = Box::into_raw(boxed);
        UBT_OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_close(dev: *mut ubt_device_t) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !dev.is_null() {
            drop(Box::from_raw(dev));
        }
    }));
}

#[no_mangle]
pub unsafe extern "C" fn ubt_is_usable(dev: *mut ubt_device_t, out_usable: *mut u8) -> i32 {
    guard_ffi(|| {
        if out_usable.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_usable is NULL");
        }
        let guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        *out_usable = u8::from(guard.is_usable());
        UBT_OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_backend_kind(dev: *mut ubt_device_t, out_kind: *mut u8) -> i32 {
    guard_ffi(|| {
        if out_kind.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_kind is NULL");
        }
        let guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        *out_kind = match guard.backend() {
            BackendKind::Usb => 0,
            BackendKind::Offline => 1,
        };
        UBT_OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_ping(
    dev: *mut ubt_device_t,
    out_buf: *mut c_char,
    buf_cap: u32,
    out_len: *mut u32,
) -> i32 {
    guard_ffi(|| {
        if buf_cap > 0 && out_buf.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_buf is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        let line = match guard.ping_line() {
            Ok(s) => s,
            Err(e) => return fail_with(UBT_ERR_PROTOCOL, &e.to_string()),
        };
        let bytes = line.as_bytes();
        opt_write(out_len, bytes.len().min(u32::MAX as usize) as u32);
        if (buf_cap as usize) < bytes.len() + 1 {
            return fail_with(
                UBT_ERR_BUFFER_TOO_SMALL,
                "ping output buffer smaller than firmware string + NUL",
            );
        }
        let slice = std::slice::from_raw_parts_mut(out_buf as *mut u8, buf_cap as usize);
        slice[..bytes.len()].copy_from_slice(bytes);
        slice[bytes.len()] = 0;
        UBT_OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_get_capabilities(
    dev: *mut ubt_device_t,
    out_caps: *mut UbtCapabilities,
) -> i32 {
    guard_ffi(|| {
        if out_caps.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_caps is NULL");
        }
        let guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        let c = guard.capabilities();
        *out_caps = UbtCapabilities {
            has_extension_version: u8::from(c.extension_version.is_some()),
            extension_version: c.extension_version.unwrap_or(0),
            port_count: c.port_count,
            supports_custom_speed: u8::from(c.supports_custom_speed),
            supports_port_transfer: u8::from(c.supports_port_transfer),
            _reserved: [0; 3],
            max_transfer: c.max_transfer as u32,
            fixed_speed_hz: c.fixed_speed_hz,
            min_speed_hz: c.min_speed_hz,
            max_speed_hz: c.max_speed_hz,
        };
        UBT_OK
    })
}

#[cfg(test)]
mod tests {
    use std::mem::{align_of, size_of};
    use std::thread;

    use super::*;
    use crate::bus::*;
    use crate::i2c::*;
    use crate::types::*;

    #[test]
    fn repr_c_struct_layouts_match_header_contracts() {
        assert_eq!(size_of::<UbtErrorInfo>(), 272);
        assert_eq!(size_of::<UbtDeviceInfo>(), 96);
        assert_eq!(size_of::<UbtCapabilities>(), 24);
        assert_eq!(size_of::<UbtPortConfig>(), 16);
        assert_eq!(size_of::<UbtPortState>(), 40);
        assert_eq!(size_of::<UbtRecoveryResult>(), 8);
        assert_eq!(size_of::<UbtMultibusCaps>(), 32);
        assert_eq!(size_of::<UbtMultibusState>(), 44);
        assert_eq!(size_of::<UbtGpioCaps>(), 8);
        assert_eq!(size_of::<UbtGpioState>(), 24);
        assert_eq!(size_of::<UbtGpioConfig>(), 20);
        assert_eq!(size_of::<UbtUartCaps>(), 24);
        assert_eq!(size_of::<UbtUartOpenReq>(), 12);
        assert_eq!(size_of::<UbtUartOpened>(), 12);
        assert_eq!(size_of::<UbtUartStatus>(), 28);
        assert_eq!(size_of::<UbtUartWriteRes>(), 8);
        assert_eq!(align_of::<UbtPortState>(), 8);
    }

    #[test]
    fn offline_lifecycle_i2c_cas_and_errors() {
        unsafe {
            assert_eq!(ubt_api_version(), 1);
            let mut dev: *mut ubt_device_t = std::ptr::null_mut();
            assert_eq!(ubt_open_offline(&mut dev), UBT_OK);
            assert!(!dev.is_null());

            let mut usable = 0u8;
            assert_eq!(ubt_is_usable(dev, &mut usable), UBT_OK);
            assert_eq!(usable, 1);

            let mut kind = 0u8;
            assert_eq!(ubt_backend_kind(dev, &mut kind), UBT_OK);
            assert_eq!(kind, 1);

            let mut ping_buf = [0i8; 128];
            let mut ping_len = 0u32;
            assert_eq!(
                ubt_ping(dev, ping_buf.as_mut_ptr(), 128, &mut ping_len),
                UBT_OK
            );
            assert!(ping_len > 0);

            // Write 0x50 offset 0x04 with 3 bytes, then read back.
            let wdata = [0x04u8, 0x11, 0x22, 0x33];
            assert_eq!(
                ubt_i2c_transfer(
                    dev,
                    0,
                    0x50,
                    100_000,
                    wdata.as_ptr(),
                    wdata.len() as u32,
                    std::ptr::null_mut(),
                    0
                ),
                UBT_OK
            );
            let reg = [0x04u8];
            let mut rdata = [0u8; 3];
            assert_eq!(
                ubt_i2c_transfer(dev, 0, 0x50, 100_000, reg.as_ptr(), 1, rdata.as_mut_ptr(), 3),
                UBT_OK
            );
            assert_eq!(rdata, [0x11, 0x22, 0x33]);

            // Slave switch + table write CAS + conflict.
            let mut state = UbtPortState::default();
            assert_eq!(ubt_i2c_port_state(dev, 0, &mut state), UBT_OK);
            let mut cfg = state.config;
            cfg.role = 1;
            assert_eq!(
                ubt_i2c_configure_port(dev, 0, &cfg, 1, state.config_generation, &mut state),
                UBT_OK
            );
            assert_eq!(state.config_generation, 1);

            let tbl_w = [0xAAu8, 0xBB];
            let mut tbl_gen = 0u64;
            assert_eq!(
                ubt_i2c_table_write(dev, 0, 8, tbl_w.as_ptr(), 2, 1, 0, &mut tbl_gen),
                UBT_OK
            );
            assert_eq!(tbl_gen, 1);

            // Stale CAS generation must fail with Conflict & result_unknown=0.
            let stale = ubt_i2c_table_write(dev, 0, 8, tbl_w.as_ptr(), 2, 1, 0, &mut tbl_gen);
            assert_eq!(stale, UBT_ERR_OPERATION);
            let mut info = UbtErrorInfo::default();
            assert_eq!(ubt_last_error(&mut info), UBT_OK);
            assert_eq!(info.has_status, 1);
            assert_eq!(info.status, ControlStatus::Conflict as u8);
            assert_eq!(info.result_unknown, 0);
            assert_eq!(info.session_invalidated, 0);

            // Offline GPIO/UART/Frontend report UBT_ERR_UNSUPPORTED.
            let mut gpio_c = UbtGpioCaps::default();
            assert_eq!(ubt_gpio_caps(dev, &mut gpio_c), UBT_ERR_UNSUPPORTED);
            let mut uart_c = UbtUartCaps::default();
            assert_eq!(ubt_uart_caps(dev, &mut uart_c), UBT_ERR_UNSUPPORTED);
            let mut vref = 0u32;
            let mut valid = 0u8;
            assert_eq!(
                ubt_i2c_frontend_get(dev, 0, &mut vref, &mut valid),
                UBT_ERR_UNSUPPORTED
            );

            // Null handle check.
            assert_eq!(ubt_is_usable(std::ptr::null_mut(), &mut usable), UBT_ERR_NULL_HANDLE);

            ubt_close(dev);
            ubt_close(std::ptr::null_mut());
        }
    }

    #[test]
    fn handle_is_thread_safe_under_concurrent_calls() {
        unsafe {
            let mut dev: *mut ubt_device_t = std::ptr::null_mut();
            assert_eq!(ubt_open_offline(&mut dev), UBT_OK);
            let raw = dev as usize;
            let mut handles = Vec::new();
            for _ in 0..4 {
                handles.push(thread::spawn(move || {
                    let ptr = raw as *mut ubt_device_t;
                    for _ in 0..25 {
                        let mut st = UbtPortState::default();
                        assert_eq!(ubt_i2c_port_state(ptr, 0, &mut st), UBT_OK);
                        let mut addrs = [0u8; 16];
                        let mut n = 0u32;
                        assert_eq!(
                            ubt_i2c_scan(ptr, 0, addrs.as_mut_ptr(), 16, &mut n),
                            UBT_OK
                        );
                        assert_eq!(n, 1);
                        assert_eq!(addrs[0], 0x50);
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }
            ubt_close(dev);
        }
    }
}
