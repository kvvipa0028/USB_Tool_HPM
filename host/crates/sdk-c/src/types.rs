#[repr(C)]
#[derive(Clone, Copy)]
pub struct UbtErrorInfo {
    pub code: i32,
    pub session_invalidated: u8,
    pub result_unknown: u8,
    pub has_status: u8,
    pub status: u8,
    pub has_hpm_stat: u8,
    pub _reserved: [u8; 3],
    pub hpm_stat: u32,
    pub message: [u8; 256],
}

impl Default for UbtErrorInfo {
    fn default() -> Self {
        Self {
            code: 0,
            session_invalidated: 0,
            result_unknown: 0,
            has_status: 0,
            status: 0,
            has_hpm_stat: 0,
            _reserved: [0; 3],
            hpm_stat: 0,
            message: [0; 256],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UbtDeviceInfo {
    pub serial: [u8; 64],
    pub speed: [u8; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtCapabilities {
    pub has_extension_version: u8,
    pub extension_version: u8,
    pub port_count: u8,
    pub supports_custom_speed: u8,
    pub supports_port_transfer: u8,
    pub _reserved: [u8; 3],
    pub max_transfer: u32,
    pub fixed_speed_hz: u32,
    pub min_speed_hz: u32,
    pub max_speed_hz: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtPortConfig {
    pub role: u8,
    pub slave_address: u8,
    pub _reserved: [u8; 2],
    pub speed_hz: u32,
    pub stretch_timeout_us: u32,
    pub transaction_timeout_us: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtPortState {
    pub port: u8,
    pub activity: u8,
    pub _reserved: [u8; 2],
    pub calculated_speed_hz: u32,
    pub config: UbtPortConfig,
    pub config_generation: u64,
    pub table_generation: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtRecoveryResult {
    pub port: u8,
    pub clocks_sent: u8,
    pub initial_lines: u8,
    pub final_lines: u8,
    pub reason: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtMultibusCaps {
    pub version: u8,
    pub _reserved: [u8; 3],
    pub max_spi: u32,
    pub pwm_min_hz: u32,
    pub pwm_max_hz: u32,
    pub spi_min_hz: u32,
    pub spi_max_hz: u32,
    pub lease_ms: u32,
    pub capture_max_hz: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtMultibusState {
    pub pwm_enabled: u8,
    pub capture_enabled: u8,
    pub capture_status: u8,
    pub input_high: u8,
    pub requested_millihz: u32,
    pub period: u32,
    pub high: u32,
    pub clock_hz: u32,
    pub capture_period: u32,
    pub capture_high: u32,
    pub sequence: u32,
    pub age_ms: u32,
    pub lease_left_ms: u32,
    pub timeout_ms: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtGpioCaps {
    pub version: u8,
    pub pin_count: u8,
    pub supports_pull_up: u8,
    pub supports_pull_down: u8,
    pub valid_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtGpioState {
    pub version: u8,
    pub pin_count: u8,
    pub _reserved: [u8; 2],
    pub dir_mask: u32,
    pub out_mask: u32,
    pub in_mask: u32,
    pub pull_up_mask: u32,
    pub pull_down_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtGpioConfig {
    pub apply_mask: u32,
    pub dir_mask: u32,
    pub out_mask: u32,
    pub pull_up_mask: u32,
    pub pull_down_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtUartCaps {
    pub version: u8,
    pub port_count: u8,
    pub supports_7bit: u8,
    pub supports_8bit: u8,
    pub supports_parity: u8,
    pub supports_2stop: u8,
    pub supports_rts_cts: u8,
    pub _reserved: u8,
    pub max_tx_chunk: u16,
    pub max_rx_chunk: u16,
    pub min_baud: u32,
    pub max_baud: u32,
    pub rx_buf_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtUartOpenReq {
    pub channel: u8,
    pub data_bits: u8,
    pub parity: u8,
    pub stop_bits: u8,
    pub rts_cts: u8,
    pub _reserved: [u8; 3],
    pub baud: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtUartOpened {
    pub channel: u8,
    pub open: u8,
    pub _reserved: [u8; 2],
    pub actual_baud: u32,
    pub clock_hz: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtUartStatus {
    pub channel: u8,
    pub open: u8,
    pub data_bits: u8,
    pub parity: u8,
    pub stop_bits: u8,
    pub _reserved: [u8; 3],
    pub baud: u32,
    pub rx_available: u32,
    pub rx_dropped: u32,
    pub rx_errors: u32,
    pub tx_total: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UbtUartWriteRes {
    pub written: u32,
    pub rx_available: u32,
}
