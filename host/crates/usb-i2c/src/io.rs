//! Wire codec for GPIO (0x50..=0x53) and UART (0x58..=0x5E) commands.

use std::fmt;

use crate::proto::{Reply, Status, HDR};

pub const CMD_GPIO_CAPS: u8 = 0x50;
pub const CMD_GPIO_STATE: u8 = 0x51;
pub const CMD_GPIO_CONFIG: u8 = 0x52;
pub const CMD_GPIO_RESET: u8 = 0x53;

pub const CMD_UART_CAPS: u8 = 0x58;
pub const CMD_UART_OPEN: u8 = 0x59;
pub const CMD_UART_CLOSE: u8 = 0x5A;
pub const CMD_UART_STATUS: u8 = 0x5B;
pub const CMD_UART_WRITE: u8 = 0x5C;
pub const CMD_UART_READ: u8 = 0x5D;
pub const CMD_UART_CLEAR: u8 = 0x5E;

pub const GPIO_CAPS_LEN: usize = 16;
pub const GPIO_STATE_LEN: usize = 24;
pub const GPIO_CONFIG_LEN: usize = 20;

pub const UART_CAPS_LEN: usize = 24;
pub const UART_OPEN_REQ_LEN: usize = 12;
pub const UART_OPEN_RSP_LEN: usize = 16;
pub const UART_STATUS_LEN: usize = 28;
pub const UART_WRITE_RSP_LEN: usize = 8;
pub const UART_READ_HEAD: usize = 12;
pub const UART_MAX_CHUNK: usize = 1024;
pub const UART_MIN_BAUD: u32 = 1200;
pub const UART_MAX_BAUD: u32 = 2_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum IoStatus {
    Ok = 0,
    Nack = 1,
    Timeout = 2,
    BadRequest = 3,
    PeripheralError = 4,
    Busy = 5,
    Unsupported = 6,
    Conflict = 7,
    WrongRole = 8,
    ServiceDeadline = 9,
    NotOpen = 10,
}

impl IoStatus {
    pub fn from_wire(status: Status) -> Result<Self, String> {
        let raw = match status {
            Status::Ok => 0,
            Status::Nack => 1,
            Status::Timeout => 2,
            Status::BadRequest => 3,
            Status::I2cError => 4,
            Status::Unknown(v) => v,
        };
        Ok(match raw {
            0 => Self::Ok,
            1 => Self::Nack,
            2 => Self::Timeout,
            3 => Self::BadRequest,
            4 => Self::PeripheralError,
            5 => Self::Busy,
            6 => Self::Unsupported,
            7 => Self::Conflict,
            8 => Self::WrongRole,
            9 => Self::ServiceDeadline,
            10 => Self::NotOpen,
            _ => return Err(format!("IO 状态 {raw} 超出 0..=10")),
        })
    }

    pub fn rejected_before_execution(self) -> bool {
        matches!(
            self,
            Self::BadRequest
                | Self::Busy
                | Self::Unsupported
                | Self::Conflict
                | Self::WrongRole
                | Self::NotOpen
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "成功",
            Self::Nack => "无应答",
            Self::Timeout => "超时",
            Self::BadRequest => "参数错误",
            Self::PeripheralError => "外设错误",
            Self::Busy => "忙",
            Self::Unsupported => "不支持",
            Self::Conflict => "冲突",
            Self::WrongRole => "角色错误",
            Self::ServiceDeadline => "服务超时",
            Self::NotOpen => "未打开",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IoReplyError {
    pub status: IoStatus,
    pub hpm_stat: u32,
}

impl fmt::Display for IoReplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "IO 状态 {} ({})，hpm_stat {}",
            self.status as u8,
            self.status.label(),
            self.hpm_stat
        )
    }
}

impl std::error::Error for IoReplyError {}

