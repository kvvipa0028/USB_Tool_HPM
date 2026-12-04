//! ADS1013/14/15 and ADS1113/14/15 operations over the existing USB owner.
//! No chip-identification register exists: ACKs and defaults are not an ID.
//! See TI SBAS473F §8 and SBAS444E §8.1. Register bytes are MSB first.

use std::time::{Duration, Instant};

use crate::control::{PortActivity, PortRole};
use crate::device::{BackendKind, Device, DeviceError};
use crate::proto::TransferRequest;

pub const DATA_RATES: [u16; 8] = [8, 16, 32, 64, 128, 250, 475, 860];
pub const DATA_RATES_12: [u16; 8] = [128, 250, 490, 920, 1600, 2400, 3300, 3300];
pub const FULL_SCALE_VOLTS: [f64; 8] = [6.144, 4.096, 2.048, 1.024, 0.512, 0.256, 0.256, 0.256];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Model {
    Ads1013,
    Ads1014,
    Ads1015,
    Ads1113,
    Ads1114,
    #[default]
    Ads1115,
}

impl Model {
    pub const ALL: [Self; 6] = [
        Self::Ads1013,
        Self::Ads1014,
        Self::Ads1015,
        Self::Ads1113,
        Self::Ads1114,
        Self::Ads1115,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Ads1013 => "ADS1013",
            Self::Ads1014 => "ADS1014",
            Self::Ads1015 => "ADS1015",
            Self::Ads1113 => "ADS1113",
            Self::Ads1114 => "ADS1114",
            Self::Ads1115 => "ADS1115",
        }
    }
    pub fn bits(self) -> u8 {
        if matches!(self, Self::Ads1013 | Self::Ads1014 | Self::Ads1015) {
            12
        } else {
            16
        }
    }
    pub fn has_mux(self) -> bool {
        matches!(self, Self::Ads1015 | Self::Ads1115)
    }
    pub fn has_pga(self) -> bool {
        !matches!(self, Self::Ads1013 | Self::Ads1113)
    }
    pub fn has_comparator(self) -> bool {
        self.has_pga()
    }
    pub fn data_rates(self) -> &'static [u16; 8] {
        if self.bits() == 12 {
            &DATA_RATES_12
        } else {
            &DATA_RATES
        }
    }
    pub fn code_limits(self) -> (i16, i16) {
        if self.bits() == 12 {
            (-2048, 2047)
        } else {
            (i16::MIN, i16::MAX)
        }
    }
    pub fn full_scale(self, pga: u8) -> f64 {
        if self.has_pga() {
            FULL_SCALE_VOLTS[usize::from(pga & 7)]
        } else {
            2.048
        }
    }
    pub fn decode(self, raw: u16) -> i16 {
        (raw as i16) >> (16 - self.bits())
    }
    pub fn encode_threshold(self, code: i16) -> u16 {
        (code as u16) << (16 - self.bits())
    }
    fn threshold_mask(self) -> u16 {
        if self.bits() == 12 {
            0xfff0
        } else {
            0xffff
        }
    }
    fn config_mask(self) -> u16 {
        if !self.has_pga() {
            0x01e0
        } else if !self.has_mux() {
            0x0fff
        } else {
            0x7fff
        }
    }
    fn canonical_config(self, word: u16) -> u16 {
        (word & (self.config_mask() | 0x8000)) | if self.has_pga() { 0 } else { 0x0403 }
    }
    pub fn default_config(self) -> Config {
        let (low_threshold, high_threshold) = self.code_limits();
        Config {
            mux: if self.has_mux() { 4 } else { 0 },
            pga: if self.has_pga() { 1 } else { 2 },
            low_threshold,
            high_threshold,
            ..Config::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub address: u8,
    pub speed_hz: u32,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            address: 0x48,
            speed_hz: 100_000,
        }
    }
}

