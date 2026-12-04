use usb_i2c::control::{PortActivity, PortConfig, PortRole, PortState};
use usb_i2c::proto::TransferRequest;

use crate::types::{UbtPortConfig, UbtPortState, UbtRecoveryResult};
use crate::{
    fail_device, fail_with, guard_ffi, lock_device, opt_write, ubt_device_t,
    UBT_ERR_BUFFER_TOO_SMALL, UBT_ERR_INVALID_ARG, UBT_OK,
};

fn convert_state(s: &PortState) -> UbtPortState {
    UbtPortState {
        port: s.port,
        activity: s.activity as u8,
        _reserved: [0; 2],
        calculated_speed_hz: s.calculated_speed_hz,
        config: UbtPortConfig {
            role: s.config.role as u8,
            slave_address: s.config.slave_address,
            _reserved: [0; 2],
            speed_hz: s.config.speed_hz,
            stretch_timeout_us: s.config.stretch_timeout_us,
            transaction_timeout_us: s.config.transaction_timeout_us,
        },
        config_generation: s.config_generation,
        table_generation: s.table_generation,
    }
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_transfer(
    dev: *mut ubt_device_t,
    port: u8,
    addr: u8,
    speed_hz: u32,
    wdata: *const u8,
    wlen: u32,
    rdata: *mut u8,
    rlen: u32,
) -> i32 {
    guard_ffi(|| {
        if (wlen > 0 && wdata.is_null()) || (rlen > 0 && rdata.is_null()) {
            return fail_with(UBT_ERR_INVALID_ARG, "null I2C buffer with non-zero length");
        }
        let wslice = if wlen == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(wdata, wlen as usize).to_vec()
        };
        let req = TransferRequest {
            port,
            addr,
            wdata: wslice,
            rlen: rlen as usize,
            speed_hz,
        };
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.i2c(&req) {
            Ok(data) => {
                if data.len() != rlen as usize {
                    return fail_with(UBT_ERR_INVALID_ARG, "unexpected I2C read byte count");
                }
                if rlen > 0 {
                    std::slice::from_raw_parts_mut(rdata, rlen as usize).copy_from_slice(&data);
                }
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_port_state(
    dev: *mut ubt_device_t,
    port: u8,
    out_state: *mut UbtPortState,
) -> i32 {
    guard_ffi(|| {
        if out_state.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_state is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.port_state(port) {
            Ok(s) => {
                *out_state = convert_state(&s);
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_configure_port(
    dev: *mut ubt_device_t,
    port: u8,
    config: *const UbtPortConfig,
    use_cas: u8,
    expected_generation: u64,
    out_state: *mut UbtPortState,
) -> i32 {
    guard_ffi(|| {
        if config.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "config is NULL");
        }
        let raw = &*config;
        let role = match PortRole::try_from(raw.role) {
            Ok(r) => r,
            Err(e) => return fail_with(UBT_ERR_INVALID_ARG, &e),
        };
        let cfg = PortConfig {
            role,
            slave_address: raw.slave_address,
            speed_hz: raw.speed_hz,
            stretch_timeout_us: raw.stretch_timeout_us,
            transaction_timeout_us: raw.transaction_timeout_us,
        };
        let expected = (use_cas != 0).then_some(expected_generation);
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.configure_port(port, &cfg, expected) {
            Ok(s) => {
                opt_write(out_state, convert_state(&s));
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_table_read(
    dev: *mut ubt_device_t,
    port: u8,
    offset: u16,
    len: u16,
    out_data: *mut u8,
    out_generation: *mut u64,
) -> i32 {
    guard_ffi(|| {
        if len > 0 && out_data.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_data is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.table_read(port, offset, len) {
            Ok(snap) => {
                if snap.data.len() != usize::from(len) {
                    return fail_with(UBT_ERR_INVALID_ARG, "unexpected slave table length");
                }
                if len > 0 {
                    std::slice::from_raw_parts_mut(out_data, usize::from(len))
                        .copy_from_slice(&snap.data);
                }
                opt_write(out_generation, snap.generation);
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_table_write(
    dev: *mut ubt_device_t,
    port: u8,
    offset: u16,
    data: *const u8,
    len: u16,
    use_cas: u8,
    expected_generation: u64,
    out_generation: *mut u64,
) -> i32 {
    guard_ffi(|| {
        if len > 0 && data.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "data is NULL");
        }
        let slice = if len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(data, usize::from(len))
        };
        let expected = (use_cas != 0).then_some(expected_generation);
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.table_write(port, offset, slice, expected) {
            Ok(commit) => {
                opt_write(out_generation, commit.generation);
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_probe(
    dev: *mut ubt_device_t,
    port: u8,
    addr: u8,
    out_found: *mut u8,
) -> i32 {
    guard_ffi(|| {
        if out_found.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_found is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.probe(port, addr) {
            Ok(found) => {
                *out_found = u8::from(found);
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_scan(
    dev: *mut ubt_device_t,
    port: u8,
    out_addrs: *mut u8,
    max_addrs: u32,
    out_count: *mut u32,
) -> i32 {
    guard_ffi(|| {
        if out_count.is_null() || (max_addrs > 0 && out_addrs.is_null()) {
            return fail_with(UBT_ERR_INVALID_ARG, "invalid scan output arguments");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        let res = match guard.scan(port, || false) {
            Ok(r) => r,
            Err(e) => return fail_device(e),
        };
        if let Some(err) = res.error {
            return fail_device(err);
        }
        *out_count = res.addresses.len().min(u32::MAX as usize) as u32;
        if res.addresses.len() > max_addrs as usize {
            return fail_with(
                UBT_ERR_BUFFER_TOO_SMALL,
                "scan result count exceeds out_addrs capacity",
            );
        }
        if !res.addresses.is_empty() {
            std::slice::from_raw_parts_mut(out_addrs, res.addresses.len())
                .copy_from_slice(&res.addresses);
        }
        UBT_OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_recover(
    dev: *mut ubt_device_t,
    port: u8,
    out_res: *mut UbtRecoveryResult,
) -> i32 {
    guard_ffi(|| {
        if out_res.is_null() {
            return fail_with(UBT_ERR_INVALID_ARG, "out_res is NULL");
        }
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.recover(port) {
            Ok(r) => {
                *out_res = UbtRecoveryResult {
                    port: r.port,
                    clocks_sent: r.clocks_sent,
                    initial_lines: r.initial_lines,
                    final_lines: r.final_lines,
                    reason: r.reason,
                };
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn ubt_i2c_frontend_get(
    dev: *mut ubt_device_t,
    port: u8,
    out_vref_mv: *mut u32,
    out_valid: *mut u8,
) -> i32 {
    guard_ffi(|| {
        let mut guard = match lock_device(dev) {
            Ok(g) => g,
            Err(rc) => return rc,
        };
        match guard.frontend_get(port) {
            Ok(st) => {
                opt_write(out_valid, u8::from(st.measured_vref_mv.is_some()));
                opt_write(out_vref_mv, st.measured_vref_mv.unwrap_or(0));
                UBT_OK
            }
            Err(e) => fail_device(e),
        }
    })
}

#[allow(dead_code)]
fn _keep_enum_check(a: PortActivity) -> u8 {
    a as u8
}
