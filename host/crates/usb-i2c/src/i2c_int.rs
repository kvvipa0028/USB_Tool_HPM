//! Wire codec for dedicated I2C INT edge-triggered auto-read commands (0x1B..=0x1F).

use crate::proto::{Reply, Status, HDR};

pub const CMD_I2C_INT_CAPS: u8 = 0x1B;
pub const CMD_I2C_INT_CONFIG: u8 = 0x1C;
pub const CMD_I2C_INT_STATUS: u8 = 0x1D;
pub const CMD_I2C_INT_READ: u8 = 0x1E;
pub const CMD_I2C_INT_CLEAR: u8 = 0x1F;

pub const I2C_INT_CAPS_LEN: usize = 24;
pub const I2C_INT_CONFIG_HEAD: usize = 24;
pub const I2C_INT_STATUS_LEN: usize = 32;
pub const I2C_INT_READ_HEAD: usize = 16;
pub const I2C_INT_REC_HDR: usize = 20;

pub const I2C_INT_MAX_WRITE: usize = 16;
pub const I2C_INT_MAX_POST_WRITE: usize = 16;
pub const I2C_INT_MAX_READ: usize = 256;
pub const I2C_INT_READ_MAX_BYTES: u16 = 4096;
pub const I2C_INT_MAX_INTERVAL_US: u32 = 10_000_000;

pub const CFG_FLAG_INITIAL_READ: u16 = 1 << 0;
pub const CFG_FLAG_CLEAR_ON_ARM: u16 = 1 << 1;

pub const REC_FLAG_RISING: u8 = 1 << 0;
pub const REC_FLAG_INITIAL: u8 = 1 << 1;
pub const REC_FLAG_POST_ERR: u8 = 1 << 2;
pub const REC_FLAG_COALESCED: u8 = 1 << 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum IntEdge {
    None = 0,
    Falling = 1,
    Rising = 2,
    Both = 3,
}

