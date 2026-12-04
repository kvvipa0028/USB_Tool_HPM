//! Versioned EVK multibus contract. Limits describe implementation, not bench acceptance.
use crate::proto::{Reply, Status, HDR};

pub const MAX_SPI: usize = 480;
pub const PWM_MAX_HZ: u32 = 500_000;
pub const SPI_MIN_HZ: u32 = 100_000;
pub const SPI_MAX_HZ: u32 = 8_000_000;
pub const LEASE_MS: u32 = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub version: u8,
    pub max_spi: usize,
    pub pwm_min_hz: u32,
    pub pwm_max_hz: u32,
    pub spi_min_hz: u32,
    pub spi_max_hz: u32,
    pub lease_ms: u32,
    pub capture_max_hz: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureStatus {
    Stopped,
    Waiting,
    Valid,
    NoSignal,
    OutOfRange,
}
impl CaptureStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "已停止",
            Self::Waiting => "等待完整周期",
            Self::Valid => "有效",
            Self::NoSignal => "无新周期 / 恒定电平",
            Self::OutOfRange => "超出测量范围",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub pwm_enabled: bool,
    pub capture_enabled: bool,
    pub capture_status: CaptureStatus,
    pub requested_millihz: u32,
    pub period: u32,
    pub high: u32,
    pub clock_hz: u32,
    pub capture_period: u32,
    pub capture_high: u32,
    pub sequence: u32,
    pub age_ms: u32,
    pub input_high: bool,
    pub lease_left_ms: u32,
    pub timeout_ms: u32,
}
impl State {
    pub fn requested_hz(&self) -> f64 {
        f64::from(self.requested_millihz) / 1000.0
    }
    pub fn output_hz(&self) -> Option<f64> {
        (self.pwm_enabled && self.period > 0)
            .then(|| f64::from(self.clock_hz) / f64::from(self.period))
    }
    pub fn capture_hz(&self) -> Option<f64> {
        (self.capture_status == CaptureStatus::Valid)
            .then(|| f64::from(self.clock_hz) / f64::from(self.capture_period))
    }
    pub fn capture_duty(&self) -> Option<f64> {
        (self.capture_status == CaptureStatus::Valid)
            .then(|| 100.0 * f64::from(self.capture_high) / f64::from(self.capture_period))
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Capabilities,
    State,
    Pwm {
        enabled: bool,
        hz: u32,
        duty_ppm: u32,
    },
    PwmMilliHz {
        enabled: bool,
        millihz: u32,
        duty_ppm: u32,
    },
    Capture {
        enabled: bool,
        timeout_ms: u32,
    },
    Spi {
        hz: u32,
        mode: u8,
        lsb: bool,
        tx: Vec<u8>,
    },
    Keepalive,
    Stop,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    Capabilities(Option<Capabilities>),
    State(State),
    Spi { actual_hz: u32, rx: Vec<u8> },
    Alive,
}
fn get32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
impl Request {
    /// v2 adds 1 mHz requests; v1 keeps its original integer-Hz command.
    pub fn pwm(caps: &Capabilities, hz: f64, duty_percent: f64) -> Result<Self, String> {
        if !hz.is_finite() || hz < f64::from(caps.pwm_min_hz) || hz > f64::from(caps.pwm_max_hz) {
            return Err(format!(
                "频率范围 {}–{} Hz",
                caps.pwm_min_hz, caps.pwm_max_hz
            ));
        }
        if !duty_percent.is_finite() || !(0.0..=100.0).contains(&duty_percent) {
            return Err("占空比范围为 0–100%".into());
        }
        let mut duty_ppm = (duty_percent * 10000.0).round() as u32;
        if duty_percent > 0.0 && duty_percent < 100.0 {
            duty_ppm = duty_ppm.clamp(1, 999_999);
        }
        let request = if caps.version >= 2 {
            Self::PwmMilliHz {
                enabled: true,
                millihz: (hz * 1000.0).round() as u32,
                duty_ppm,
            }
        } else {
            if hz.fract() != 0.0 {
                return Err("旧固件仅支持整数 Hz；小数频率需要 usb_i2c 0.5 或更新固件".into());
            }
            Self::Pwm {
                enabled: true,
                hz: hz as u32,
                duty_ppm,
            }
        };
        request.encode(0)?;
        Ok(request)
    }
    pub fn starts_pwm(&self) -> bool {
        matches!(
            self,
            Self::Pwm { enabled: true, .. } | Self::PwmMilliHz { enabled: true, .. }
        )
    }
    pub fn configures_pwm(&self) -> bool {
        matches!(self, Self::Pwm { .. } | Self::PwmMilliHz { .. })
    }
    pub fn has_effect(&self) -> bool {
        !matches!(self, Self::Capabilities | Self::State)
    }
    pub fn encode(&self, seq: u8) -> Result<(u8, Vec<u8>, usize), String> {
        let mut data = Vec::new();
        let (cmd, read) = match self {
            Self::Capabilities => (0x20, 32),
            Self::State => (0x21, 48),
            Self::Pwm {
                enabled,
                hz,
                duty_ppm,
            } => {
                if (*enabled && (!(1..=PWM_MAX_HZ).contains(hz) || *duty_ppm > 1_000_000))
                    || (!enabled && (*hz != 0 || *duty_ppm != 0))
                {
                    return Err("PWM 参数无效".into());
                }
                data.extend([u8::from(*enabled), 0, 0, 0]);
                data.extend(hz.to_le_bytes());
                data.extend(duty_ppm.to_le_bytes());
                (0x22, 48)
            }
            Self::PwmMilliHz {
                enabled,
                millihz,
                duty_ppm,
            } => {
                if (*enabled
                    && (!(1000..=PWM_MAX_HZ * 1000).contains(millihz) || *duty_ppm > 1_000_000))
                    || (!enabled && (*millihz != 0 || *duty_ppm != 0))
                {
                    return Err("PWM 需要 1–500000 Hz、0–100% 占空比".into());
                }
                data.extend([u8::from(*enabled), 0, 0, 0]);
                data.extend(millihz.to_le_bytes());
                data.extend(duty_ppm.to_le_bytes());
                (0x27, 48)
            }
            Self::Capture {
                enabled,
                timeout_ms,
            } => {
                if (*enabled && !(2_000..=10_000).contains(timeout_ms))
                    || (!enabled && *timeout_ms != 0)
                {
                    return Err("捕获无信号超时应为 2000–10000 ms".into());
                }
                data.extend([u8::from(*enabled), 0, 0, 0]);
                data.extend(timeout_ms.to_le_bytes());
                (0x23, 48)
            }
            Self::Spi { hz, mode, lsb, tx } => {
                if !(SPI_MIN_HZ..=SPI_MAX_HZ).contains(hz)
                    || *mode > 3
                    || tx.is_empty()
                    || tx.len() > MAX_SPI
                {
                    return Err("SPI 需要 1–480 B、Mode 0–3、100 kHz–8 MHz 请求速率".into());
                }
                data.extend(hz.to_le_bytes());
                data.extend([*mode, u8::from(*lsb)]);
                data.extend((tx.len() as u16).to_le_bytes());
                data.extend(tx);
                (0x24, tx.len() + 4)
            }
            Self::Keepalive => (0x25, 0),
            Self::Stop => (0x26, 48),
        };
        let mut frame = vec![cmd, seq, 0, 0];
        frame.extend((data.len() as u16).to_le_bytes());
        frame.extend((read as u16).to_le_bytes());
        frame.extend(data);
        Ok((cmd, frame, read))
    }
    pub fn decode(&self, reply: &Reply) -> Result<Response, String> {
        if matches!(self, Self::Capabilities)
            && matches!(reply.status, Status::BadRequest | Status::Unknown(6))
            && reply.hpm_stat == 0
            && reply.data.is_empty()
        {
            return Ok(Response::Capabilities(None));
        }
        let (_, _, len) = self.encode(0)?;
        let padded = (HDR + len).is_multiple_of(64);
        if reply.status != Status::Ok
            || reply.hpm_stat != 0
            || reply.data.len() != len + usize::from(padded)
            || (padded && reply.data[len] != 0)
        {
            return Err("invalid multibus reply status/length/padding".into());
        }
        let b = &reply.data[..len];
        match self {
            Self::Capabilities => {
                let max_spi = usize::from(u16::from_le_bytes([b[4], b[5]]));
                if !matches!(b[0], 1 | 2)
                    || b[1..4] != [1, 1, 1]
                    || b[6..8] != [0, 0]
                    || max_spi == 0
                    || max_spi > MAX_SPI
                    || get32(b, 8) != 1
                    || get32(b, 12) > PWM_MAX_HZ
                    || get32(b, 12) == 0
                    || get32(b, 16) < SPI_MIN_HZ
                    || get32(b, 20) > SPI_MAX_HZ
                    || get32(b, 16) > get32(b, 20)
                    || get32(b, 24) != LEASE_MS
                    || get32(b, 28) == 0
                    || get32(b, 28) > PWM_MAX_HZ
                    || (b[0] == 1 && (get32(b, 12) > 100_000 || get32(b, 28) != 100_000))
                {
                    return Err("invalid multibus capabilities".into());
                }
                Ok(Response::Capabilities(Some(Capabilities {
                    version: b[0],
                    max_spi,
                    pwm_min_hz: get32(b, 8),
                    pwm_max_hz: get32(b, 12),
                    spi_min_hz: get32(b, 16),
                    spi_max_hz: get32(b, 20),
                    lease_ms: get32(b, 24),
                    capture_max_hz: get32(b, 28),
                })))
            }
            Self::Keepalive => Ok(Response::Alive),
            Self::Spi { hz, tx, .. } => {
                let actual_hz = get32(b, 0);
                if actual_hz == 0 || actual_hz > *hz || b.len() != tx.len() + 4 {
                    return Err("invalid SPI actual rate/length".into());
                }
                Ok(Response::Spi {
                    actual_hz,
                    rx: b[4..].to_vec(),
                })
            }
            _ => {
                if !matches!(b[0], 1 | 2)
                    || b[1] > 1
                    || b[2] > 1
                    || b[3] > 4
                    || get32(b, 36) > 1
                    || get32(b, 16) == 0
                    || get32(b, 40) > LEASE_MS
                    || !(2000..=10000).contains(&get32(b, 44))
                {
                    return Err("invalid multibus state".into());
                }
                let status = [
                    CaptureStatus::Stopped,
                    CaptureStatus::Waiting,
                    CaptureStatus::Valid,
                    CaptureStatus::NoSignal,
                    CaptureStatus::OutOfRange,
                ][usize::from(b[3])];
                let s = State {
                    pwm_enabled: b[1] != 0,
                    capture_enabled: b[2] != 0,
                    capture_status: status,
                    requested_millihz: if b[0] == 1 {
                        get32(b, 4)
                            .checked_mul(1000)
                            .ok_or("invalid legacy PWM frequency")?
                    } else {
                        get32(b, 4)
                    },
                    period: get32(b, 8),
                    high: get32(b, 12),
                    clock_hz: get32(b, 16),
                    capture_period: get32(b, 20),
                    capture_high: get32(b, 24),
                    sequence: get32(b, 28),
                    age_ms: get32(b, 32),
                    input_high: get32(b, 36) != 0,
                    lease_left_ms: get32(b, 40),
                    timeout_ms: get32(b, 44),
                };
                if (s.pwm_enabled
                    && (s.period < 2
                        || s.high > s.period
                        || s.lease_left_ms == 0
                        || !(1000..=PWM_MAX_HZ * 1000).contains(&s.requested_millihz)))
                    || (status == CaptureStatus::Valid
                        && (!s.capture_enabled
                            || s.capture_period == 0
                            || s.capture_high == 0
                            || s.capture_high >= s.capture_period
                            || s.age_ms >= s.timeout_ms))
                    || (status != CaptureStatus::Valid
                        && (s.capture_period != 0 || s.capture_high != 0))
                    || (!s.capture_enabled && status != CaptureStatus::Stopped)
                {
                    return Err("inconsistent multibus state".into());
                }
                Ok(Response::State(s))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn caps(version: u8) -> Capabilities {
        Capabilities {
            version,
            max_spi: 480,
            pwm_min_hz: 1,
            pwm_max_hz: if version == 1 { 100_000 } else { 500_000 },
            spi_min_hz: SPI_MIN_HZ,
            spi_max_hz: SPI_MAX_HZ,
            lease_ms: LEASE_MS,
            capture_max_hz: if version == 1 { 100_000 } else { 500_000 },
        }
    }
    #[test]
    fn fractional_pwm_and_legacy_capability_negotiation() {
        let c = caps(2);
        let r = Request::pwm(&c, 1.5, 1.0).unwrap();
        assert_eq!(
            r,
            Request::PwmMilliHz {
                enabled: true,
                millihz: 1500,
                duty_ppm: 10000
            }
        );
        let (cmd, bytes, size) = r.encode(7).unwrap();
        assert_eq!((cmd, size), (0x27, 48));
        assert_eq!(&bytes[12..16], &1500u32.to_le_bytes());
        assert!(r.starts_pwm());
        assert!(Request::pwm(&c, 500_000.0, 99.0).is_ok());
        assert!(matches!(
            Request::pwm(&c, 500_000.0, 0.000001).unwrap(),
            Request::PwmMilliHz { duty_ppm: 1, .. }
        ));
        assert!(matches!(
            Request::pwm(&c, 500_000.0, 99.999999).unwrap(),
            Request::PwmMilliHz {
                duty_ppm: 999_999,
                ..
            }
        ));
        for hz in [0.999, 500_000.001, f64::NAN, f64::INFINITY] {
            assert!(Request::pwm(&c, hz, 50.0).is_err());
        }
        for duty in [-0.1, 100.1, f64::NAN] {
            assert!(Request::pwm(&c, 1000.0, duty).is_err());
        }
        assert!(matches!(
            Request::pwm(&caps(1), 1000.0, 50.0).unwrap(),
            Request::Pwm { hz: 1000, .. }
        ));
        assert!(Request::pwm(&caps(1), 1.5, 50.0).is_err());
        assert!(Request::pwm(&caps(1), 100_001.0, 50.0).is_err());
        for c in [caps(1), caps(2)] {
            let mut b = vec![c.version, 1, 1, 1, 224, 1, 0, 0];
            for n in [
                c.pwm_min_hz,
                c.pwm_max_hz,
                c.spi_min_hz,
                c.spi_max_hz,
                c.lease_ms,
                c.capture_max_hz,
            ] {
                b.extend(n.to_le_bytes());
            }
            let response = Request::Capabilities
                .decode(&Reply {
                    status: Status::Ok,
                    hpm_stat: 0,
                    data: b,
                })
                .unwrap();
            assert_eq!(response, Response::Capabilities(Some(c)));
        }
    }
    #[test]
    fn state_frequency_units_are_versioned() {
        for (version, requested, expected) in [(1, 1000u32, 1_000_000u32), (2, 1500, 1500)] {
            let mut b = vec![version, 1, 0, 0];
            for n in [
                requested, 100000, 50000, 100000000, 0, 0, 0, 0, 0, 2000, 3000,
            ] {
                b.extend(n.to_le_bytes());
            }
            let Response::State(s) = Request::State
                .decode(&Reply {
                    status: Status::Ok,
                    hpm_stat: 0,
                    data: b,
                })
                .unwrap()
            else {
                panic!("state")
            };
            assert_eq!(s.requested_millihz, expected);
            assert_eq!(s.requested_hz(), f64::from(expected) / 1000.0);
        }
    }
    #[test]
    fn encodes_bounded_spi_and_rejects_before_submission() {
        for n in [1, 48, 52, 56, 256, 260, MAX_SPI] {
            let r = Request::Spi {
                hz: 1_000_000,
                mode: 3,
                lsb: false,
                tx: vec![0x5a; n],
            };
            let (_, frame, len) = r.encode(7).unwrap();
            assert_eq!(frame.len(), n + 16);
            assert_eq!(len, n + 4);
            for mps in [64, 512] {
                assert!(crate::proto::pad_for_mps(frame.clone(), mps).len() < 512);
            }
            let mut data = 1_000_000u32.to_le_bytes().to_vec();
            data.extend(vec![0x55; n]);
            if (HDR + len).is_multiple_of(64) {
                data.push(0);
            }
            assert!(r
                .decode(&Reply {
                    status: Status::Ok,
                    hpm_stat: 0,
                    data: data.clone()
                })
                .is_ok());
            data.push(0);
            assert!(r
                .decode(&Reply {
                    status: Status::Ok,
                    hpm_stat: 0,
                    data
                })
                .is_err());
        }
        assert!(Request::Spi {
            hz: 1_000_000,
            mode: 4,
            lsb: false,
            tx: vec![0]
        }
        .encode(0)
        .is_err());
        assert!(Request::Pwm {
            enabled: true,
            hz: 0,
            duty_ppm: 0
        }
        .encode(0)
        .is_err());
        assert!(Request::Pwm {
            enabled: false,
            hz: 1000,
            duty_ppm: 0
        }
        .encode(0)
        .is_err());
    }
    #[test]
    fn only_exact_legacy_rejection_disables_capability() {
        let mut r = Reply {
            status: Status::BadRequest,
            hpm_stat: 0,
            data: vec![],
        };
        assert_eq!(
            Request::Capabilities.decode(&r).unwrap(),
            Response::Capabilities(None)
        );
        r.data.push(0);
        assert!(Request::Capabilities.decode(&r).is_err());
    }
}
