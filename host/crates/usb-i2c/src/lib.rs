//! Client for the usb_i2c bridge firmware
//! (VID:PID 1209:0001, product "usb_i2c", bulk OUT 0x01, bulk IN 0x81).

pub mod ads1x1x;
/// Historical module path; new callers should use `ads1x1x`.
pub use ads1x1x as ads1115;
pub mod boot;
pub mod bridge;
pub mod control;
pub mod device;
pub mod ed25519;
pub mod eeprom;
pub mod flash;
pub mod i2c_int;
pub mod io;
pub mod multibus;
pub mod proto;
pub mod sequence;
pub mod touch;