impl Target {
    pub fn validate(self) -> Result<(), String> {
        if !(0x48..=0x4b).contains(&self.address) {
            return Err("ADS101x / ADS111x 地址必须为 0x48–0x4B".into());
        }
        if !(10_000..=400_000).contains(&self.speed_hz) {
            return Err("I2C 请求速率必须为 10,000–400,000 Hz".into());
        }
        Ok(())
    }

    fn transfer(self, wdata: Vec<u8>, rlen: usize) -> TransferRequest {
        TransferRequest {
            port: 0,
            addr: self.address,
            speed_hz: self.speed_hz,
            wdata,
            rlen,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparator {
    Disabled,
    Traditional,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub mux: u8,
    pub pga: u8,
    pub rate: u8,
    pub single: bool,
    pub comparator: Comparator,
    pub low_threshold: i16,
    pub high_threshold: i16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mux: 4,
            pga: 1,
            rate: 4,
            single: true,
            comparator: Comparator::Disabled,
            low_threshold: i16::MIN,
            high_threshold: i16::MAX,
        }
    }
}

impl Config {
    pub fn validate(self) -> Result<(), String> {
        if self.mux > 7 || self.pga > 7 || self.rate > 7 {
            return Err("MUX / PGA / DR 字段必须在 0–7 内".into());
        }
        if self.comparator != Comparator::Disabled && self.low_threshold >= self.high_threshold {
            return Err("比较器下限必须小于上限（有符号码值）".into());
        }
        Ok(())
    }

    pub fn validate_for(self, model: Model) -> Result<(), String> {
        self.validate()?;
        if !model.has_mux() && self.mux != 0 {
            return Err(format!(
                "{} 固定使用 AIN0 − AIN1，不支持输入复用",
                model.name()
            ));
        }
        if !model.has_pga() && self.pga != 2 {
            return Err(format!("{} 固定量程为 ±2.048 V", model.name()));
        }
        if !model.has_comparator() && self.comparator != Comparator::Disabled {
            return Err(format!("{} 不提供比较器与阈值寄存器", model.name()));
        }
        let (lo, hi) = model.code_limits();
        if self.comparator != Comparator::Disabled
            && (!(lo..=hi).contains(&self.low_threshold)
                || !(lo..=hi).contains(&self.high_threshold))
        {
            return Err(format!("{} 的阈值码值必须在 {lo}–{hi} 内", model.name()));
        }
        Ok(())
    }

    pub fn register_for(self, model: Model) -> u16 {
        model.canonical_config(self.register())
    }

    /// Active-low, non-latching comparator; assert after one conversion.
    pub fn register(self) -> u16 {
        u16::from(self.single) << 15
            | u16::from(self.mux) << 12
            | u16::from(self.pga) << 9
            | u16::from(self.single) << 8
            | u16::from(self.rate) << 5
            | match self.comparator {
                Comparator::Disabled => 3,
                Comparator::Traditional => 0,
                Comparator::Window => 0x10,
            }
    }

