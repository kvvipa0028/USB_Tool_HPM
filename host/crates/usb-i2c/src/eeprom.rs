//! Bounded EEPROM jobs over the existing USB session. No demo image, retries
//! of data writes, implicit role changes or reconnects. The GUI owns the
//! connection and runs a whole job on its single USB worker.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::control::{PortActivity, PortRole};
use crate::device::{BackendKind, Device, DeviceError};
use crate::proto::{TransferRequest, MAX_XFER};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    C01,
    C02,
    C04,
    C08,
    C16,
    C32,
    C64,
    C256,
}

impl Chip {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::C01, "24C01 · 128 B"),
        (Self::C02, "24C02 · 256 B"),
        (Self::C04, "24C04 · 512 B"),
        (Self::C08, "24C08 · 1 KiB"),
        (Self::C16, "24C16 · 2 KiB"),
        (Self::C32, "24C32 · 4 KiB"),
        (Self::C64, "24C64 · 8 KiB"),
        (Self::C256, "24C256 · 32 KiB"),
    ];

    pub fn capacity(self) -> u32 {
        match self {
            Self::C01 => 128,
            Self::C02 => 256,
            Self::C04 => 512,
            Self::C08 => 1024,
            Self::C16 => 2048,
            Self::C32 => 4096,
            Self::C64 => 8192,
            Self::C256 => 32768,
        }
    }

    pub fn page_size(self) -> u16 {
        match self {
            // Conservative across common 8/16-byte-page C01/C02 variants.
            // A smaller write chunk also works with a larger physical page.
            Self::C01 | Self::C02 => 8,
            Self::C04 | Self::C08 | Self::C16 => 16,
            Self::C32 | Self::C64 => 32,
            Self::C256 => 64,
        }
    }

    pub fn address_bytes(self) -> usize {
        if self.capacity() <= 2048 {
            1
        } else {
            2
        }
    }

    pub fn bank_mask(self) -> u8 {
        match self {
            Self::C04 => 1,
            Self::C08 => 3,
            Self::C16 => 7,
            _ => 0,
        }
    }

    /// `offset` must have passed the job's range validation.
    fn address(self, base: u8, offset: u32) -> (u8, Vec<u8>) {
        if self.address_bytes() == 1 {
            (
                base | ((offset >> 8) as u8 & self.bank_mask()),
                vec![offset as u8],
            )
        } else {
            (base, vec![(offset >> 8) as u8, offset as u8])
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteWait {
    Fixed(u16),
    AckPoll(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Read(u32),
    Write(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub chip: Chip,
    pub base_address: u8,
    pub page_size: u16,
    pub speed_hz: u32,
    pub offset: u32,
    pub operation: Operation,
    pub wait: WriteWait,
}

impl Request {
    pub fn len(&self) -> usize {
        match &self.operation {
            Operation::Read(n) => *n as usize,
            Operation::Write(data) => data.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_write(&self) -> bool {
        matches!(self.operation, Operation::Write(_))
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(0x50..=0x57).contains(&self.base_address)
            || self.base_address & self.chip.bank_mask() != 0
        {
            return Err(format!(
                "基地址须为 0x50–0x57，且低 {} 个分区位为 0",
                self.chip.bank_mask().count_ones()
            ));
        }
        if !(10_000..=400_000).contains(&self.speed_hz) {
            return Err("EEPROM 请求频率须为 10,000–400,000 Hz".into());
        }
        if self.is_empty() || self.offset as u64 + self.len() as u64 > self.chip.capacity() as u64 {
            return Err("操作范围为空或超出所选 EEPROM 容量".into());
        }
        if !(1..=128).contains(&self.page_size)
            || !self.page_size.is_power_of_two()
            || self.page_size as u32 > self.chip.capacity()
        {
            return Err("写入页大小须为不超过 128 B 的 2 次幂，并匹配器件手册".into());
        }
        let (WriteWait::Fixed(ms) | WriteWait::AckPoll(ms)) = self.wait;
        if !(1..=100).contains(&ms) {
            return Err("写入等待 / ACK 轮询限时须为 1–100 ms".into());
        }
        Ok(())
    }

    /// USB payload, EEPROM page and 8-bit address bank boundaries all apply.
    fn chunk_len(&self, offset: u32, remaining: usize, transfer_limit: usize) -> usize {
        let bank = if self.chip.address_bytes() == 1 {
            256 - offset as usize % 256
        } else {
            usize::MAX
        };
        let limit = if self.is_write() {
            (transfer_limit - self.chip.address_bytes())
                .min(self.page_size as usize - offset as usize % self.page_size as usize)
        } else {
            transfer_limit
        };
        remaining.min(bank).min(limit)
    }

    pub fn segments(&self, transfer_limit: usize) -> Result<Vec<(u32, usize)>, String> {
        self.validate()?;
        let limit = transfer_limit.min(MAX_XFER);
        if limit <= self.chip.address_bytes() {
            return Err("设备单笔传输上限不足以容纳地址和数据".into());
        }
        let mut out = Vec::new();
        let mut done = 0;
        while done < self.len() {
            let offset = self.offset + done as u32;
            let n = self.chunk_len(offset, self.len() - done, limit);
            out.push((offset, n));
            done += n;
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Checking,
    Reading,
    Writing,
    Waiting,
    Verifying,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    pub completed: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Complete,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub request: Request,
    pub outcome: Outcome,
    /// Only bytes actually returned by the device, in address order.
    pub readback: Vec<u8>,
    /// Acknowledged data bytes are not proof of EEPROM programming success.
    pub acknowledged: usize,
    pub verified: usize,
    pub mismatches: usize,
    pub first_mismatch: Option<(u32, u8, u8)>,
    /// A submitted page for which completion/readback could not be confirmed.
    pub uncertain_range: Option<(u32, usize)>,
    pub error: Option<DeviceError>,
    pub elapsed: Duration,
}

impl Report {
    pub fn rejected(request: Request, message: impl Into<String>) -> Self {
        Self {
            request,
            outcome: Outcome::Failed,
            readback: Vec::new(),
            acknowledged: 0,
            verified: 0,
            mismatches: 0,
            first_mismatch: None,
            uncertain_range: None,
            error: Some(error(message)),
            elapsed: Duration::ZERO,
        }
    }
}

fn error(message: impl Into<String>) -> DeviceError {
    DeviceError {
        message: message.into(),
        session_invalidated: false,
        result_unknown: false,
        status: None,
        hpm_stat: None,
    }
}

trait Bus {
    fn prepare(&mut self, request: &Request) -> Result<usize, DeviceError>;
    fn transfer(&mut self, request: &TransferRequest) -> Result<Vec<u8>, DeviceError>;
    fn probe(&mut self, address: u8) -> Result<bool, DeviceError>;
}

impl Bus for Device {
    fn prepare(&mut self, request: &Request) -> Result<usize, DeviceError> {
        if self.backend() != BackendKind::Usb {
            return Err(error(
                "EEPROM 作业仅支持真实 USB 设备；请断开离线模型并连接设备",
            ));
        }
        let caps = self.capabilities();
        caps.validate_transfer(&TransferRequest {
            port: 0,
            addr: request.base_address,
            wdata: vec![0; request.chip.address_bytes()],
            rlen: 1,
            speed_hz: request.speed_hz,
        })
        .map_err(error)?;
        let limit = caps.max_transfer.min(MAX_XFER);
        let control = self
            .control_capabilities()
            .first()
            .ok_or_else(|| error("固件未提供端口控制能力"))?;
        if !control.supports_probe || !control.supports_role_config {
            return Err(error("EEPROM 作业需要端口状态和地址探测能力，请升级固件"));
        }
        let state = self.port_state(0)?;
        if state.config.role != PortRole::Master || state.activity != PortActivity::Idle {
            return Err(error("CH0 必须为 idle master；请先在 I2C 页面配置端口"));
        }
        Ok(limit)
    }

    fn transfer(&mut self, request: &TransferRequest) -> Result<Vec<u8>, DeviceError> {
        self.i2c(request)
    }
    fn probe(&mut self, address: u8) -> Result<bool, DeviceError> {
        Device::probe(self, 0, address)
    }
}

/// Cancellation is observed between reads or between fully settled/verified
/// page writes. It never abandons a successful write before its completion
/// check. Underlying USB operations retain their existing finite deadlines.
pub fn execute(
    device: &mut Device,
    request: Request,
    cancel: &AtomicBool,
    progress: impl FnMut(Progress),
) -> Report {
    execute_on(device, request, cancel, progress)
}

fn execute_on(
    bus: &mut impl Bus,
    request: Request,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Report {
    let start = Instant::now();
    let mut report = Report {
        request,
        outcome: Outcome::Failed,
        readback: Vec::new(),
        acknowledged: 0,
        verified: 0,
        mismatches: 0,
        first_mismatch: None,
        uncertain_range: None,
        error: None,
        elapsed: Duration::ZERO,
    };
    let result = run(bus, &mut report, cancel, &mut progress);
    match result {
        Ok(outcome) => report.outcome = outcome,
        Err(mut e) => {
            e.result_unknown |= report.uncertain_range.is_some();
            report.error = Some(e);
        }
    }
    report.elapsed = start.elapsed();
    report
}

fn run(
    bus: &mut impl Bus,
    report: &mut Report,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(Progress),
) -> Result<Outcome, DeviceError> {
    let request = report.request.clone();
    request.validate().map_err(error)?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(Outcome::Cancelled);
    }
    progress(Progress {
        stage: Stage::Checking,
        completed: 0,
        total: request.len(),
    });
    let limit = bus.prepare(&request)?;
    let segments = request.segments(limit).map_err(error)?;
    // Probe each bank touched by the job before any data write. No guessing a
    // chip identity from ACKs: geometry is always explicitly user-selected.
    let mut previous = None;
    for &(offset, _) in &segments {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        let (address, _) = request.chip.address(request.base_address, offset);
        if previous != Some(address) {
            if !bus.probe(address)? {
                return Err(error(format!(
                    "地址 0x{address:02X} 未应答；未开始数据作业"
                )));
            }
            previous = Some(address);
        }
    }
    for (offset, n) in segments {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        let done = (offset - request.offset) as usize;
        let (address, prefix) = request.chip.address(request.base_address, offset);
        let notify = |stage, progress: &mut dyn FnMut(Progress)| {
            progress(Progress {
                stage,
                completed: done,
                total: request.len(),
            })
        };
        if let Operation::Write(data) = &request.operation {
            notify(Stage::Writing, progress);
            let mut payload = prefix.clone();
            payload.extend_from_slice(&data[done..done + n]);
            report.uncertain_range = Some((offset, n));
            match bus.transfer(&TransferRequest {
                port: 0,
                addr: address,
                wdata: payload,
                rlen: 0,
                speed_hz: request.speed_hz,
            }) {
                Ok(reply) if reply.is_empty() => report.acknowledged += n,
                Ok(_) => return Err(error("页写回复包含非预期数据；写入结果需读回确认")),
                Err(e) => {
                    if !e.result_unknown {
                        report.uncertain_range = None;
                    }
                    return Err(e);
                }
            }
            notify(Stage::Waiting, progress);
            wait_ready(bus, address, request.wait)?;
            notify(Stage::Verifying, progress);
        } else {
            notify(Stage::Reading, progress);
        }
        let bytes = bus.transfer(&TransferRequest {
            port: 0,
            addr: address,
            wdata: prefix,
            rlen: n,
            speed_hz: request.speed_hz,
        })?;
        if bytes.len() != n {
            return Err(error(format!(
                "读回长度错误：期望 {n} B，实际 {} B",
                bytes.len()
            )));
        }
        report.readback.extend_from_slice(&bytes);
        if let Operation::Write(data) = &request.operation {
            report.uncertain_range = None;
            for (index, (&actual, &expected)) in bytes.iter().zip(&data[done..done + n]).enumerate()
            {
                if actual != expected {
                    report.mismatches += 1;
                    report
                        .first_mismatch
                        .get_or_insert((offset + index as u32, expected, actual));
                }
            }
            if report.mismatches != 0 {
                return Err(error("读回校验不一致，已停止后续写入"));
            }
            report.verified += n;
        }
        progress(Progress {
            stage: if request.is_write() {
                Stage::Verifying
            } else {
                Stage::Reading
            },
            completed: done + n,
            total: request.len(),
        });
    }
    Ok(Outcome::Complete)
}

fn wait_ready(bus: &mut impl Bus, address: u8, wait: WriteWait) -> Result<(), DeviceError> {
    match wait {
        WriteWait::Fixed(ms) => std::thread::sleep(Duration::from_millis(ms as u64)),
        WriteWait::AckPoll(ms) => {
            let start = Instant::now();
            let timeout = Duration::from_millis(ms as u64);
            loop {
                if start.elapsed() >= timeout {
                    return Err(error("EEPROM 写忙 / ACK 轮询超时，当前页尚未校验"));
                }
                // Address-only probes use the current port configuration's
                // speed; per-transfer EEPROM data speeds do not reconfigure it.
                let ready = bus.probe(address)?;
                if start.elapsed() >= timeout {
                    return Err(error("ACK 探测超过写入完成限时，当前页尚未校验"));
                }
                if ready {
                    break;
                }
                std::thread::sleep(
                    Duration::from_millis(1).min(timeout.saturating_sub(start.elapsed())),
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