impl IoReplyError {
    pub fn from_reply(reply: &Reply) -> Result<Option<Self>, String> {
        let status = IoStatus::from_wire(reply.status)?;
        if status == IoStatus::Ok {
            Ok(None)
        } else {
            Ok(Some(Self {
                status,
                hpm_stat: reply.hpm_stat,
            }))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpioPull {
    None,
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpioCaps {
    pub version: u8,
    pub pin_count: u8,
    pub supports_pull_up: bool,
    pub supports_pull_down: bool,
    pub valid_mask: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpioState {
    pub version: u8,
    pub pin_count: u8,
    pub dir_mask: u32,
    pub out_mask: u32,
    pub in_mask: u32,
    pub pull_up_mask: u32,
    pub pull_down_mask: u32,
}

impl GpioState {
    pub fn pull(&self, pin: usize) -> GpioPull {
        let bit = 1u32 << pin;
        if self.pull_up_mask & bit != 0 {
            GpioPull::Up
        } else if self.pull_down_mask & bit != 0 {
            GpioPull::Down
        } else {
            GpioPull::None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpioConfig {
    pub apply_mask: u32,
    pub dir_mask: u32,
    pub out_mask: u32,
    pub pull_up_mask: u32,
    pub pull_down_mask: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UartParity {
    None = 0,
    Odd = 1,
    Even = 2,
}

impl UartParity {
    pub fn from_u8(v: u8) -> Result<Self, String> {
        match v {
            0 => Ok(Self::None),
            1 => Ok(Self::Odd),
            2 => Ok(Self::Even),
            _ => Err(format!("未知 UART 校验位 {v}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UartCaps {
    pub version: u8,
    pub port_count: u8,
    pub supports_7bit: bool,
    pub supports_8bit: bool,
    pub supports_parity: bool,
    pub supports_2stop: bool,
    pub supports_rts_cts: bool,
    pub min_baud: u32,
    pub max_baud: u32,
    pub max_tx_chunk: u16,
    pub max_rx_chunk: u16,
    pub rx_buf_size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UartOpenRequest {
    pub channel: u8,
    pub data_bits: u8,
    pub parity: UartParity,
    pub stop_bits: u8,
    pub baud: u32,
    pub rts_cts: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UartOpened {
    pub channel: u8,
    pub open: bool,
    pub actual_baud: u32,
    pub clock_hz: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UartStatus {
    pub channel: u8,
    pub open: bool,
    pub data_bits: u8,
    pub parity: UartParity,
    pub stop_bits: u8,
    pub baud: u32,
    pub rx_available: u32,
    pub rx_dropped: u32,
    pub rx_errors: u32,
    pub tx_total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UartWriteResult {
    pub written: u32,
    pub rx_available: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UartReadResult {
    pub data: Vec<u8>,
    pub remaining: u16,
    pub rx_dropped: u32,
    pub rx_errors: u32,
}

fn header(cmd: u8, seq: u8, wlen: usize, rlen: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(HDR + wlen);
    v.extend_from_slice(&[cmd, seq, 0, 0]);
    v.extend_from_slice(&(wlen as u16).to_le_bytes());
    v.extend_from_slice(&(rlen as u16).to_le_bytes());
    v
}

pub fn reply_max(data_len: usize) -> usize {
    HDR + data_len + usize::from((HDR + data_len).is_multiple_of(64))
}

fn slice_padded(reply: &Reply, expected_len: usize) -> Result<&[u8], String> {
    let padded = (HDR + expected_len).is_multiple_of(64);
    if reply.status != Status::Ok
        || reply.hpm_stat != 0
        || reply.data.len() != expected_len + usize::from(padded)
        || (padded && reply.data[expected_len] != 0)
    {
        return Err("无效的 IO 回复长度、状态或填充".into());
    }
    Ok(&reply.data[..expected_len])
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

pub fn encode_gpio_caps(seq: u8) -> (Vec<u8>, usize) {
    (
        header(CMD_GPIO_CAPS, seq, 0, GPIO_CAPS_LEN),
        reply_max(GPIO_CAPS_LEN),
    )
}

pub fn decode_gpio_caps(reply: &Reply) -> Result<GpioCaps, String> {
    let b = slice_padded(reply, GPIO_CAPS_LEN)?;
    if b[0] != 1 || b[1] == 0 || b[1] > 32 || b[3] != 0 {
        return Err("无效的 GPIO 能力报文".into());
    }
    let valid_mask = u32_at(b, 4);
    if valid_mask == 0 {
        return Err("GPIO valid_mask 为 0".into());
    }
    Ok(GpioCaps {
        version: b[0],
        pin_count: b[1],
        supports_pull_up: b[2] & 1 != 0,
        supports_pull_down: b[2] & 2 != 0,
        valid_mask,
    })
}

pub fn encode_gpio_state(seq: u8) -> (Vec<u8>, usize) {
    (
        header(CMD_GPIO_STATE, seq, 0, GPIO_STATE_LEN),
        reply_max(GPIO_STATE_LEN),
    )
}

pub fn encode_gpio_reset(seq: u8) -> (Vec<u8>, usize) {
    (
        header(CMD_GPIO_RESET, seq, 0, GPIO_STATE_LEN),
        reply_max(GPIO_STATE_LEN),
    )
}

pub fn encode_gpio_config(
    seq: u8,
    valid_mask: u32,
    cfg: &GpioConfig,
) -> Result<(Vec<u8>, usize), String> {
    if cfg.apply_mask == 0 {
        return Err("GPIO apply_mask 不能为空".into());
    }
    let all = cfg.apply_mask | cfg.dir_mask | cfg.out_mask | cfg.pull_up_mask | cfg.pull_down_mask;
    if all & !valid_mask != 0 {
        return Err("GPIO 引脚掩码超出设备支持范围".into());
    }
    if (cfg.pull_up_mask & cfg.pull_down_mask & cfg.apply_mask) != 0 {
        return Err("同一引脚不能同时启用上拉和下拉".into());
    }
    let mut v = header(CMD_GPIO_CONFIG, seq, GPIO_CONFIG_LEN, GPIO_STATE_LEN);
    v.extend_from_slice(&cfg.apply_mask.to_le_bytes());
    v.extend_from_slice(&cfg.dir_mask.to_le_bytes());
    v.extend_from_slice(&cfg.out_mask.to_le_bytes());
    v.extend_from_slice(&cfg.pull_up_mask.to_le_bytes());
    v.extend_from_slice(&cfg.pull_down_mask.to_le_bytes());
    Ok((v, reply_max(GPIO_STATE_LEN)))
}

pub fn decode_gpio_state(reply: &Reply) -> Result<GpioState, String> {
    let b = slice_padded(reply, GPIO_STATE_LEN)?;
    if b[0] != 1 || b[1] == 0 || b[1] > 32 || b[2] != 0 || b[3] != 0 {
        return Err("无效的 GPIO 状态报文".into());
    }
    Ok(GpioState {
        version: b[0],
        pin_count: b[1],
        dir_mask: u32_at(b, 4),
        out_mask: u32_at(b, 8),
        in_mask: u32_at(b, 12),
        pull_up_mask: u32_at(b, 16),
        pull_down_mask: u32_at(b, 20),
    })
}

pub fn encode_uart_caps(seq: u8) -> (Vec<u8>, usize) {
    (
        header(CMD_UART_CAPS, seq, 0, UART_CAPS_LEN),
        reply_max(UART_CAPS_LEN),
    )
}

pub fn decode_uart_caps(reply: &Reply) -> Result<UartCaps, String> {
    let b = slice_padded(reply, UART_CAPS_LEN)?;
    if b[0] != 1 || b[1] == 0 || b[3] != 0 {
        return Err("无效的 UART 能力报文".into());
    }
    let min_baud = u32_at(b, 4);
    let max_baud = u32_at(b, 8);
    let max_tx_chunk = u16_at(b, 12);
    let max_rx_chunk = u16_at(b, 14);
    let rx_buf_size = u32_at(b, 16);
    if min_baud == 0
        || max_baud < min_baud
        || max_tx_chunk == 0
        || max_rx_chunk == 0
        || rx_buf_size == 0
    {
        return Err("UART 能力范围非法".into());
    }
    Ok(UartCaps {
        version: b[0],
        port_count: b[1],
        supports_7bit: b[2] & 1 != 0,
        supports_8bit: b[2] & 2 != 0,
        supports_parity: b[2] & 4 != 0,
        supports_2stop: b[2] & 8 != 0,
        supports_rts_cts: b[2] & 16 != 0,
        min_baud,
        max_baud,
        max_tx_chunk,
        max_rx_chunk,
        rx_buf_size,
    })
}

pub fn encode_uart_open(seq: u8, req: &UartOpenRequest) -> Result<(Vec<u8>, usize), String> {
    if req.channel != 0 {
        return Err("仅支持 UART 通道 0".into());
    }
    if req.data_bits != 7 && req.data_bits != 8 {
        return Err("UART 数据位仅支持 7 或 8".into());
    }
    if req.stop_bits != 1 && req.stop_bits != 2 {
        return Err("UART 停止位仅支持 1 或 2".into());
    }
    if req.baud < UART_MIN_BAUD || req.baud > UART_MAX_BAUD {
        return Err(format!("UART 波特率范围 {UART_MIN_BAUD}..={UART_MAX_BAUD}"));
    }
    if req.rts_cts {
        return Err("当前固件不支持 RTS/CTS 硬件流控".into());
    }
    let mut v = header(CMD_UART_OPEN, seq, UART_OPEN_REQ_LEN, UART_OPEN_RSP_LEN);
    v.push(req.channel);
    v.push(req.data_bits);
    v.push(req.parity as u8);
    v.push(req.stop_bits);
    v.extend_from_slice(&req.baud.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    Ok((v, reply_max(UART_OPEN_RSP_LEN)))
}

pub fn decode_uart_opened(reply: &Reply) -> Result<UartOpened, String> {
    let b = slice_padded(reply, UART_OPEN_RSP_LEN)?;
    if b[0] != 0 || b[1] != 1 || b[2] != 0 || b[3] != 0 {
        return Err("无效的 UART_OPEN 回复".into());
    }
    Ok(UartOpened {
        channel: b[0],
        open: b[1] != 0,
        actual_baud: u32_at(b, 4),
        clock_hz: u32_at(b, 8),
    })
}

pub fn encode_uart_close(seq: u8, channel: u8) -> Result<(Vec<u8>, usize), String> {
    if channel != 0 {
        return Err("仅支持 UART 通道 0".into());
    }
    let mut v = header(CMD_UART_CLOSE, seq, 4, 0);
    v.extend_from_slice(&[channel, 0, 0, 0]);
    Ok((v, reply_max(0)))
}

pub fn encode_uart_status(seq: u8, channel: u8) -> Result<(Vec<u8>, usize), String> {
    if channel != 0 {
        return Err("仅支持 UART 通道 0".into());
    }
    let mut v = header(CMD_UART_STATUS, seq, 4, UART_STATUS_LEN);
    v.extend_from_slice(&[channel, 0, 0, 0]);
    Ok((v, reply_max(UART_STATUS_LEN)))
}

pub fn decode_uart_status(reply: &Reply) -> Result<UartStatus, String> {
    let b = slice_padded(reply, UART_STATUS_LEN)?;
    if b[0] != 0 || b[1] > 1 || (b[2] != 7 && b[2] != 8) || (b[4] != 1 && b[4] != 2) {
        return Err("无效的 UART 状态报文".into());
    }
    Ok(UartStatus {
        channel: b[0],
        open: b[1] != 0,
        data_bits: b[2],
        parity: UartParity::from_u8(b[3])?,
        stop_bits: b[4],
        baud: u32_at(b, 8),
        rx_available: u32_at(b, 12),
        rx_dropped: u32_at(b, 16),
        rx_errors: u32_at(b, 20),
        tx_total: u32_at(b, 24),
    })
}

pub fn encode_uart_write(seq: u8, channel: u8, data: &[u8]) -> Result<(Vec<u8>, usize), String> {
    if channel != 0 {
        return Err("仅支持 UART 通道 0".into());
    }
    if data.is_empty() || data.len() > UART_MAX_CHUNK {
        return Err(format!("UART 单次发送长度为 1..={UART_MAX_CHUNK} 字节"));
    }
    let mut v = header(CMD_UART_WRITE, seq, 4 + data.len(), UART_WRITE_RSP_LEN);
    v.push(channel);
    v.push(0);
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    Ok((v, reply_max(UART_WRITE_RSP_LEN)))
}

pub fn decode_uart_write(reply: &Reply) -> Result<UartWriteResult, String> {
    let b = slice_padded(reply, UART_WRITE_RSP_LEN)?;
    Ok(UartWriteResult {
        written: u32_at(b, 0),
        rx_available: u32_at(b, 4),
    })
}

pub fn encode_uart_read(seq: u8, channel: u8, max_len: u16) -> Result<(Vec<u8>, usize), String> {
    if channel != 0 {
        return Err("仅支持 UART 通道 0".into());
    }
    if max_len == 0 || usize::from(max_len) > UART_MAX_CHUNK {
        return Err(format!("UART 单次读取上限为 1..={UART_MAX_CHUNK} 字节"));
    }
    let mut v = header(CMD_UART_READ, seq, 4, UART_READ_HEAD + usize::from(max_len));
    v.push(channel);
    v.push(0);
    v.extend_from_slice(&max_len.to_le_bytes());
    Ok((v, reply_max(UART_READ_HEAD + usize::from(max_len))))
}

pub fn decode_uart_read(reply: &Reply, max_len: u16) -> Result<UartReadResult, String> {
    if reply.status != Status::Ok || reply.hpm_stat != 0 || reply.data.len() < UART_READ_HEAD {
        return Err("无效的 UART_READ 回复".into());
    }
    let count = usize::from(u16_at(&reply.data, 0));
    if count > usize::from(max_len) {
        return Err("UART_READ 返回长度超出请求上限".into());
    }
    let raw_len = UART_READ_HEAD + count;
    let padded = (HDR + raw_len).is_multiple_of(64);
    if reply.data.len() != raw_len + usize::from(padded) || (padded && reply.data[raw_len] != 0) {
        return Err("UART_READ 长度或 64 B 填充错误".into());
    }
    Ok(UartReadResult {
        data: reply.data[UART_READ_HEAD..raw_len].to_vec(),
        remaining: u16_at(&reply.data, 2),
        rx_dropped: u32_at(&reply.data, 4),
        rx_errors: u32_at(&reply.data, 8),
        })
}

pub fn encode_uart_clear(seq: u8, channel: u8) -> Result<(Vec<u8>, usize), String> {
    if channel != 0 {
        return Err("仅支持 UART 通道 0".into());
    }
    let mut v = header(CMD_UART_CLEAR, seq, 4, 0);
    v.extend_from_slice(&[channel, 0, 0, 0]);
    Ok((v, reply_max(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpio_codec_and_validation() {
        assert!(encode_gpio_config(
            1,
            0xFF,
            &GpioConfig {
                apply_mask: 0,
                dir_mask: 0,
                out_mask: 0,
                pull_up_mask: 0,
                pull_down_mask: 0
            }
        )
        .is_err());
        assert!(encode_gpio_config(
            1,
            0xFF,
            &GpioConfig {
                apply_mask: 0x100,
                dir_mask: 0,
                out_mask: 0,
                pull_up_mask: 0,
                pull_down_mask: 0
            }
        )
        .is_err());
        assert!(encode_gpio_config(
            1,
            0xFF,
            &GpioConfig {
                apply_mask: 0x01,
                dir_mask: 0,
                out_mask: 0,
                pull_up_mask: 0x01,
                pull_down_mask: 0x01
            }
        )
        .is_err());
        let (req, rmax) = encode_gpio_config(
            7,
            0xFF,
            &GpioConfig {
                apply_mask: 0x0F,
                dir_mask: 0x05,
                out_mask: 0x04,
                pull_up_mask: 0x02,
                pull_down_mask: 0x08,
            },
        )
        .unwrap();
        assert_eq!(req.len(), 28);
        assert_eq!(rmax, 32);
    }

    #[test]
    fn uart_read_64b_padding_boundary() {
        let mut data44 = Vec::new();
        data44.extend_from_slice(&44u16.to_le_bytes());
        data44.extend_from_slice(&0u16.to_le_bytes());
        data44.extend_from_slice(&0u32.to_le_bytes());
        data44.extend_from_slice(&0u32.to_le_bytes());
        data44.extend(0u8..44u8);
        // Missing pad byte must fail.
        assert!(decode_uart_read(
            &Reply {
                status: Status::Ok,
                hpm_stat: 0,
                data: data44.clone(),
            },
            1024
        )
        .is_err());
        // Nonzero pad byte must fail.
        let mut bad_pad = data44.clone();
        bad_pad.push(1);
        assert!(decode_uart_read(
            &Reply {
                status: Status::Ok,
                hpm_stat: 0,
                data: bad_pad,
            },
            1024
        )
        .is_err());
        // Valid 0 pad byte passes.
        let mut good = data44;
        good.push(0);
        let res = decode_uart_read(
            &Reply {
                status: Status::Ok,
                hpm_stat: 0,
                data: good,
            },
            1024,
        )
        .unwrap();
        assert_eq!(res.data.len(), 44);
        assert_eq!(res.data[43], 43);

        // 1004 bytes -> 8 + 12 + 1004 = 1024 (multiple of 64) requires reply_max >= 1025.
        let (_, rmax) = encode_uart_read(1, 0, 1004).unwrap();
        assert_eq!(rmax, 1025);
    }
}