    pub fn full_scale(self) -> f64 {
        FULL_SCALE_VOLTS[usize::from(self.pga & 7)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registers {
    /// User-selected interpretation; this is not a chip ID read from silicon.
    pub model: Model,
    pub conversion: u16,
    pub config: u16,
    pub low_threshold: Option<u16>,
    pub high_threshold: Option<u16>,
}

impl Registers {
    pub fn code(self) -> i16 {
        self.model.decode(self.conversion)
    }
    pub fn lsb_volts(self) -> f64 {
        self.model.full_scale(((self.config >> 9) & 7) as u8)
            / f64::from(1_u32 << (self.model.bits() - 1))
    }
    pub fn volts(self) -> f64 {
        f64::from(self.code()) * self.lsb_volts()
    }
    /// An endpoint code indicates saturation, not a measured overvoltage.
    pub fn saturated(self) -> bool {
        let (lo, hi) = self.model.code_limits();
        self.code() == lo || self.code() == hi
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    ReadRegisters,
    Sample(Config),
    Standby,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub model: Model,
    pub target: Target,
    pub operation: Operation,
}

impl Request {
    pub fn validate(self) -> Result<(), String> {
        self.target.validate()?;
        if let Operation::Sample(config) = self.operation {
            config.validate_for(self.model)?;
        }
        Ok(())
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
    fn prepare(&mut self, target: Target) -> Result<(), DeviceError>;
    fn transfer(&mut self, request: &TransferRequest) -> Result<Vec<u8>, DeviceError>;
    fn now(&self) -> Duration;
    fn wait(&mut self, delay: Duration) -> Result<(), DeviceError>;
}

struct UsbBus<'a> {
    device: &'a mut Device,
    started: Instant,
}

impl Bus for UsbBus<'_> {
    fn prepare(&mut self, target: Target) -> Result<(), DeviceError> {
        if self.device.backend() != BackendKind::Usb {
            return Err(error(
                "ADS101x / ADS111x 需要真实 USB 设备；离线模型不模拟此芯片",
            ));
        }
        self.device
            .capabilities()
            .validate_transfer(&target.transfer(vec![1, 0, 0], 2))
            .map_err(error)?;
        let state = self.device.port_state(0)?;
        if state.config.role != PortRole::Master || state.activity != PortActivity::Idle {
            return Err(error("CH0 必须为 idle master；请先在 I2C 页面配置端口"));
        }
        Ok(())
    }
    fn transfer(&mut self, request: &TransferRequest) -> Result<Vec<u8>, DeviceError> {
        self.device.i2c(request)
    }
    fn now(&self) -> Duration {
        self.started.elapsed()
    }
    fn wait(&mut self, delay: Duration) -> Result<(), DeviceError> {
        std::thread::sleep(delay);
        self.device.maintain_outputs()
    }
}

/// Each request is bounded, runs on the USB worker, and is never retried.
/// ReadRegisters only writes pointer bytes. Sample applies settings explicitly.
/// Stopping host polling does not power down continuous conversions; Standby does.
pub fn execute(device: &mut Device, request: Request) -> Result<Registers, DeviceError> {
    execute_on(
        &mut UsbBus {
            device,
            started: Instant::now(),
        },
        request,
    )
}

fn read(bus: &mut impl Bus, target: Target, pointer: u8) -> Result<u16, DeviceError> {
    let data = bus.transfer(&target.transfer(vec![pointer], 2))?;
    let bytes: [u8; 2] = data.try_into().map_err(|data: Vec<u8>| {
        error(format!(
            "ADC 寄存器 0x{pointer:02X} 期望 2 B，实际 {} B",
            data.len()
        ))
    })?;
    Ok(u16::from_be_bytes(bytes))
}

fn write(bus: &mut impl Bus, target: Target, pointer: u8, value: u16) -> Result<(), DeviceError> {
    let [hi, lo] = value.to_be_bytes();
    let data = bus.transfer(&target.transfer(vec![pointer, hi, lo], 0))?;
    if !data.is_empty() {
        return Err(error("ADC 写入回复包含非预期数据；请读回确认"));
    }
    Ok(())
}

fn registers(bus: &mut impl Bus, target: Target, model: Model) -> Result<Registers, DeviceError> {
    Ok(Registers {
        model,
        config: read(bus, target, 1)?,
        conversion: read(bus, target, 0)?,
        low_threshold: if model.has_comparator() {
            Some(read(bus, target, 2)?)
        } else {
            None
        },
        high_threshold: if model.has_comparator() {
            Some(read(bus, target, 3)?)
        } else {
            None
        },
    })
}

/// Margin covers the internal oscillator's data-rate variation and wake-up.
/// This is a software wait budget, not a measurement of actual SPS.
fn conversion_budget(model: Model, config: u16) -> Duration {
    Duration::from_micros(
        1_300_000_u64.div_ceil(u64::from(
            model.data_rates()[usize::from((config >> 5) & 7)],
        )) + 1000,
    )
}

fn verify_config(model: Model, actual: u16, expected: u16) -> Result<(), DeviceError> {
    if actual & model.config_mask() != expected & model.config_mask() {
        return Err(error(format!(
            "{} 配置读回不一致：写入 0x{expected:04X}，读回 0x{actual:04X}；已停止",
            model.name()
        )));
    }
    Ok(())
}

fn ready(bus: &mut impl Bus, target: Target, model: Model, config: u16) -> Result<(), DeviceError> {
    let deadline = bus.now() + conversion_budget(model, config) + Duration::from_millis(20);
    loop {
        let actual = read(bus, target, 1)?;
        verify_config(model, actual, config)?;
        if actual & 0x8000 != 0 {
            return Ok(());
        }
        if bus.now() >= deadline {
            return Err(error(format!(
                "{} 等待 OS=1 超时；已停止，请读取寄存器检查",
                model.name()
            )));
        }
        bus.wait(Duration::from_millis(2))?;
    }
}

fn standby(
    bus: &mut impl Bus,
    target: Target,
    model: Model,
    current: u16,
) -> Result<(), DeviceError> {
    if current & 0x8100 == 0x8100 {
        return Ok(());
    }
    let idle = model.canonical_config((current | 0x0100) & 0x7fff);
    write(bus, target, 1, idle)?;
    ready(bus, target, model, idle)
}

fn execute_on(bus: &mut impl Bus, request: Request) -> Result<Registers, DeviceError> {
    request.validate().map_err(error)?;
    let target = request.target;
    let model = request.model;
    bus.prepare(target)?;
    let current = registers(bus, target, model)?;
    match request.operation {
        Operation::ReadRegisters => return Ok(current),
        Operation::Standby => standby(bus, target, model, current.config)?,
        Operation::Sample(config) => {
            let expected = config.register_for(model);
            let low = model.encode_threshold(config.low_threshold);
            let high = model.encode_threshold(config.high_threshold);
            let threshold_mask = model.threshold_mask();
            let thresholds_match = config.comparator == Comparator::Disabled
                || (current.low_threshold.map(|v| v & threshold_mask)
                    == Some(low & threshold_mask)
                    && current.high_threshold.map(|v| v & threshold_mask)
                        == Some(high & threshold_mask));
            // Settle the old conversion before changing MUX/PGA/DR, so a result
            // from the old configuration cannot be labelled as a new sample.
            if config.single
                || current.config & model.config_mask() != expected & model.config_mask()
                || !thresholds_match
            {
                standby(bus, target, model, current.config)?;
                if config.comparator != Comparator::Disabled {
                    write(bus, target, 2, low)?;
                    write(bus, target, 3, high)?;
                    // ADS101x threshold bits 3:0 are reserved; Hi reads 0xF.
                    if read(bus, target, 2)? & threshold_mask != low & threshold_mask
                        || read(bus, target, 3)? & threshold_mask != high & threshold_mask
                    {
                        return Err(error(format!(
                            "{} 比较器阈值读回不一致；已停止",
                            model.name()
                        )));
                    }
                }
                write(bus, target, 1, expected)?;
            }
            if config.single {
                ready(bus, target, model, expected)?;
            } else {
                verify_config(model, read(bus, target, 1)?, expected)?;
                let deadline = bus.now() + conversion_budget(model, expected);
                while bus.now() < deadline {
                    bus.wait(
                        deadline
                            .saturating_sub(bus.now())
                            .min(Duration::from_millis(2)),
                    )?;
                }
            }
            let result = registers(bus, target, model)?;
            verify_config(model, result.config, expected)?;
            if config.single && result.config & 0x8000 == 0 {
                return Err(error(format!(
                    "{} 转换状态发生变化；未记录样本",
                    model.name()
                )));
            }
            if model.bits() == 12 && result.conversion & 0xf != 0 {
                return Err(error(
                    "ADS101x Conversion 低 4 位不为 0；请检查型号与通讯，未记录样本",
                ));
            }
            return Ok(result);
        }
    }
    registers(bus, target, model)
}

#[cfg(test)]
mod tests;