impl IntEdge {
    pub fn from_u8(v: u8) -> Result<Self, String> {
        match v {
            0 => Ok(Self::None),
            1 => Ok(Self::Falling),
            2 => Ok(Self::Rising),
            3 => Ok(Self::Both),
            _ => Err(format!("未知 I2C INT 触发方式 {v}")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Falling => "falling",
            Self::Rising => "rising",
            Self::Both => "both",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum IntPull {
    None = 0,
    Up = 1,
    Down = 2,
}

impl IntPull {
    pub fn from_u8(v: u8) -> Result<Self, String> {
        match v {
            0 => Ok(Self::None),
            1 => Ok(Self::Up),
            2 => Ok(Self::Down),
            _ => Err(format!("未知 I2C INT 上拉配置 {v}")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I2cIntCaps {
    pub version: u8,
    pub port_count: u8,
    pub edge_mask: u8,
    pub pull_mask: u8,
    pub flags: u8,
    pub max_write_len: u8,
    pub max_post_write_len: u8,
    pub max_read_len: u16,
    pub ring_bytes: u16,
    pub min_speed_hz: u32,
    pub max_speed_hz: u32,
    pub pin_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I2cIntConfig {
    pub enable: bool,
    pub edge: IntEdge,
    pub pull: IntPull,
    pub slave_addr: u8,
    pub write_data: Vec<u8>,
    pub post_write_data: Vec<u8>,
    pub read_len: u16,
    pub initial_read: bool,
    pub clear_on_arm: bool,
    pub speed_hz: u32,
    pub min_interval_us: u32,
}

impl I2cIntConfig {
    pub fn disarm() -> Self {
        Self {
            enable: false,
            edge: IntEdge::None,
            pull: IntPull::None,
            slave_addr: 0,
            write_data: Vec::new(),
            post_write_data: Vec::new(),
            read_len: 0,
            initial_read: false,
            clear_on_arm: false,
            speed_hz: 0,
            min_interval_us: 0,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.write_data.len() > I2C_INT_MAX_WRITE {
            return Err(format!("写寄存器字节不能超过 {I2C_INT_MAX_WRITE} 字节"));
        }
        if self.post_write_data.len() > I2C_INT_MAX_POST_WRITE {
            return Err(format!(
                "读后清标志字节不能超过 {I2C_INT_MAX_POST_WRITE} 字节"
            ));
        }
        if usize::from(self.read_len) > I2C_INT_MAX_READ {
            return Err(format!("读取长度不能超过 {I2C_INT_MAX_READ} 字节"));
        }
        if self.min_interval_us > I2C_INT_MAX_INTERVAL_US {
            return Err(format!("最小触发间隔不能超过 {I2C_INT_MAX_INTERVAL_US} us"));
        }
        if self.enable {
            if self.edge == IntEdge::None {
                return Err("启用检测时必须选择触发边沿 (falling/rising/both)".into());
            }
            if !(0x08..=0x77).contains(&self.slave_addr) {
                return Err(format!(
                    "I2C 从机地址 0x{:02x} 超出 0x08..=0x77",
                    self.slave_addr
                ));
            }
            if self.read_len == 0 {
                return Err("读取长度必须在 1..=256 之间".into());
            }
            if !(10_000..=1_000_000).contains(&self.speed_hz) {
                return Err(format!(
                    "I2C 速率 {} Hz 超出 10000..=1000000",
                    self.speed_hz
                ));
            }
        } else {
            if !self.write_data.is_empty() || !self.post_write_data.is_empty() {
                return Err("停止检测配置不能附带写数据".into());
            }
            if self.slave_addr != 0 && !(0x08..=0x77).contains(&self.slave_addr) {
                return Err(format!(
                    "I2C 从机地址 0x{:02x} 超出 0x08..=0x77",
                    self.slave_addr
                ));
            }
            if self.speed_hz != 0 && !(10_000..=1_000_000).contains(&self.speed_hz) {
                return Err(format!(
                    "I2C 速率 {} Hz 超出 10000..=1000000",
                    self.speed_hz
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I2cIntStatus {
    pub version: u8,
    pub port: u8,
    pub armed: bool,
    pub pin_level: bool,
    pub edge: IntEdge,
    pub pull: IntPull,
    pub slave_addr: u8,
    pub last_status: u8,
    pub irq_count: u32,
    pub completed_count: u32,
    pub error_count: u32,
    pub dropped_count: u32,
    pub queued_records: u16,
    pub queued_bytes: u16,
    pub last_hpm_stat: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I2cIntRecord {
    pub seq: u32,
    pub timestamp_us: u64,
    pub status: u8,
    pub trigger_flags: u8,
    pub hpm_stat: u32,
    pub data: Vec<u8>,
}

impl I2cIntRecord {
    pub fn is_ok(&self) -> bool {
        self.status == 0
    }

    pub fn is_rising(&self) -> bool {
        self.trigger_flags & REC_FLAG_RISING != 0
    }

    pub fn is_initial(&self) -> bool {
        self.trigger_flags & REC_FLAG_INITIAL != 0
    }

    pub fn post_write_failed(&self) -> bool {
        self.trigger_flags & REC_FLAG_POST_ERR != 0
    }

    pub fn coalesced(&self) -> bool {
        self.trigger_flags & REC_FLAG_COALESCED != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I2cIntReadResult {
    pub records: Vec<I2cIntRecord>,
    pub remaining_records: u16,
    pub payload_bytes: u16,
    pub armed: bool,
    pub pin_level: bool,
    pub irq_count: u32,
    pub dropped_count: u32,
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
        return Err("无效的 I2C INT 回复长度、状态或填充".into());
    }
    Ok(&reply.data[..expected_len])
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes([
        b[i],
        b[i + 1],
        b[i + 2],
        b[i + 3],
        b[i + 4],
        b[i + 5],
        b[i + 6],
        b[i + 7],
    ])
}

pub fn encode_caps(seq: u8) -> (Vec<u8>, usize) {
    (
        header(CMD_I2C_INT_CAPS, seq, 0, I2C_INT_CAPS_LEN),
        reply_max(I2C_INT_CAPS_LEN),
    )
}

pub fn decode_caps(reply: &Reply) -> Result<I2cIntCaps, String> {
    let b = slice_padded(reply, I2C_INT_CAPS_LEN)?;
    if b[0] != 1 || b[1] == 0 || b[7] != 0 {
        return Err("无效的 I2C INT 能力报文".into());
    }
    let max_read_len = u16_at(b, 8);
    let ring_bytes = u16_at(b, 10);
    let min_speed_hz = u32_at(b, 12);
    let max_speed_hz = u32_at(b, 16);
    if max_read_len == 0 || ring_bytes == 0 || min_speed_hz == 0 || max_speed_hz < min_speed_hz {
        return Err("I2C INT 能力范围非法".into());
    }
    let raw_pin = &b[20..24];
    let end = raw_pin.iter().position(|&c| c == 0).unwrap_or(raw_pin.len());
    let pin_name = String::from_utf8_lossy(&raw_pin[..end]).into_owned();
    Ok(I2cIntCaps {
        version: b[0],
        port_count: b[1],
        edge_mask: b[2],
        pull_mask: b[3],
        flags: b[4],
        max_write_len: b[5],
        max_post_write_len: b[6],
        max_read_len,
        ring_bytes,
        min_speed_hz,
        max_speed_hz,
        pin_name,
    })
}

pub fn encode_config(seq: u8, cfg: &I2cIntConfig) -> Result<(Vec<u8>, usize), String> {
    cfg.validate()?;
    let wlen = I2C_INT_CONFIG_HEAD + cfg.write_data.len() + cfg.post_write_data.len();
    let mut v = header(CMD_I2C_INT_CONFIG, seq, wlen, I2C_INT_STATUS_LEN);
    let mut flags = 0u16;
    if cfg.initial_read {
        flags |= CFG_FLAG_INITIAL_READ;
    }
    if cfg.clear_on_arm {
        flags |= CFG_FLAG_CLEAR_ON_ARM;
    }
    v.push(1);
    v.push(0);
    v.push(u8::from(cfg.enable));
    v.push(cfg.edge as u8);
    v.push(cfg.pull as u8);
    v.push(cfg.slave_addr);
    v.push(cfg.write_data.len() as u8);
    v.push(cfg.post_write_data.len() as u8);
    v.extend_from_slice(&cfg.read_len.to_le_bytes());
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(&cfg.speed_hz.to_le_bytes());
    v.extend_from_slice(&cfg.min_interval_us.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&cfg.write_data);
    v.extend_from_slice(&cfg.post_write_data);
    Ok((v, reply_max(I2C_INT_STATUS_LEN)))
}

pub fn decode_status(reply: &Reply) -> Result<I2cIntStatus, String> {
    let b = slice_padded(reply, I2C_INT_STATUS_LEN)?;
    if b[0] != 1 || b[1] != 0 || b[2] > 1 || b[3] > 1 {
        return Err("无效的 I2C INT 状态报文".into());
    }
    Ok(I2cIntStatus {
        version: b[0],
        port: b[1],
        armed: b[2] != 0,
        pin_level: b[3] != 0,
        edge: IntEdge::from_u8(b[4])?,
        pull: IntPull::from_u8(b[5])?,
        slave_addr: b[6],
        last_status: b[7],
        irq_count: u32_at(b, 8),
        completed_count: u32_at(b, 12),
        error_count: u32_at(b, 16),
        dropped_count: u32_at(b, 20),
        queued_records: u16_at(b, 24),
        queued_bytes: u16_at(b, 26),
        last_hpm_stat: u32_at(b, 28),
    })
}

pub fn encode_status(seq: u8) -> (Vec<u8>, usize) {
    let mut v = header(CMD_I2C_INT_STATUS, seq, 4, I2C_INT_STATUS_LEN);
    v.extend_from_slice(&[0, 0, 0, 0]);
    (v, reply_max(I2C_INT_STATUS_LEN))
}

pub fn encode_read(seq: u8, max_bytes: u16) -> Result<(Vec<u8>, usize), String> {
    if max_bytes == 0 || max_bytes > I2C_INT_READ_MAX_BYTES {
        return Err(format!(
            "I2C INT 单次读取上限必须在 1..={I2C_INT_READ_MAX_BYTES} 字节"
        ));
    }
    let rlen = I2C_INT_READ_HEAD + usize::from(max_bytes);
    let mut v = header(CMD_I2C_INT_READ, seq, 4, rlen);
    v.push(0);
    v.push(0);
    v.extend_from_slice(&max_bytes.to_le_bytes());
    Ok((v, reply_max(rlen)))
}

pub fn decode_read(reply: &Reply, max_bytes: u16) -> Result<I2cIntReadResult, String> {
    if reply.status != Status::Ok || reply.hpm_stat != 0 || reply.data.len() < I2C_INT_READ_HEAD {
        return Err("无效的 I2C_INT_READ 回复".into());
    }
    let record_count = usize::from(u16_at(&reply.data, 0));
    let remaining_records = u16_at(&reply.data, 2);
    let payload_bytes = usize::from(u16_at(&reply.data, 4));
    if payload_bytes > usize::from(max_bytes) || reply.data[6] > 1 || reply.data[7] > 1 {
        return Err("I2C_INT_READ 载荷长度或标志非法".into());
    }
    let raw_len = I2C_INT_READ_HEAD + payload_bytes;
    let padded = (HDR + raw_len).is_multiple_of(64);
    if reply.data.len() != raw_len + usize::from(padded) || (padded && reply.data[raw_len] != 0) {
        return Err("I2C_INT_READ 长度或 64 B 填充错误".into());
    }
    let mut pos = I2C_INT_READ_HEAD;
    let mut records = Vec::with_capacity(record_count);
    for _ in 0..record_count {
        if pos + I2C_INT_REC_HDR > raw_len {
            return Err("I2C_INT_READ 记录头越界".into());
        }
        let rec_hdr = &reply.data[pos..pos + I2C_INT_REC_HDR];
        let data_len = usize::from(u16_at(rec_hdr, 14));
        if data_len > I2C_INT_MAX_READ || pos + I2C_INT_REC_HDR + data_len > raw_len {
            return Err("I2C_INT_READ 记录数据越界".into());
        }
        let data_start = pos + I2C_INT_REC_HDR;
        let data_end = data_start + data_len;
        records.push(I2cIntRecord {
            seq: u32_at(rec_hdr, 0),
            timestamp_us: u64_at(rec_hdr, 4),
            status: rec_hdr[12],
            trigger_flags: rec_hdr[13],
            hpm_stat: u32_at(rec_hdr, 16),
            data: reply.data[data_start..data_end].to_vec(),
        });
        pos = data_end;
    }
    if pos != raw_len {
        return Err("I2C_INT_READ 存在未消费的尾部字节".into());
    }
    Ok(I2cIntReadResult {
        records,
        remaining_records,
        payload_bytes: payload_bytes as u16,
        armed: reply.data[6] != 0,
        pin_level: reply.data[7] != 0,
        irq_count: u32_at(&reply.data, 8),
        dropped_count: u32_at(&reply.data, 12),
    })
}

pub fn encode_clear(seq: u8) -> (Vec<u8>, usize) {
    let mut v = header(CMD_I2C_INT_CLEAR, seq, 4, 0);
    v.extend_from_slice(&[0, 0, 0, 0]);
    (v, reply_max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_validation_and_codec() {
        let mut cfg = I2cIntConfig {
            enable: true,
            edge: IntEdge::Falling,
            pull: IntPull::Up,
            slave_addr: 0x5D,
            write_data: vec![0x81, 0x4E],
            post_write_data: vec![0x81, 0x4E, 0x00],
            read_len: 41,
            initial_read: true,
            clear_on_arm: true,
            speed_hz: 400_000,
            min_interval_us: 1000,
        };
        let (frame, rmax) = encode_config(9, &cfg).unwrap();
        assert_eq!(frame.len(), HDR + 24 + 2 + 3);
        assert_eq!(rmax, HDR + 32);

        cfg.slave_addr = 0x05;
        assert!(encode_config(9, &cfg).is_err());
        cfg.slave_addr = 0x5D;
        cfg.edge = IntEdge::None;
        assert!(encode_config(9, &cfg).is_err());

        let (disarm, _) = encode_config(10, &I2cIntConfig::disarm()).unwrap();
        assert_eq!(disarm.len(), HDR + 24);
    }

    #[test]
    fn read_64b_padding_boundary() {
        // 1 record with data_len = 20 -> record = 40 B; 8 + 16 + 40 = 64 -> needs +1 zero byte.
        let mut payload = Vec::new();
        payload.extend_from_slice(&1u16.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&40u16.to_le_bytes());
        payload.push(1);
        payload.push(1);
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        // Record header (20 B) + 20 B data
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&12345u64.to_le_bytes());
        payload.push(0);
        payload.push(REC_FLAG_INITIAL);
        payload.extend_from_slice(&20u16.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend(0u8..20u8);

        assert!(decode_read(
            &Reply {
                status: Status::Ok,
                hpm_stat: 0,
                data: payload.clone(),
            },
            1024
        )
        .is_err());

        let mut bad_pad = payload.clone();
        bad_pad.push(0xAA);
        assert!(decode_read(
            &Reply {
                status: Status::Ok,
                hpm_stat: 0,
                data: bad_pad,
            },
            1024
        )
        .is_err());

        let mut good = payload;
        good.push(0);
        let decoded = decode_read(
            &Reply {
                status: Status::Ok,
                hpm_stat: 0,
                data: good,
            },
            1024,
        )
        .unwrap();
        assert_eq!(decoded.records.len(), 1);
        assert_eq!(decoded.records[0].seq, 1);
        assert_eq!(decoded.records[0].timestamp_us, 12345);
        assert!(decoded.records[0].is_initial());
        assert_eq!(decoded.records[0].data.len(), 20);
    }
}
